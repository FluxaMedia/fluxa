#if os(iOS)
import UIKit

@MainActor
final class FluxaExternalDisplay {
    private let video: CALayer
    private let changed: (Bool) -> Void
    private var window: UIWindow?
    private var observers: [NSObjectProtocol] = []

    var playing = false {
        didSet { update() }
    }

    init(video: CALayer, changed: @escaping (Bool) -> Void) {
        self.video = video
        self.changed = changed
        for name in [UIScreen.didConnectNotification, UIScreen.didDisconnectNotification] {
            observers.append(
                NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) {
                    [weak self] _ in
                    MainActor.assumeIsolated { self?.update() }
                }
            )
        }
    }

    private func update() {
        let screen = playing ? UIScreen.screens.first { $0 != UIScreen.main } : nil
        guard window?.screen != screen else { return }
        let wasActive = window != nil
        window?.isHidden = true
        window = screen.map(present)
        if window != nil || wasActive {
            changed(window != nil)
        }
    }

    private func present(on screen: UIScreen) -> UIWindow {
        let window = UIWindow(frame: screen.bounds)
        window.screen = screen
        let root = UIViewController()
        root.view.backgroundColor = .black
        window.rootViewController = root
        window.isHidden = false
        root.view.layer.addSublayer(video)
        video.frame = screen.bounds
        video.contentsScale = screen.scale
        return window
    }
}
#endif
