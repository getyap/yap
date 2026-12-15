import FluidAudio
import Foundation
import YapCore

/// Download state of an on-device model, as shown in the Models tab.
enum LocalModelStatus: Equatable {
    case notDownloaded
    /// `progress` in [0, 1]; `preparing` while Core ML compiles the downloaded bundles.
    case downloading(progress: Double, preparing: Bool)
    case downloaded
    case failed(String)
}

/// Owns downloadable on-device models: download, delete, warm-up, and transcription.
@MainActor
final class LocalModelManager: ObservableObject {
    @Published private(set) var status: [TranscriptionModelID: LocalModelStatus] = [:]

    let cleanup = TranscriptCleanup()
    @Published private(set) var cleanupInstalled = TranscriptCleanup.installed
    @Published private(set) var cleanupError: String?
    @Published private(set) var cleanupTask: Task<Void, Never>?

    func downloadCleanup(onReady: @escaping @MainActor () -> Void) {
        guard cleanupTask == nil else { return }
        cleanupError = nil
        cleanupTask = Task {
            defer {
                cleanupInstalled = TranscriptCleanup.installed
                cleanupTask = nil
            }
            do {
                try await cleanup.install()
                if !Task.isCancelled { onReady() }
            } catch {
                if !Task.isCancelled { cleanupError = "Download failed. Try again." }
            }
        }
    }

    func deleteCleanup() {
        guard cleanupTask == nil else { return }
        cleanupError = nil
        cleanupTask = Task {
            do { try await cleanup.delete() }
            catch { cleanupError = "Couldn’t remove the cleanup model." }
            cleanupInstalled = TranscriptCleanup.installed
            cleanupTask = nil
        }
    }

    private var downloadTasks: [TranscriptionModelID: Task<Void, Never>] = [:]
    private var downloadTokens: [TranscriptionModelID: UUID] = [:]
    private let engine = ParakeetEngine(idleUnloadDelay: 10 * 60)

    init() {
        refresh()
    }

    /// Models whose files are on disk and ready to load.
    var downloaded: Set<TranscriptionModelID> {
        Set(status.compactMap { $0.value == .downloaded ? $0.key : nil })
    }

    func status(of id: TranscriptionModelID) -> LocalModelStatus {
        guard id.needsDownload else { return .downloaded }
        return status[id] ?? .notDownloaded
    }

    /// Re-reads what is on disk, leaving in-flight downloads alone.
    func refresh() {
        cleanupInstalled = TranscriptCleanup.installed
        for id in TranscriptionModelID.allCases where id.needsDownload {
            if case .downloading = status[id] { continue }
            if case .failed = status[id], !Self.isOnDisk(id) { continue }
            let fresh: LocalModelStatus = Self.isOnDisk(id) ? .downloaded : .notDownloaded
            if status[id] != fresh {
                status[id] = fresh
            }
        }
    }

    // MARK: - Download

    func download(_ id: TranscriptionModelID, onFinished: @escaping @MainActor (Bool) -> Void = { _ in }) {
        guard id.needsDownload, downloadTasks[id] == nil else { return }
        status[id] = .downloading(progress: 0, preparing: false)
        let token = UUID()
        downloadTokens[id] = token

        let tracker = DownloadProgressTracker { [weak self] progress, preparing in
            Task { @MainActor [weak self] in
                guard let self, self.downloadTokens[id] == token else { return }
                self.status[id] = .downloading(progress: progress, preparing: preparing)
            }
        }

        downloadTasks[id] = Task { [weak self] in
            var outcome: LocalModelStatus
            do {
                try FileManager.default.createDirectory(at: AppPaths.modelsDir(), withIntermediateDirectories: true)
                _ = try await AsrModels.download(
                    to: Self.directory(for: id),
                    version: .ultra,
                    progressHandler: { tracker.handle($0) }
                )
                try Task.checkCancellation()
                outcome = Self.isOnDisk(id) ? .downloaded : .failed("The download didn't finish. Try again.")
            } catch {
                if Task.isCancelled || error is CancellationError {
                    outcome = Self.isOnDisk(id) ? .downloaded : .notDownloaded
                } else {
                    fputs("yap: model download failed: \(error)\n", stderr)
                    outcome = .failed(Self.describe(error))
                }
            }
            // A cancelled run must not overwrite a newer download of the same model.
            guard let self, self.downloadTokens[id] == token else { return }
            self.downloadTasks[id] = nil
            self.downloadTokens[id] = nil
            self.status[id] = outcome
            onFinished(outcome == .downloaded)
        }
    }

    func cancelDownload(_ id: TranscriptionModelID) {
        downloadTasks[id]?.cancel()
        downloadTasks[id] = nil
        downloadTokens[id] = nil
        status[id] = Self.isOnDisk(id) ? .downloaded : .notDownloaded
    }

    /// Moves the model's files to the Trash (or deletes them if the Trash is unavailable).
    func delete(_ id: TranscriptionModelID) {
        cancelDownload(id)
        Task { await engine.unload() }
        let dir = Self.directory(for: id)
        if FileManager.default.fileExists(atPath: dir.path) {
            do {
                try FileManager.default.trashItem(at: dir, resultingItemURL: nil)
            } catch {
                try? FileManager.default.removeItem(at: dir)
            }
        }
        status[id] = .notDownloaded
    }

    // MARK: - Transcription

    /// Starts loading the model in the background so it is warm by the time recording ends.
    func prewarm(_ id: TranscriptionModelID) {
        guard id == .parakeetUltra, status(of: id) == .downloaded else { return }
        let dir = Self.directory(for: id)
        Task { await engine.prewarm(directory: dir) }
    }

