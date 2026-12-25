import AppKit
import AVFoundation
import Metal
import YapCore

/// Something worked out on another thread from the moment this is made.
///
/// The main thread spends the first 40 ms or so of a launch connecting to the window server, mostly
/// waiting. What the launch needs next can be ready by then.
final class HeadStart<Value: Sendable>: @unchecked Sendable {
    private let done = DispatchGroup()
    private var result: Value?

    init(_ work: @escaping @Sendable () -> Value) {
        DispatchQueue.global(qos: .userInteractive).async(group: done) { self.result = work() }
    }

    /// Waits for it if it isn't ready.
    var value: Value {
        done.wait()
        return result!
    }
}

/// What Yap has been allowed to do. Asking takes a few milliseconds of talking to another process.
struct Permissions: Sendable {
    let accessibility: Bool
    let microphone: Bool

    static func current() -> Permissions {
        Permissions(
            accessibility: ShortcutManager.hasAccessibilityPermission(prompt: false),
            microphone: AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
        )
    }
}

enum FirstLaunch {
    static let completedKey = "yap.hasCompletedOnboarding"

    /// Loads what the welcome window draws with: the graphics driver, the system font and the symbols.
    /// Every other launch shows no window, and leaves these alone.
    static func prepareWelcomeWindow() {
        guard !AppPaths.defaults.bool(forKey: completedKey) else { return }
        DispatchQueue.global(qos: .userInteractive).async {
            _ = MTLCreateSystemDefaultDevice()
        }
        DispatchQueue.global(qos: .userInteractive).async {
            _ = Bundle.main.localizedString(forKey: "", value: nil, table: nil)
            _ = ("Yap" as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 13)])
            _ = NSImage(systemSymbolName: "mic.fill", accessibilityDescription: nil)?.cgImage(forProposedRect: nil, context: nil, hints: nil)
        }
    }
}
