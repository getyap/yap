import Foundation

/// Runs something once after a while, unless cancelled first.
///
/// Cancelling leaves nothing behind. A cancelled `Task.sleep`, like a cancelled `asyncAfter`, keeps its
/// timer, its memory and a wakeup of the Mac until the time it was set for.
public final class Deadline: Sendable {
    private let timer: any DispatchSourceTimer & Sendable

    public init(after seconds: Double, on queue: DispatchQueue = .global(qos: .userInitiated), _ action: @escaping @Sendable () -> Void) {
        let source = DispatchSource.makeTimerSource(queue: queue)
        source.schedule(deadline: .now() + seconds, leeway: .milliseconds(Int(min(1, seconds / 20) * 1_000)))
        source.setEventHandler(handler: action)
        source.activate()
        timer = source as! DispatchSource
    }

    deinit { cancel() }

    public func cancel() { timer.cancel() }
}