    func transcribe(_ id: TranscriptionModelID, samples: [Int16]) async throws -> String {
        guard id == .parakeetUltra else { throw LocalModelError.unsupported }
        guard Self.isOnDisk(id) else {
            refresh()
            throw LocalModelError.notDownloaded
        }
        return try await engine.transcribe(samples: samples, directory: Self.directory(for: id))
    }

    /// Frees model memory now (used when the user switches away from a local model).
    func unload() {
        Task { await engine.unload() }
    }

    // MARK: - Paths

    /// `…/Yap/models/parakeet-ultra-coreml`. FluidAudio resolves `<parent>/<repo folder>`, so the
    /// folder name must match its repo folder.
    nonisolated static func directory(for id: TranscriptionModelID) -> URL {
        AppPaths.modelsDir().appendingPathComponent(Repo.parakeetUltra.folderName, isDirectory: true)
    }

    nonisolated static func isOnDisk(_ id: TranscriptionModelID) -> Bool {
        guard id == .parakeetUltra else { return !id.needsDownload }
        return AsrModels.modelsExist(at: directory(for: id), version: .ultra)
    }

    nonisolated private static func describe(_ error: Error) -> String {
        if let urlError = error as? URLError {
            switch urlError.code {
            case .notConnectedToInternet, .networkConnectionLost:
                return "You're offline. Connect to the internet and try again."
            case .timedOut:
                return "Hugging Face took too long to respond. Try again."
            default:
                break
            }
        }
        return "Couldn't download the model. Try again."
    }
}

enum LocalModelError: LocalizedError {
    case unsupported
    case notDownloaded

    var errorDescription: String? {
        switch self {
        case .unsupported: return "This model can't run on this Mac."
        case .notDownloaded: return "The model isn't downloaded."
        }
    }
}

/// Folds FluidAudio's progress into one monotonic fraction for the whole model.
///
/// `AsrModels.download` runs one operation per Core ML bundle, each reporting download as 0–0.5 and
/// compile as 0.5–1. The first operation fetches every file in the repo; later ones find them cached
/// and only compile. So: bytes map to 0–90%, and once compiling starts the row says "Preparing…".
private final class DownloadProgressTracker: @unchecked Sendable {
    private let lock = NSLock()
    private var reported = 0.0
    private var preparing = false
    private let onChange: @Sendable (Double, Bool) -> Void

    init(onChange: @escaping @Sendable (Double, Bool) -> Void) {
        self.onChange = onChange
    }

    func handle(_ progress: DownloadProgress) {
        lock.lock()
        switch progress.phase {
        case .listing:
            break
        case .downloading:
            let bytesFraction = min(max(progress.fractionCompleted / 0.5, 0), 1)
            reported = max(reported, 0.9 * bytesFraction)
        case .compiling:
            preparing = true
            reported = max(reported, 0.9)
        }
        let overall = min(reported, 0.99)
        let isPreparing = preparing
        lock.unlock()
        onChange(overall, isPreparing)
    }
}

/// Holds one loaded Parakeet model, loads it on demand, and frees it after idle time.
/// Reloading takes ~0.2 s and starts when recording starts, so unloading costs no visible latency.
actor ParakeetEngine {
    private var manager: AsrManager?
    private var loadTask: Task<AsrManager, Error>?
    private var idleTask: Task<Void, Never>?
    private let idleUnloadDelay: TimeInterval

    init(idleUnloadDelay: TimeInterval) {
        self.idleUnloadDelay = idleUnloadDelay
    }

    func prewarm(directory: URL) async {
        idleTask?.cancel()
        _ = try? await load(directory: directory)
        scheduleIdleUnload()
    }

    func transcribe(samples: [Int16], directory: URL) async throws -> String {
        idleTask?.cancel()
        defer { scheduleIdleUnload() }
        let asr = try await load(directory: directory)

        let scale: Float = 1.0 / 32_768.0
        var floats = samples.map { Float($0) * scale }
        // Parakeet rejects clips under 0.3 s; pad very short taps with silence.
        let minimum = ASRConstants.minimumRequiredSamples(forSampleRate: 16_000)
        if floats.count < minimum {
            floats.append(contentsOf: [Float](repeating: 0, count: minimum - floats.count))
        }

        var state = TdtDecoderState.make(decoderLayers: await asr.decoderLayerCount)
        let result = try await asr.transcribe(floats, decoderState: &state)
        return result.text
    }

    func unload() async {
        idleTask?.cancel()
        idleTask = nil
        loadTask?.cancel()
        loadTask = nil
        if let manager {
            await manager.cleanup()
        }
        manager = nil
    }

    private func load(directory: URL) async throws -> AsrManager {
        if let manager { return manager }
        if let loadTask { return try await loadTask.value }
        let task = Task { () throws -> AsrManager in
            let models = try await AsrModels.load(from: directory, version: .ultra)
            let asr = AsrManager(config: .default)
            try await asr.loadModels(models)
            return asr
        }
        loadTask = task
        do {
            let asr = try await task.value
            if loadTask == task {
                manager = asr
                loadTask = nil
            }
            return asr
        } catch {
            if loadTask == task { loadTask = nil }
            throw error
        }
    }

    private func scheduleIdleUnload() {
        idleTask?.cancel()
        let delay = idleUnloadDelay
        idleTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(delay * 1_000_000_000))
            guard !Task.isCancelled else { return }
            await self?.unloadIfIdle()
        }
    }

    private func unloadIfIdle() async {
        await unload()
    }
}
