import AVFoundation
import CoreText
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

enum FirstLaunch {
    static let completedKey = "yap.hasCompletedOnboarding"

    /// Loads what the welcome window draws with: the graphics driver and the system font. Every other
    /// launch shows no window, and leaves these alone.
    ///
    /// Nothing from AppKit, which the main thread is starting up at the same time. Classes that set each
    /// other up on first use can deadlock when two threads begin at opposite ends.
    static func prepareWelcomeWindow() {
        guard !AppPaths.defaults.bool(forKey: completedKey) else { return }
        DispatchQueue.global(qos: .userInteractive).async {
            _ = MTLCreateSystemDefaultDevice()
        }
        DispatchQueue.global(qos: .userInteractive).async {
            guard let font = CTFontCreateUIFontForLanguage(.system, 13, nil) else { return }
            let text = NSAttributedString(string: "Yap", attributes: [.init(kCTFontAttributeName as String): font])
            _ = CTLineGetTypographicBounds(CTLineCreateWithAttributedString(text), nil, nil, nil)
        }
    }
}
