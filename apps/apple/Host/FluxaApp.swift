import SwiftUI
import UIKit

@main
struct FluxaApp: App {
    var body: some Scene {
        WindowGroup {
            FluxaRootView()
                .ignoresSafeArea()
                .onOpenURL { NotificationCenter.default.post(name: FluxaHostView.openURL, object: $0) }
        }
    }
}

struct FluxaRootView: UIViewRepresentable {
    func makeUIView(context: Context) -> FluxaHostView {
        FluxaHostView()
    }

    func updateUIView(_ view: FluxaHostView, context: Context) {}
}

@MainActor
final class FluxaHostView: UIView {
    private let renderer = FluxaNativeRendererView()
    #if os(iOS)
    private lazy var externalDisplay = FluxaExternalDisplay(video: renderer.video.layer) { [weak self] active in
        self?.externalDisplayChanged(active)
    }
    #endif

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .black
        layer.addSublayer(renderer.video.layer)
        addSubview(renderer)
        renderer.video.onPlayingChanged = { [weak self] playing in
            UIApplication.shared.isIdleTimerDisabled = playing
            #if os(iOS)
            self?.externalDisplay.playing = playing
            #endif
        }
        renderer.onActions = { print("Unhandled native actions: \($0)") }
        let dataDir = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("fluxa-native")
        try? FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
        var thumbnails = dataDir.appendingPathComponent("seek-thumbnails")
        try? FileManager.default.createDirectory(at: thumbnails, withIntermediateDirectories: true)
        var backup = URLResourceValues()
        backup.isExcludedFromBackup = true
        try? thumbnails.setResourceValues(backup)
        renderer.startSession(dataDir: dataDir.path)
        NotificationCenter.default.addObserver(
            forName: FluxaHostView.openURL,
            object: nil,
            queue: .main
        ) { [weak self] note in
            guard let url = note.object as? URL else { return }
            MainActor.assumeIsolated { self?.open(url) }
        }
    }

    required init?(coder: NSCoder) {
        fatalError("init(coder:) is not supported")
    }

    static let openURL = Notification.Name("FluxaOpenURL")

    override func layoutSubviews() {
        super.layoutSubviews()
        renderer.frame = bounds
        if renderer.video.layer.superlayer === layer {
            renderer.video.layer.frame = bounds
        }
    }

    #if os(iOS)
    private func externalDisplayChanged(_ active: Bool) {
        if !active {
            layer.insertSublayer(renderer.video.layer, below: renderer.layer)
            renderer.video.layer.contentsScale = traitCollection.displayScale
            renderer.video.resetVolume()
            setNeedsLayout()
        }
        renderer.setExternalDisplay(active)
    }
    #endif

    private func open(_ url: URL) {
        if url.host == "external-return" {
            renderer.externalReturned(url)
            return
        }
        guard let data = try? JSONSerialization.data(withJSONObject: ["type": "openLink", "url": url.absoluteString]),
              let json = String(data: data, encoding: .utf8) else { return }
        renderer.pushAction(json)
    }
}
