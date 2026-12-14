import Foundation

/// Core Audio can block indefinitely. A cancelled operation must never publish a
/// recorder, even if the driver returns after another shortcut press.
@MainActor
public final class MicrophoneStartup<Recorder: Sendable> {
    public enum Failure: Error { case timedOut }

    private let queue: OperationQueue
    private var pending: BlockOperation?
    private var timer: Task<Void, Never>?

    public init(queue: OperationQueue) {
        self.queue = queue
    }

    public func cancel() {
        timer?.cancel()
        timer = nil
        pending?.cancel()
        pending = nil
    }

    public func start(
        timeout: Duration = .seconds(5),
        open: @escaping @Sendable (_ cancelled: @Sendable () -> Bool) throws -> Recorder,
        discard: @escaping @Sendable (Recorder) -> Void,
        completion: @escaping @MainActor (Result<Recorder, Error>) -> Void
    ) {
        cancel()
        let operation = BlockOperation()
        pending = operation
        timer = Task { [weak self] in
            do { try await Task.sleep(for: timeout) } catch { return }
            guard !Task.isCancelled else { return }
            self?.cancel()
            completion(.failure(Failure.timedOut))
        }
        operation.addExecutionBlock { [weak self, weak operation, queue] in
            guard let operation, !operation.isCancelled else { return }
            let result = Result { try open { operation.isCancelled } }
            Task { @MainActor [weak self] in
                guard let self, self.pending === operation else {
                    if case .success(let recorder) = result {
                        queue.addOperation { discard(recorder) }
                    }
                    return
                }
                self.timer?.cancel()
                self.timer = nil
                self.pending = nil
                completion(result)
            }
        }
        queue.addOperation(operation)
    }
}
