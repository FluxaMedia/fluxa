import AVFoundation
import AVKit
import CoreMedia
import FluxaRendererFFI
import Libmpv
import QuartzCore
import UIKit

@MainActor
final class FluxaNativeVideo {
    let layer = AVSampleBufferDisplayLayer()
    var onPlayingChanged: ((Bool) -> Void)?
    var onMediaCommand: ((String, Double) -> Void)? {
        didSet { nowPlaying.onCommand = onMediaCommand }
    }

    private let nowPlaying = FluxaNowPlaying()
    private(set) lazy var pip = FluxaPictureInPicture(layer: layer) { [weak self] command, value in
        self?.onMediaCommand?(command, value)
    }

    private var mpv: OpaquePointer?
    private var audioLanguage = ""
    private var subtitleLanguage = ""
    private var customOptions = ""
    private var audioFilter = ""
    private var thumbnailPlan: [String: Any] = [:]
    private var held = false
    private var loaded = false
    private var error: String?
    private var matchedRate = 0.0
    private var tracksReportedAt = 0.0

    init() {
        layer.backgroundColor = UIColor.black.cgColor
        layer.videoGravity = .resizeAspect
        layer.isHidden = true
    }

    func tick() {
        if let value = fluxa_renderer_poll_video() {
            let json = String(cString: value)
            fluxa_renderer_string_free(value)
            let requests = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [[String: Any]] ?? []
            requests.forEach(handle)
        }
        drainEvents()
        report()
    }

    private func handle(_ request: [String: Any]) {
        switch request["type"] as? String {
        case "configure":
            audioLanguage = request["audioLanguage"] as? String ?? ""
            subtitleLanguage = request["subtitleLanguage"] as? String ?? ""
            customOptions = request["mpvOptions"] as? String ?? ""
            audioFilter = request["audioFilter"] as? String ?? ""
        case "load":
            guard let url = request["url"] as? String else { return }
            load(url)
        case "stop":
            stop()
        case "togglePause":
            command("cycle", "pause")
        case "seek":
            guard let seconds = request["seconds"] as? Double else { return }
            command("seek", String(seconds), "relative")
        case "seekTo":
            guard let seconds = request["seconds"] as? Double else { return }
            command("seek", String(max(0, seconds)), "absolute")
        case "mediaSession":
            guard let plan = request["plan"] as? [String: Any] else { return }
            nowPlaying.update(plan)
        case "toggleMute":
            command("cycle", "mute")
        case "setVolume":
            guard let value = request["value"] as? Double else { return }
            command("set", "volume", String(value))
        case "setSpeed":
            guard let value = request["value"] as? Double else { return }
            command("set", "speed", String(value))
        case "selectTracks":
            selectTracks(request)
        case "thumbnails":
            thumbnailPlan = request
            guard mpv != nil else { return }
            applyThumbnailPlan()
            command("thumbnail-reload")
        case "thumbnail":
            guard let time = request["time"] as? Double else { return }
            reportThumbnail(time)
        case "releaseStart":
            guard held else { return }
            held = false
            command("set", "pause", "no")
        case "mpv":
            command(request["args"] as? [String] ?? [])
        default:
            break
        }
    }

    func resetVolume() {
        command("set", "volume", "100")
        command("set", "mute", "no")
    }

    private func create() -> OpaquePointer? {
        guard let mpv = mpv_create() else { return nil }
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("mpv")
        try? FileManager.default.createDirectory(at: support, withIntermediateDirectories: true)
        var wid = Int64(Int(bitPattern: Unmanaged.passUnretained(layer).toOpaque()))
        mpv_set_option(mpv, "wid", MPV_FORMAT_INT64, &wid)
        let options = [
            ("vo", "apple_native"),
            ("hwdec", "videotoolbox"),
            ("ao", "audiounit"),
            ("config", "yes"),
            ("config-dir", support.path),
            ("video-sync", "audio"),
            ("cache", "yes"),
            ("cache-secs", "60"),
            ("demuxer-max-bytes", "96MiB"),
            ("demuxer-lavf-o", "allowed_extensions=ALL"),
            ("network-timeout", "15"),
            ("keep-open", "no"),
            ("sub-auto", "fuzzy"),
            ("sub-ass", "yes"),
            ("sub-ass-override", "scale"),
            ("audio-display", "no"),
            ("idle", "once"),
        ]
        options.forEach { mpv_set_option_string(mpv, $0.0, $0.1) }
        for line in customOptions.split(whereSeparator: \.isNewline) {
            let parts = line.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            mpv_set_option_string(mpv, String(parts[0]), parts.count > 1 ? String(parts[1]) : "")
        }
        if !audioFilter.isEmpty {
            mpv_set_option_string(mpv, "af", audioFilter)
        }
        guard mpv_initialize(mpv) >= 0 else {
            mpv_terminate_destroy(mpv)
            return nil
        }
        return mpv
    }

