import CoreML
import CryptoKit
import Foundation
import YapCore

/// Separate from ASR so switching models or using offline fallback keeps cleanup available.
actor TranscriptCleanup {
    nonisolated static let directory = AppPaths.modelsDir().appendingPathComponent("cleanup-v3")
    private var tagger: CleanupTagger?
    private var idle: Deadline?
    /// Counts uses, so that a timer that was already firing when the next one began does nothing.
    private var use = 0

    nonisolated static var installed: Bool {
        ["tagger.mlmodelc", "runtime.json", "tokenizer.json"].allSatisfy {
            FileManager.default.fileExists(atPath: directory.appendingPathComponent($0).path)
        }
    }

    /// Loads the model, which takes about a quarter of a second, while the user is still speaking.
    func prewarm() {
        guard tagger == nil, Self.installed else { return }
        _ = clean("Ready.", source: .cloud) // Its first use is slower too.
    }

    func clean(_ raw: String, source: TranscriptionModelID) -> String {
        do {
            if tagger == nil { tagger = try CleanupTagger(directory: Self.directory) }
            idle?.cancel()
            use += 1
            idle = Deadline(after: 600) { [weak self, use] in
                Task { await self?.unload(ifUnusedSince: use) }
            }
            return try tagger?.clean(raw, source: source) ?? raw
        } catch {
            return raw
        }
    }

    private func unload(ifUnusedSince use: Int) {
        if use == self.use { unload() }
    }

    func unload() {
        idle?.cancel()
        idle = nil
        tagger = nil
    }

    func delete() throws {
        unload()
        try FileManager.default.trashItem(at: Self.directory, resultingItemURL: nil)
    }

    func install() async throws {
        let url = URL(string: "https://github.com/anomalyco/hex/releases/download/model-cleanup-tagger-3/HexCleanupTagger-3-macos.zip")!
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.httpCookieStorage = nil
        config.httpShouldSetCookies = false
        config.urlCredentialStorage = nil
        let session = URLSession(configuration: config)
        defer { session.finishTasksAndInvalidate() }
        let (archive, response) = try await session.download(from: url)
        defer { try? FileManager.default.removeItem(at: archive) }
        guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw URLError(.badServerResponse) }
        let digest = SHA256.hash(data: try Data(contentsOf: archive, options: .mappedIfSafe))
        guard digest.map({ String(format: "%02x", $0) }).joined() ==
            "7fe0c6d2d0330ad0ed7ceaf82c518cef4c04b12b28dfd12490a7dca9cdc1f603"
        else { throw URLError(.cannotDecodeContentData) }

        let fm = FileManager.default
        let staging = AppPaths.modelsDir().appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: staging, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: staging) }
        let unzip = Process()
        unzip.executableURL = URL(fileURLWithPath: "/usr/bin/ditto")
        unzip.arguments = ["-x", "-k", archive.path, staging.path]
        try unzip.run()
        unzip.waitUntilExit()
        guard unzip.terminationStatus == 0 else { throw URLError(.cannotDecodeContentData) }
        try Task.checkCancellation()
        let bundle = staging.appendingPathComponent("cleanup-v3")
        let package = bundle.appendingPathComponent("CleanupTaggerV3.mlpackage")
        let compiled = try await MLModel.compileModel(at: package)
        defer { try? fm.removeItem(at: compiled) }
        try fm.moveItem(at: compiled, to: bundle.appendingPathComponent("tagger.mlmodelc"))
        try fm.removeItem(at: package)
        _ = try CleanupTagger(directory: bundle)
        try Task.checkCancellation()
        if fm.fileExists(atPath: Self.directory.path) {
            _ = try fm.replaceItemAt(Self.directory, withItemAt: bundle)
        } else {
            try fm.moveItem(at: bundle, to: Self.directory)
        }
    }
}
