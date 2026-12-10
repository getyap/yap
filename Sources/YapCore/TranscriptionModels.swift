import Foundation

/// A speech-to-text model Yap can transcribe with. Raw values are persisted in `config.json`.
public enum TranscriptionModelID: String, Codable, CaseIterable, Sendable, Identifiable {
    /// The free hosted service (Google's multilingual WebChannel endpoint).
    case cloud = "cloud"
    /// Apple's built-in on-device Speech recognizer.
    case appleSpeech = "apple-speech"
    /// Parakeet Ultra (post-trained Parakeet TDT 0.6B v3), Core ML on the Neural Engine.
    case parakeetUltra = "parakeet-ultra"

    public var id: String { rawValue }

    /// Transcribes on this Mac; audio never leaves the device.
    public var isOnDevice: Bool { self != .cloud }

    /// Needs a one-time download before it can be used.
    public var needsDownload: Bool { self == .parakeetUltra }
}

public struct TranscriptionModelInfo: Sendable, Equatable, Identifiable {
    public let id: TranscriptionModelID
    public let name: String
    /// Plain-language traits shown under the name, e.g. "Fastest · 25 languages".
    public let summary: String
    /// Approximate download size in bytes, for models that need a download.
    public let downloadBytes: Int64?
    public let isRecommended: Bool
    /// License credit shown for downloaded third-party weights.
    public let credit: String?
    public let creditURL: URL?
}

public enum ModelCatalog {
    public static let cloud = TranscriptionModelInfo(
        id: .cloud,
        name: "Yap Cloud",
        summary: "Free · Needs internet · Nothing to download",
        downloadBytes: nil,
        isRecommended: false,
        credit: nil,
        creditURL: nil
    )

    public static let parakeetUltra = TranscriptionModelInfo(
        id: .parakeetUltra,
        name: "Parakeet Ultra",
        summary: "Fast · 25 European languages",
        // Sum of the Core ML bundles and vocabulary in FluidInference/parakeet-ultra-coreml.
        downloadBytes: 632_000_000,
        isRecommended: true,
        credit: "Parakeet Ultra by Moondream, post-trained from NVIDIA Parakeet TDT 0.6B v3 · CC BY 4.0",
        creditURL: URL(string: "https://huggingface.co/moondream/parakeet-ultra")
    )

    public static let appleSpeech = TranscriptionModelInfo(
        id: .appleSpeech,
        name: "Apple Speech",
        summary: "Built in · Lower accuracy",
        downloadBytes: nil,
        isRecommended: false,
        credit: nil,
        creditURL: nil
    )

    /// On-device models in display order.
    public static let onDevice: [TranscriptionModelInfo] = [parakeetUltra, appleSpeech]

    public static let all: [TranscriptionModelInfo] = [cloud] + onDevice

    public static func info(for id: TranscriptionModelID) -> TranscriptionModelInfo {
        all.first { $0.id == id } ?? cloud
    }

    /// "632 MB" style size label.
    public static func sizeLabel(bytes: Int64) -> String {
        let mb = Double(bytes) / 1_000_000
        if mb >= 1000 {
            return String(format: "%.1f GB", mb / 1000)
        }
        return "\(Int(mb.rounded())) MB"
    }
}

/// Which model transcribes a dictation, and what to try if it fails.
public struct TranscriptionPlan: Equatable, Sendable {
    public let primary: TranscriptionModelID
    public let fallback: TranscriptionModelID?

    public init(primary: TranscriptionModelID, fallback: TranscriptionModelID?) {
        self.primary = primary
        self.fallback = fallback
    }

    /// - Parameter downloaded: models whose files are on disk and ready to load.
    public static func make(config: AppConfig, downloaded: Set<TranscriptionModelID>) -> TranscriptionPlan {
        func isReady(_ id: TranscriptionModelID) -> Bool {
            !id.needsDownload || downloaded.contains(id)
        }

        switch config.transcriptionModel {
        case .cloud:
            guard config.offlineFallbackEnabled else {
                return TranscriptionPlan(primary: .cloud, fallback: nil)
            }
            let preferred = config.fallbackModel
            let fallback = (preferred != .cloud && isReady(preferred)) ? preferred : .appleSpeech
            return TranscriptionPlan(primary: .cloud, fallback: fallback)

        case .appleSpeech:
            return TranscriptionPlan(primary: .appleSpeech, fallback: nil)

        case let local:
            // A chosen on-device model never falls back to the cloud: the user picked it so
            // audio stays on this Mac. If its files went missing, use Apple Speech instead.
            guard isReady(local) else {
                return TranscriptionPlan(primary: .appleSpeech, fallback: nil)
            }
            return TranscriptionPlan(primary: local, fallback: .appleSpeech)
        }
    }

    /// Opens a hosted streaming session while recording.
    public var usesCloud: Bool { primary == .cloud }
}
