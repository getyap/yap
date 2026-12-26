// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
// Core ML runner for Hex CleanupTagger v3 (5 output heads: action_logits,
// left_punct_proj, right_punct_proj, case_logits, span_logits).
import CoreML
import Foundation

private enum CleanupError: Error { case invalidBundle, invalidPrediction, tooLong }

// Byte-level BPE for the pinned Ettin tokenizer. Words are encoded independently,
// without leading spaces. Only the first subtoken receives head scores.
private struct CleanupTokenizer {
    private struct File: Decodable {
        struct Model: Decodable { let vocab: [String: Int]; let merges: [[String]] }
        struct Token: Decodable { let id: Int; let content: String }
        let model: Model
        let added_tokens: [Token]
    }
    private struct Pair: Hashable { let left, right: Int }
    private let ids: [String: Int]
    private var ranks: [Pair: (rank: Int, id: Int)] = [:]
    private let bytes: [Int]
    private let pieces = try! NSRegularExpression(pattern: #"'s|'t|'re|'ve|'m|'ll|'d|\p{L}+|\p{N}+|[^\s\p{L}\p{N}]+"#)

    init(_ data: Data) throws {
        let file = try JSONDecoder().decode(File.self, from: data)
        var lookup = file.model.vocab
        for token in file.added_tokens { lookup[token.content] = token.id }
        ids = lookup
        var extra = 256
        bytes = (0...255).map { byte in
            let visible = (33...126).contains(byte) || (161...172).contains(byte) || byte >= 174
            let scalar = visible ? byte : extra
            if !visible { extra += 1 }
            guard let id = lookup[String(UnicodeScalar(scalar)!)] else { return -1 }
            return id
        }
        for (rank, pair) in file.model.merges.enumerated() {
            guard pair.count == 2, let l = lookup[pair[0]], let r = lookup[pair[1]],
                  let id = lookup[pair[0] + pair[1]] else { throw CleanupError.invalidBundle }
            ranks[Pair(left: l, right: r)] = (rank, id)
        }
    }

    func special(_ key: String) throws -> Int {
        guard let id = ids[key] else { throw CleanupError.invalidBundle }
        return id
    }

    func encode(_ word: String) throws -> [Int] {
        let text = word.precomposedStringWithCanonicalMapping
        guard text.utf8.count <= 256 else { throw CleanupError.tooLong }
        var result: [Int] = []
        for match in pieces.matches(in: text, range: NSRange(text.startIndex..., in: text)) {
            guard let range = Range(match.range, in: text) else { throw CleanupError.invalidPrediction }
            var tokens = text[range].utf8.map { bytes[Int($0)] }
            guard !tokens.contains(-1) else { throw CleanupError.invalidBundle }
            while tokens.count > 1 {
                var winner: (index: Int, rank: Int, id: Int)?
                for i in 1..<tokens.count {
                    if let merge = ranks[Pair(left: tokens[i - 1], right: tokens[i])],
                       merge.rank < (winner?.rank ?? Int.max) {
                        winner = (i, merge.rank, merge.id)
                    }
                }
                guard let winner else { break }
                tokens[winner.index - 1] = winner.id
                tokens.remove(at: winner.index)
            }
            result += tokens
        }
        guard !result.isEmpty else { throw CleanupError.invalidPrediction }
        return result
    }
}

public final class CleanupTagger {
    private let tokenizer: CleanupTokenizer
    private let config: CleanupConfig
    private let model: MLModel

    public init(directory: URL) throws {
        tokenizer = try CleanupTokenizer(Data(contentsOf: directory.appendingPathComponent("tokenizer.json")))
        config = try JSONDecoder().decode(CleanupConfig.self, from: Data(contentsOf: directory.appendingPathComponent("runtime.json")))
        guard config.validate() else { throw CleanupError.invalidBundle }
        _ = try tokenizer.special("[CLS]")
        _ = try tokenizer.special("[SEP]")
        if config.prefix_tokens {
            for token in ["<asr:qwen3>", "<asr:parakeet>", "<asr:apple>", "<style:prose>", "<style:casual>"] {
                _ = try tokenizer.special(token)
            }
        }
        let configuration = MLModelConfiguration()
        configuration.computeUnits = .cpuOnly
        model = try MLModel(contentsOf: directory.appendingPathComponent("tagger.mlmodelc"), configuration: configuration)
    }