    private func load(_ url: String) {
        if mpv == nil {
            mpv = create()
        }
        guard let mpv else {
            error = "libmpv could not be created"
            return
        }
        mpv_set_property_string(mpv, "alang", audioLanguage)
        mpv_set_property_string(mpv, "slang", subtitleLanguage)
        if url.hasPrefix("http://127.0.0.1:") {
            mpv_set_property_string(mpv, "network-timeout", "90")
        }
        error = nil
        loaded = true
        matchedRate = 0
        tracksReportedAt = 0
        layer.isHidden = false
        held = thumbnailPlan["hold"] as? Bool == true
        if applyThumbnailPlan() {
            command("thumbnail-reload")
        }
        command("loadfile", url, "replace")
        mpv_set_property_string(mpv, "pause", held ? "yes" : "no")
        onPlayingChanged?(true)
    }

    private func stop() {
        guard let mpv else { return }
        command("stop")
        mpv_terminate_destroy(mpv)
        self.mpv = nil
        loaded = false
        held = false
        layer.isHidden = true
        matchDisplayRate(0)
        nowPlaying.deactivate()
        onPlayingChanged?(false)
    }

    @discardableResult
    private func applyThumbnailPlan() -> Bool {
        guard let mpv else { return false }
        guard thumbnailPlan["enabled"] as? Bool == true else {
            mpv_set_property_string(mpv, "thumbnails", "no")
            return false
        }
        let url = thumbnailPlan["url"] as? String ?? ""
        let headers = (thumbnailPlan["headers"] as? [[String]] ?? [])
            .filter { $0.count == 2 }
            .map { "\($0[0]): \($0[1])".replacingOccurrences(of: ",", with: "\\,") }
            .joined(separator: ",")
        let interval = max(5, thumbnailPlan["interval"] as? Double ?? 10)
        let options = [
            ("thumbnail-url", url),
            ("thumbnail-http-header-fields", headers),
            ("thumbnail-width", "320"),
            ("thumbnail-interval", String(interval)),
            ("thumbnail-keyframes", thumbnailPlan["keyframesOnly"] as? Bool == true ? "yes" : "no"),
            ("thumbnail-sweep", thumbnailPlan["sheet"] as? Bool == false ? "no" : "yes"),
            ("thumbnail-cache", thumbnailPlan["cache"] as? String ?? ""),
            ("thumbnail-delay", "0"),
            ("thumbnails", "yes"),
        ]
        options.forEach { mpv_set_property_string(mpv, $0.0, $0.1) }
        return !url.isEmpty
    }

    private func reportThumbnail(_ time: Double) {
        guard let mpv else { return }
        var result = mpv_node()
        let name = strdup("thumbnail")
        let position = strdup(String(time))
        defer {
            free(name)
            free(position)
        }
        var args: [UnsafePointer<CChar>?] = [UnsafePointer(name), UnsafePointer(position), nil]
        guard mpv_command_ret(mpv, &args, &result) >= 0 else { return }
        defer { mpv_free_node_contents(&result) }
        guard result.format == MPV_FORMAT_NODE_MAP, let list = result.u.list?.pointee else { return }
        var fields: [String: mpv_node] = [:]
        for index in 0..<Int(list.num) {
            guard let key = list.keys[index] else { continue }
            fields[String(cString: key)] = list.values[index]
        }
        guard let width = fields["w"]?.u.int64,
              let height = fields["h"]?.u.int64,
              let stride = fields["stride"]?.u.int64,
              let at = fields["time"]?.u.double_,
              let bytes = fields["data"]?.u.ba?.pointee,
              let data = bytes.data,
              width > 0, height > 0, stride >= width * 4,
              bytes.size >= Int(stride * height)
        else { return }
        fluxa_renderer_video_thumbnail(
            at,
            UInt32(width),
            UInt32(height),
            UInt32(stride),
            data.assumingMemoryBound(to: UInt8.self),
            bytes.size
        )
    }

    private func reportThumbnailProgress() {
        var info = mpv_node()
        guard let mpv, mpv_get_property(mpv, "thumbnail-info", MPV_FORMAT_NODE, &info) >= 0 else { return }
        defer { mpv_free_node_contents(&info) }
        guard info.format == MPV_FORMAT_NODE_MAP, let list = info.u.list?.pointee else { return }
        var done: Int64 = 0
        var count: Int64 = 0
        for index in 0..<Int(list.num) {
            guard let key = list.keys[index] else { continue }
            switch String(cString: key) {
            case "done": done = list.values[index].u.int64
            case "count": count = list.values[index].u.int64
            default: break
            }
        }
        if count > 0 { fluxa_renderer_video_thumbnail_progress(UInt32(done), UInt32(count)) }
    }

