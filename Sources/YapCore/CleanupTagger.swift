import CoreML
import Foundation

private enum CleanupError: Error { case invalidBundle, invalidPrediction, tooLong }

// Byte-level BPE for the pinned Ettin tokenizer. Words are encoded independently,
// without leading spaces. Only the first subtoken receives an action label.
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
            // Invalid UTF-8 lead bytes have no vocabulary entry.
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

    func encode(_ word: Substring) throws -> [Int] {
        let text = String(word).precomposedStringWithCanonicalMapping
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
    private let decoder: CleanupDecoder
    private let model: MLModel

    public init(directory: URL) throws {
        tokenizer = try CleanupTokenizer(Data(contentsOf: directory.appendingPathComponent("tokenizer.json")))
        decoder = try JSONDecoder().decode(CleanupDecoder.self, from: Data(contentsOf: directory.appendingPathComponent("runtime.json")))
        let weights = decoder.action_crf
        guard weights.start.count == 15, weights.end.count == 15, weights.trans.count == 15,
              weights.trans.allSatisfy({ $0.count == 15 }) else { throw CleanupError.invalidBundle }
        let configuration = MLModelConfiguration()
        configuration.computeUnits = .cpuOnly
        model = try MLModel(contentsOf: directory.appendingPathComponent("tagger.mlmodelc"), configuration: configuration)
    }

    public func clean(_ text: String, source: TranscriptionModelID) throws -> String {
        let family = switch source {
        case .parakeetUltra: "parakeet"
        case .appleSpeech: "apple"
        case .cloud: "qwen3"
        }
        guard let policy = decoder.decode_by_asr[family] else { throw CleanupError.invalidBundle }
        guard text.utf8.count <= 16000 else { return text }
        let deadline = ContinuousClock.now + .seconds(1)
        return try text.components(separatedBy: "\n").map { line in
            try Task.checkCancellation()
            guard ContinuousClock.now < deadline else { throw CleanupError.tooLong }
            let words = CleanupText.modelWords(line)
            guard words.count > 1 else { return line }
            let prefix = try ["[CLS]", "<asr:\(family)>", "<style:prose>"].map(tokenizer.special)
            // Restore sentence case when a skipped hesitation began a sentence.
            let encoded = try words.enumerated().map { i, word in
                if i > 0, words[i - 1].last == ".",
                   line[words[i - 1].endIndex..<word.startIndex].contains(where: { !$0.isWhitespace }),
                   let initial = word.first, initial.isLowercase {
                    return try tokenizer.encode((initial.uppercased() + word.dropFirst())[...])
                }
                return try tokenizer.encode(word)
            }
            // Overlap by 16 words. Use the prediction with the most context on
            // both sides and decode the entire line once, including window seams.
            var emissions = Array(repeating: [Double](), count: words.count)
            var margin = Array(repeating: -1, count: words.count)
            var start = 0
            while start < words.count {
                try Task.checkCancellation()
                guard ContinuousClock.now < deadline else { throw CleanupError.tooLong }
                var ids = prefix
                var positions: [Int] = []
                var end = start
                while end < words.count && ids.count + encoded[end].count < 512 {
                    positions.append(ids.count)
                    ids += encoded[end]
                    end += 1
                }
                guard end > start else { throw CleanupError.tooLong }
                ids.append(try tokenizer.special("[SEP]"))
                let window = try predict(ids, positions: positions)
                for i in start..<end {
                    let distance = min(i - start, end - 1 - i)
                    if distance > margin[i] {
                        margin[i] = distance
                        emissions[i] = window[i - start]
                    }
                }
                if end == words.count { break }
                start = max(start + 1, end - 16)
            }
            let actions = decoder.actions(emissions, policy: policy)
            return CleanupText.render(line, words: words, actions: CleanupText.schedulingActions(words, actions))
        }.joined(separator: "\n")
    }

    private func predict(_ ids: [Int], positions: [Int]) throws -> [[Double]] {
        let shape: [NSNumber] = [1, NSNumber(value: ids.count)]
        let tokens = try MLMultiArray(shape: shape, dataType: .int32)
        let mask = try MLMultiArray(shape: shape, dataType: .int32)
        for (i, id) in ids.enumerated() {
            tokens[i] = NSNumber(value: id)
            mask[i] = 1
        }
        let input = try MLDictionaryFeatureProvider(dictionary: ["input_ids": tokens, "attention_mask": mask])
        let output = try model.prediction(from: input)
        guard let logits = output.featureValue(for: "action_logits")?.multiArrayValue,
              logits.shape == shape + [15] else { throw CleanupError.invalidPrediction }
        let emissions = positions.map { pos in
            (0..<15).map { logits[[0, NSNumber(value: pos), NSNumber(value: $0)]].doubleValue }
        }
        guard emissions.joined().allSatisfy(\.isFinite) else { throw CleanupError.invalidPrediction }
        return emissions
    }
}