    public func clean(_ text: String, source: TranscriptionModelID) throws -> String {
        let asr: CleanupAsr = switch source {
        case .parakeetUltra, .bark3, .parakeetUnified: .parakeet
        case .appleSpeech: .apple
        case .cloud, .cohereTranscribe2Nano, .cohereTranscribe2: .qwen3
        }
        guard text.utf8.count <= 16000 else { return text }
        let deadline = ContinuousClock.now + .seconds(1)
        let prefix: [Int]
        if config.prefix_tokens {
            prefix = try ["[CLS]", "<asr:\(asr.rawValue)>", "<style:prose>"].map(tokenizer.special)
        } else {
            prefix = try [tokenizer.special("[CLS]")]
        }
        let sep = try tokenizer.special("[SEP]")
        let maxSeq = min(config.max_seq_len, 512)

        return try text.components(separatedBy: "\n").map { line in
            try Task.checkCancellation()
            guard ContinuousClock.now < deadline else { throw CleanupError.tooLong }
            let atoms = CleanupAtoms(line)
            guard !atoms.items.isEmpty else { return line }
            let words = atoms.modelWords()
            let encoded = try words.map { try tokenizer.encode($0) }

            var logits = Array(repeating: CleanupLogits(), count: words.count)
            var margins = Array(repeating: 0, count: words.count)
            var start = 0
            while start < words.count {
                try Task.checkCancellation()
                guard ContinuousClock.now < deadline else { throw CleanupError.tooLong }
                var ids = prefix
                var positions: [Int] = []
                var end = start
                while end < words.count && ids.count + encoded[end].count + 1 <= maxSeq {
                    positions.append(ids.count)
                    ids += encoded[end]
                    end += 1
                }
                guard end > start else { throw CleanupError.tooLong }
                ids.append(sep)
                let window = try predict(ids, positions: positions)
                let winLen = positions.count
                for local in 0..<winLen {
                    let i = start + local
                    let margin = min(local, winLen - 1 - local) + 1
                    if margin > margins[i] {
                        margins[i] = margin
                        logits[i] = window[local]
                    }
                }
                if end == words.count { break }
                start = max(start + 1, end - 16)
            }
            guard !margins.contains(0) else { throw CleanupError.invalidPrediction }
            return CleanupV3.decode(atoms: atoms, logits: logits, config: config, asr: asr)
        }.joined(separator: "\n")
    }

    /// The model's `width` numbers for each position. Read from memory, because `MLMultiArray` boxes every
    /// number it hands out, and there are 158 for each word: that took as long as running the model.
    private func rows(of name: String, in output: MLFeatureProvider, seqLen: Int, width: Int, at positions: [Int]) throws -> [[Float]] {
        guard let array = output.featureValue(for: name)?.multiArrayValue,
              array.shape == [1, NSNumber(value: seqLen), NSNumber(value: width)] else {
            throw CleanupError.invalidPrediction
        }
        let rowStride = array.strides[1].intValue, step = array.strides[2].intValue
        func read<Number: BinaryFloatingPoint>(_ numbers: UnsafeBufferPointer<Number>) throws -> [[Float]] {
            try positions.map { position in
                let row = (0..<width).map { Float(numbers[position * rowStride + $0 * step]) }
                guard row.allSatisfy(\.isFinite) else { throw CleanupError.invalidPrediction }
                return row
            }
        }
        if array.dataType == .float32 {
            return try array.withUnsafeBufferPointer(ofType: Float.self, read)
        }
        #if arch(arm64)
        if #available(macOS 15, *), array.dataType == .float16 {
            return try array.withUnsafeBufferPointer(ofType: Float16.self, read)
        }
        #endif
        return try positions.map { position in
            try (0..<width).map { index in
                let value = array[[0, NSNumber(value: position), NSNumber(value: index)]].floatValue
                guard value.isFinite else { throw CleanupError.invalidPrediction }
                return value
            }
        }
    }

    private func predict(_ ids: [Int], positions: [Int]) throws -> [CleanupLogits] {
        let seqLen = ids.count
        let shape: [NSNumber] = [1, NSNumber(value: seqLen)]
        let tokens = try MLMultiArray(shape: shape, dataType: .int32)
        let mask = try MLMultiArray(shape: shape, dataType: .int32)
        tokens.withUnsafeMutableBufferPointer(ofType: Int32.self) { numbers, _ in
            for (i, id) in ids.enumerated() { numbers[i] = Int32(id) }
        }
        mask.withUnsafeMutableBufferPointer(ofType: Int32.self) { numbers, _ in
            for i in ids.indices { numbers[i] = 1 }
        }
        let input = try MLDictionaryFeatureProvider(dictionary: ["input_ids": tokens, "attention_mask": mask])
        let output = try model.prediction(from: input)

        func rows(_ name: String, _ width: Int) throws -> [[Float]] {
            try self.rows(of: name, in: output, seqLen: seqLen, width: width, at: positions)
        }
        let action = try rows("action_logits", 15)
        let left = try rows("left_punct_proj", 64), right = try rows("right_punct_proj", 64)
        let caseLogits = try rows("case_logits", 4), span = try rows("span_logits", 11)
        return positions.indices.map {
            CleanupLogits(action: action[$0], left: left[$0], right: right[$0], caseLogits: caseLogits[$0], span: span[$0])
        }
    }
}