    private func matchDisplayRate(_ fps: Double) {
        #if os(tvOS)
        guard fps == 0 || double("video-params/w") > 0 else { return }
        matchedRate = fps
        let window = UIApplication.shared.connectedScenes
            .compactMap { ($0 as? UIWindowScene)?.windows.first }
            .first
        var format: CMVideoFormatDescription?
        if fps > 0 {
            CMVideoFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                codecType: kCMVideoCodecType_HEVC,
                width: Int32(double("video-params/w")),
                height: Int32(double("video-params/h")),
                extensions: nil,
                formatDescriptionOut: &format
            )
        }
        window?.avDisplayManager.preferredDisplayCriteria = format.map {
            AVDisplayCriteria(refreshRate: Float(fps), formatDescription: $0)
        }
        #endif
    }

    private func command(_ args: String...) {
        command(args)
    }

    private func command(_ args: [String]) {
        guard let mpv, !args.isEmpty else { return }
        var cargs = args.map { strdup($0) }
        defer { cargs.forEach { free($0) } }
        cargs.append(nil)
        cargs.withUnsafeMutableBufferPointer { buffer in
            buffer.baseAddress!.withMemoryRebound(to: UnsafePointer<CChar>?.self, capacity: buffer.count) {
                _ = mpv_command(mpv, $0)
            }
        }
    }

    private func drainEvents() {
        guard let mpv else { return }
        while let event = mpv_wait_event(mpv, 0), event.pointee.event_id != MPV_EVENT_NONE {
            guard event.pointee.event_id == MPV_EVENT_END_FILE else { continue }
            let end = event.pointee.data.assumingMemoryBound(to: mpv_event_end_file.self).pointee
            if end.reason == MPV_END_FILE_REASON_ERROR {
                let message = string("last-error/message") ?? string("last-error/error") ?? String(cString: mpv_error_string(end.error))
                error = String(message.trimmingCharacters(in: .whitespacesAndNewlines).prefix(180))
            }
        }
    }

    private func double(_ name: String) -> Double {
        var value = 0.0
        guard let mpv, mpv_get_property(mpv, name, MPV_FORMAT_DOUBLE, &value) >= 0 else { return 0 }
        return value
    }

    private func string(_ name: String) -> String? {
        guard let mpv, let value = mpv_get_property_string(mpv, name) else { return nil }
        defer { mpv_free(value) }
        return String(cString: value)
    }

    private func flag(_ name: String) -> Bool {
        var value: Int32 = 0
        guard let mpv, mpv_get_property(mpv, name, MPV_FORMAT_FLAG, &value) >= 0 else { return false }
        return value != 0
    }

    private func selectTracks(_ request: [String: Any]) {
        guard let mpv else { return }
        if let audio = request["audio"] as? String {
            mpv_set_property_string(mpv, "aid", audio)
        }
        if let subtitle = request["subtitle"] as? String {
            if string("secondary-sid") == subtitle { mpv_set_property_string(mpv, "secondary-sid", "no") }
            mpv_set_property_string(mpv, "sid", subtitle)
        } else if request["subtitlesOff"] as? Bool == true {
            mpv_set_property_string(mpv, "sid", "no")
        }
        tracksReportedAt = 0
    }

    private func reportTracks() {
        let now = CACurrentMediaTime()
        guard now - tracksReportedAt >= 1 else { return }
        tracksReportedAt = now
        let count = string("track-list/count").flatMap { Int($0) } ?? 0
        let tracks: [[String: Any]] = (0..<count).compactMap { index in
            let prefix = "track-list/\(index)"
            guard let id = string("\(prefix)/id"), let type = string("\(prefix)/type"), type == "audio" || type == "sub" else {
                return nil
            }
            let codec = string("\(prefix)/codec")
            var track: [String: Any] = [
                "id": id,
                "subtitle": type == "sub",
                "selected": flag("\(prefix)/selected") && string("\(prefix)/main-selection") != "1",
                "external": flag("\(prefix)/external"),
                "forced": flag("\(prefix)/forced"),
            ]
            track["language"] = string("\(prefix)/lang")
            track["title"] = string("\(prefix)/title") ?? codec?.uppercased()
            if type == "sub" { track["format"] = codec }
            return track
        }
        guard let data = try? JSONSerialization.data(withJSONObject: tracks) else { return }
        fluxa_renderer_video_tracks(String(decoding: data, as: UTF8.self))
    }

    private func report() {
        guard mpv != nil, loaded else { return }
        reportTracks()
        reportThumbnailProgress()
        fluxa_renderer_video_dialogue(string("secondary-sub-text/ass-full") ?? string("sub-text/ass-full") ?? "")
        if matchedRate == 0, double("container-fps") > 0 { matchDisplayRate(double("container-fps")) }
        let paused = flag("pause")
        let buffering = flag("paused-for-cache") || (flag("core-idle") && !paused)
        pip.status = (paused, double("time-pos"), double("duration"))
        fluxa_renderer_video_status(
            double("time-pos"),
            double("duration"),
            paused,
            flag("mute"),
            double("volume"),
            double("video-params/w") > 0,
            buffering ? 0 : -1,
            error
        )
    }
}
