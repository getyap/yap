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
    private let engine = LocalAsrEngine(idleUnloadDelay: 10 * 60)

    init() {
        refresh()
    }

    /// Whether the model can be used now. Looks at the disk, but only for this model's files.
    func isReady(_ id: TranscriptionModelID) -> Bool {
        if case .downloading = status[id] { return false }
        return Self.isOnDisk(id)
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
                let modelsRoot = AppPaths.modelsDir()
                try FileManager.default.createDirectory(at: modelsRoot, withIntermediateDirectories: true)
                switch id {
                case .parakeetUltra:
                    _ = try await AsrModels.download(
                        to: Self.directory(for: id),
                        version: .ultra,
                        progressHandler: { tracker.handle($0) }
                    )
                case .bark3:
                    _ = try await AsrModels.download(
                        to: Self.directory(for: id),
                        version: .bark3,
                        progressHandler: { tracker.handle($0) }
                    )
                case .parakeetUnified:
                    try await ModelHub.download(
                        .parakeetUnified,
                        to: modelsRoot,
                        variant: "offline",
                        progressHandler: { tracker.handle($0) }
                    )
                case .cohereTranscribe2Nano:
                    try await ModelHub.download(
                        .cohereTranscribe2NanoCoreml,
                        to: modelsRoot,
                        variant: "base",
                        progressHandler: { tracker.handle($0) }
                    )
                case .cohereTranscribe2:
                    try await ModelHub.download(
                        .cohereTranscribe2Coreml,
                        to: modelsRoot,
                        variant: "base",
                        progressHandler: { tracker.handle($0) }
                    )
                case .cloud, .appleSpeech:
                    break
                }
                try Task.checkCancellation()
                outcome = Self.isOnDisk(id) ? .downloaded : .failed("The download didn't finish. Try again.")
            } catch {
                if Task.isCancelled || error is CancellationError {
                    outcome = Self.isOnDisk(id) ? .downloaded : .notDownloaded
                } else {
                    fputs("yap: model download failed (\(id.rawValue)): \(error)\n", stderr)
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
        Task { await engine.unload(ifLoaded: id) }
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
        guard id.needsDownload, isReady(id) else { return }
        let dir = Self.directory(for: id)
        Task { await engine.prewarm(id: id, directory: dir) }
    }

    func transcribe(_ id: TranscriptionModelID, samples: [Int16]) async throws -> String {
        guard id.needsDownload else { throw LocalModelError.unsupported }
        guard Self.isOnDisk(id) else {
            refresh()
            throw LocalModelError.notDownloaded
        }
        if TestFaults.trips(.modelCorrupt) { throw LocalModelError.unsupported }
        return try await engine.transcribe(id: id, samples: samples, directory: Self.directory(for: id))
    }

    /// Frees model memory now (used when the user switches away from a local model).
    func unload() {
        Task { await engine.unload() }
    }

    // MARK: - Paths

    nonisolated private static func repo(for id: TranscriptionModelID) -> Repo? {
        switch id {
        case .parakeetUltra: return .parakeetUltra
        case .bark3: return .bark3
        case .parakeetUnified: return .parakeetUnified
        case .cohereTranscribe2Nano: return .cohereTranscribe2NanoCoreml
        case .cohereTranscribe2: return .cohereTranscribe2Coreml
        case .cloud, .appleSpeech: return nil
        }
    }

    /// FluidAudio resolves `<modelsRoot>/<repo.folderName>`, so the folder matches its repo folder.
    nonisolated static func directory(for id: TranscriptionModelID) -> URL {
        let folder = repo(for: id)?.folderName ?? id.rawValue
        return AppPaths.modelsDir().appendingPathComponent(folder, isDirectory: true)
    }

    nonisolated static func isOnDisk(_ id: TranscriptionModelID) -> Bool {
        let dir = directory(for: id)
        let fm = FileManager.default
        switch id {
        case .cloud, .appleSpeech:
            return true
        case .parakeetUltra:
            return AsrModels.modelsExist(at: dir, version: .ultra)
        case .bark3:
            return AsrModels.modelsExist(at: dir, version: .bark3)
        case .parakeetUnified:
            let family = UnifiedModelFamily.parakeetEnglish
            let required = [
                family.offlineEncoderFile(precision: .int8),
                family.decoderFile,
                family.jointDecisionFile,
                family.vocab,
            ]
            return required.allSatisfy { fm.fileExists(atPath: dir.appendingPathComponent($0).path) }
        case .cohereTranscribe2Nano:
            let required = [
                ModelNames.CohereTranscribe.encoderV3CompiledFile,
                ModelNames.CohereTranscribe.decoderCacheExternalV5Int8CompiledFile,
                ModelNames.CohereTranscribe.crossKVCompiledFile,
                ModelNames.CohereTranscribe.vocab,
            ]
            return required.allSatisfy { fm.fileExists(atPath: dir.appendingPathComponent($0).path) }
        case .cohereTranscribe2:
            let required = [
                ModelNames.CohereTranscribe.encoderV3CompiledFile,
                ModelNames.CohereTranscribe.decoderCacheExternalV5CompiledFile,
                ModelNames.CohereTranscribe.crossKVCompiledFile,
                ModelNames.CohereTranscribe.vocab,
            ]
            return required.allSatisfy { fm.fileExists(atPath: dir.appendingPathComponent($0).path) }
        }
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

/// Holds at most one loaded local ASR backend, loads on demand, switches cleanly when the user
/// picks another model, and frees memory after idle time.
actor LocalAsrEngine {
    private enum LoadedBackend {
        case tdt(AsrManager)
        case unified(UnifiedAsrManager)
        case cohere(CoherePipeline, CoherePipeline.LoadedModels)
    }

    private var loadedId: TranscriptionModelID?
    private var backend: LoadedBackend?
    private var loadingId: TranscriptionModelID?
    private var loadTask: Task<LoadedBackend, Error>?
    private var idleTimer: Deadline?
    /// Counts uses, so that a timer that was already firing when the next one began does nothing.
    private var idleUse = 0
    private let idleUnloadDelay: TimeInterval

    init(idleUnloadDelay: TimeInterval) {
        self.idleUnloadDelay = idleUnloadDelay
    }

    func prewarm(id: TranscriptionModelID, directory: URL) async {
        cancelIdleUnload()
        _ = try? await load(id: id, directory: directory)
        scheduleIdleUnload()
    }

    func transcribe(id: TranscriptionModelID, samples: [Int16], directory: URL) async throws -> String {
        cancelIdleUnload()
        defer { scheduleIdleUnload() }
        let active = try await load(id: id, directory: directory)

        let inputSamples: [Int16]
        if case .cohere = active {
            // Trim dead leading/trailing silence before AED mel/CMVN so short push-to-talk
            // clips aren't dominated by pre-speech silence.
            inputSamples = AudioUtils.trimSilence(samples: samples)
        } else {
            inputSamples = samples
        }

        let scale: Float = 1.0 / 32_768.0
        var floats = inputSamples.map { Float($0) * scale }
        let minimum = ASRConstants.minimumRequiredSamples(forSampleRate: 16_000)
        if floats.count < minimum {
            floats.append(contentsOf: [Float](repeating: 0, count: minimum - floats.count))
        }

        switch active {
        case .tdt(let asr):
            var state = TdtDecoderState.make(decoderLayers: await asr.decoderLayerCount)
            let result = try await asr.transcribe(floats, decoderState: &state)
            return result.text
        case .unified(let unified):
            return try await unified.transcribe(floats)
        case .cohere(let pipeline, let models):
            let result = try await pipeline.transcribeLong(
                audio: floats,
                models: models,
                language: nil,
                transcriptMode: .verbatim
            )
            return result.text
        }
    }

    func unload(ifLoaded target: TranscriptionModelID) async {
        if loadedId == target || loadingId == target {
            await unload()
        }
    }

    func unload() async {
        cancelIdleUnload()
        loadTask?.cancel()
        loadTask = nil
        loadingId = nil
        if let backend {
            switch backend {
            case .tdt(let asr):
                await asr.cleanup()
            case .unified(let unified):
                await unified.cleanup()
            case .cohere:
                break
            }
        }
        backend = nil
        loadedId = nil
    }

    private func load(id: TranscriptionModelID, directory: URL) async throws -> LoadedBackend {
        if loadedId == id, let backend { return backend }
        if loadingId == id, let loadTask { return try await loadTask.value }
        await unload()

        loadingId = id
        let task = Task { () throws -> LoadedBackend in
            switch id {
            case .parakeetUltra:
                let models = try await AsrModels.load(from: directory, version: .ultra)
                let asr = AsrManager(config: .default)
                try await asr.loadModels(models)
                return .tdt(asr)
            case .bark3:
                let models = try await AsrModels.load(from: directory, version: .bark3)
                let asr = AsrManager(config: .default)
                try await asr.loadModels(models)
                return .tdt(asr)
            case .parakeetUnified:
                let manager = UnifiedAsrManager(
                    config: UnifiedConfig(family: .parakeetEnglish),
                    encoderPrecision: .int8
                )
                try await manager.loadModels(from: directory)
                return .unified(manager)
            case .cohereTranscribe2Nano:
                let models = try await CoherePipeline.loadModels(
                    encoderDir: directory,
                    decoderDir: directory,
                    vocabDir: directory,
                    model: .transcribe2Nano,
                    wordTimestamps: false
                )
                return .cohere(CoherePipeline(), models)
            case .cohereTranscribe2:
                let models = try await CoherePipeline.loadModels(
                    encoderDir: directory,
                    decoderDir: directory,
                    vocabDir: directory,
                    model: .transcribe2,
                    wordTimestamps: false
                )
                return .cohere(CoherePipeline(), models)
            case .cloud, .appleSpeech:
                throw LocalModelError.unsupported
            }
        }
        loadTask = task
        do {
            let loaded = try await task.value
            if loadTask == task {
                backend = loaded
                loadedId = id
                loadTask = nil
                loadingId = nil
            }
            return loaded
        } catch {
            if loadTask == task {
                loadTask = nil
                loadingId = nil
            }
            throw error
        }
    }

    private func scheduleIdleUnload() {
        cancelIdleUnload()
        idleTimer = Deadline(after: idleUnloadDelay) { [weak self, use = idleUse] in
            Task { await self?.unload(ifUnusedSince: use) }
        }
    }

    private func cancelIdleUnload() {
        idleTimer?.cancel()
        idleTimer = nil
        idleUse += 1
    }

    /// Unless a dictation got in between the timer and this.
    private func unload(ifUnusedSince use: Int) async {
        if use == idleUse { await unload() }
    }
}
