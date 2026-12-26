import Foundation

/// A speech-to-text model Yap can transcribe with. Raw values are persisted in `config.json`.
public enum TranscriptionModelID: String, Codable, CaseIterable, Sendable, Identifiable {
    /// The free hosted service (Google's multilingual WebChannel endpoint).
    case cloud = "cloud"
    /// Apple's built-in on-device Speech recognizer.
    case appleSpeech = "apple-speech"
    /// Cohere Transcribe 2.0 Nano (0.45B, Q8 Core ML on the Neural Engine).
    case cohereTranscribe2Nano = "cohere-transcribe-2-nano"
    /// Underdog Bark 3.0 (post-trained Parakeet TDT 0.6B v3, English, Core ML on ANE).
    case bark3 = "bark-3"
    /// NVIDIA Parakeet Unified 0.6B English (INT8 Core ML).
    case parakeetUnified = "parakeet-unified"
    /// Parakeet Ultra (post-trained Parakeet TDT 0.6B v3), Core ML on the Neural Engine.
    case parakeetUltra = "parakeet-ultra"
    /// Cohere Transcribe 2.0 (2.15B, FP16 Core ML on Apple Silicon).
    case cohereTranscribe2 = "cohere-transcribe-2"

    public var id: String { rawValue }

    /// Transcribes on this Mac; audio never leaves the device.
    public var isOnDevice: Bool { self != .cloud }

    /// Needs a one-time download before it can be used.
    public var needsDownload: Bool { self != .cloud && self != .appleSpeech }
}

public struct TranscriptionModelInfo: Sendable, Equatable, Identifiable {
    public let id: TranscriptionModelID
    public let name: String
    /// Plain-language traits shown under the name, e.g. "Fastest · English".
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

    public static let cohereTranscribe2Nano = TranscriptionModelInfo(
        id: .cohereTranscribe2Nano,
        name: "Cohere Transcribe 2.0 Nano",
        summary: "14 languages · Best for longer clips",
        // Sum of cohere_encoder_v3, cohere_decoder_cache_external_v5_int8, cohere_cross_kv, and vocab.json (q8).
        downloadBytes: 454_000_000,
        isRecommended: false,
        credit: "Cohere Transcribe 2.0 Nano (0.45B) by Cohere Labs · Apache 2.0",
        creditURL: URL(string: "https://huggingface.co/FluidInference/cohere-transcribe-2.0-nano-coreml")
    )

    public static let bark3 = TranscriptionModelInfo(
        id: .bark3,
        name: "Underdog Bark 3.0",
        summary: "Compact · High English accuracy",
        // Sum of Encoder, Decoder, and JointDecisionv3 in FluidInference/bark-3.0-coreml/bark-3.0.
        downloadBytes: 435_000_000,
        isRecommended: true,
        credit: "Underdog Bark 3.0 by Conway Research, post-trained from Parakeet TDT v3 · CC BY 4.0",
        creditURL: URL(string: "https://huggingface.co/FluidInference/bark-3.0-coreml")
    )

    public static let parakeetUnified = TranscriptionModelInfo(
        id: .parakeetUnified,
        name: "Parakeet Unified",
        summary: "Fastest · English",
        // Sum of parakeet_unified_encoder_int8, decoder, joint, and vocab.
        downloadBytes: 610_000_000,
        isRecommended: false,
        credit: "NVIDIA Parakeet Unified 0.6B English (INT8 Core ML) · CC BY 4.0",
        creditURL: URL(string: "https://huggingface.co/FluidInference/parakeet-unified-en-0.6b-coreml")
    )

    public static let parakeetUltra = TranscriptionModelInfo(
        id: .parakeetUltra,
        name: "Parakeet Ultra",
        summary: "Fast · 25 European languages",
        // Sum of the Core ML bundles and vocabulary in FluidInference/parakeet-ultra-coreml.
        downloadBytes: 632_000_000,
        isRecommended: false,
        credit: "Parakeet Ultra by Moondream, post-trained from NVIDIA Parakeet TDT 0.6B v3 · CC BY 4.0",
        creditURL: URL(string: "https://huggingface.co/moondream/parakeet-ultra")
    )

    public static let cohereTranscribe2 = TranscriptionModelInfo(
        id: .cohereTranscribe2,
        name: "Cohere Transcribe 2.0",
        summary: "Highest accuracy · 14 languages · 16 GB+ RAM",
        // Sum of cohere_encoder_v3, cohere_decoder_cache_external_v5, cohere_cross_kv, and vocab.json (f16).
        downloadBytes: 4_255_000_000,
        isRecommended: false,
        credit: "Cohere Transcribe 2.0 (2.15B) by Cohere Labs · Apache 2.0",
        creditURL: URL(string: "https://huggingface.co/FluidInference/cohere-transcribe-2.0-coreml")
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
    public static let onDevice: [TranscriptionModelInfo] = [
        bark3,
        parakeetUnified,
        parakeetUltra,
        cohereTranscribe2Nano,
        cohereTranscribe2,
        appleSpeech,
    ]

    public static let all: [TranscriptionModelInfo] = [cloud] + onDevice

    public static func info(for id: TranscriptionModelID) -> TranscriptionModelInfo {
        all.first { $0.id == id } ?? cloud
    }

    /// "632 MB" / "4.3 GB" style size label.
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
