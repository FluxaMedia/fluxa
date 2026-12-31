import AVFoundation
import AVKit
import CoreMedia
import FluxaRendererFFI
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

    private var playing = false
    private var media: NSDictionary?
    private var matchedRate = 0.0
    private var reportedAt = 0.0

    init() {
        layer.backgroundColor = UIColor.black.cgColor
        layer.videoGravity = .resizeAspect
        layer.isHidden = true
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("mpv")
        fluxa_video_attach(Unmanaged.passUnretained(layer).toOpaque(), support.path)
    }

    func tick() {
        let now = CACurrentMediaTime()
        guard now - reportedAt >= 0.25, let value = fluxa_video_report() else { return }
        reportedAt = now
        let json = String(cString: value)
        fluxa_renderer_string_free(value)
        guard let report = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return }
        apply(report)
    }

    func resetVolume() {
        fluxa_video_reset_volume()
    }

    private func apply(_ report: [String: Any]) {
        let number = { (key: String) in report[key] as? Double ?? 0 }
        let now = report["playing"] as? Bool ?? false
        if now != playing {
            playing = now
            layer.isHidden = !now
            if !now {
                matchedRate = 0
                media = nil
                matchDisplayRate(0, width: 0, height: 0)
                nowPlaying.deactivate()
            }
            onPlayingChanged?(now)
        }
        guard playing else { return }
        pip.status = (report["paused"] as? Bool ?? false, number("position"), number("duration"))
        if matchedRate == 0, number("fps") > 0, number("width") > 0 {
            matchedRate = number("fps")
            matchDisplayRate(matchedRate, width: number("width"), height: number("height"))
        }
        if let plan = report["media"] as? [String: Any], media != plan as NSDictionary {
            media = plan as NSDictionary
            nowPlaying.update(plan)
        }
    }

    private func matchDisplayRate(_ fps: Double, width: Double, height: Double) {
        #if os(tvOS)
        let window = UIApplication.shared.connectedScenes
            .compactMap { ($0 as? UIWindowScene)?.windows.first }
            .first
        var format: CMVideoFormatDescription?
        if fps > 0 {
            CMVideoFormatDescriptionCreate(
                allocator: kCFAllocatorDefault,
                codecType: kCMVideoCodecType_HEVC,
                width: Int32(width),
                height: Int32(height),
                extensions: nil,
                formatDescriptionOut: &format
            )
        }
        window?.avDisplayManager.preferredDisplayCriteria = format.map {
            AVDisplayCriteria(refreshRate: Float(fps), formatDescription: $0)
        }
        #endif
    }
}
