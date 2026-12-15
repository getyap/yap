// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
// Schema-3 config, 15-state action CRF, 11-state BIO span CRF, and permanent
// safety kernel (Pure) shared with Yap's Rust runtime.
import Foundation

public enum CleanupAsr: String, Sendable {
    case qwen3
    case parakeet
    case apple
}

public enum CleanupAction: Equatable, Sendable {
    case keep
    case deleteFiller
    case deleteOpener
    case deleteRestart
    case deleteCorrection

    public var isDelete: Bool { self != .keep }
}

public struct CleanupLogits: Sendable {
    public var action: [Float]
    public var left: [Float]
    public var right: [Float]
    public var caseLogits: [Float]
    public var span: [Float]

    public init(
        action: [Float] = Array(repeating: 0, count: 15),
        left: [Float] = Array(repeating: 0, count: 64),
        right: [Float] = Array(repeating: 0, count: 64),
        caseLogits: [Float] = Array(repeating: 0, count: 4),
        span: [Float] = Array(repeating: 0, count: 11)
    ) {
        self.action = action
        self.left = left
        self.right = right
        self.caseLogits = caseLogits
        self.span = span
    }
}

struct CleanupConfig: Decodable, Sendable {
    struct CrfWeights: Decodable, Sendable {
        let start: [Double]
        let end: [Double]
        let trans: [[Double]]
    }

    struct PairReadout: Decodable, Sendable {
        let weight: [[Float]]
        let bias: [Float]
    }

    struct Decode: Decodable, Sendable {
        let keep_bias: Double
        let min_span_prob: Double
        let min_punct_edit_prob: Double
        let min_nonseam_punct_edit_prob: Double
        let min_case_edit_prob: Double
        let delete_openers: Bool
        let use_itn: Bool

        static let defaults = Decode(
            keep_bias: 0.2,
            min_span_prob: 0.5,
            min_punct_edit_prob: 0.95,
            min_nonseam_punct_edit_prob: 0.85,
            min_case_edit_prob: 0.95,
            delete_openers: false,
            use_itn: true
        )

        enum CodingKeys: String, CodingKey {
            case keep_bias, min_span_prob, min_punct_edit_prob
            case min_nonseam_punct_edit_prob, min_case_edit_prob
            case delete_openers, use_itn
        }

        init(
            keep_bias: Double, min_span_prob: Double, min_punct_edit_prob: Double,
            min_nonseam_punct_edit_prob: Double, min_case_edit_prob: Double,
            delete_openers: Bool, use_itn: Bool
        ) {
            self.keep_bias = keep_bias
            self.min_span_prob = min_span_prob
            self.min_punct_edit_prob = min_punct_edit_prob
            self.min_nonseam_punct_edit_prob = min_nonseam_punct_edit_prob
            self.min_case_edit_prob = min_case_edit_prob
            self.delete_openers = delete_openers
            self.use_itn = use_itn
        }

        init(from decoder: Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            keep_bias = try c.decodeIfPresent(Double.self, forKey: .keep_bias) ?? 0.2
            min_span_prob = try c.decodeIfPresent(Double.self, forKey: .min_span_prob) ?? 0.5
            min_punct_edit_prob = try c.decodeIfPresent(Double.self, forKey: .min_punct_edit_prob) ?? 0.95
            min_nonseam_punct_edit_prob = try c.decodeIfPresent(Double.self, forKey: .min_nonseam_punct_edit_prob) ?? 0.85
            min_case_edit_prob = try c.decodeIfPresent(Double.self, forKey: .min_case_edit_prob) ?? 0.95
            delete_openers = try c.decodeIfPresent(Bool.self, forKey: .delete_openers) ?? false
            use_itn = try c.decodeIfPresent(Bool.self, forKey: .use_itn) ?? true
        }
    }

    struct Schema: Decodable, Sendable {
        let heads: [String: [String]]
    }

    let schema_version: Int
    let max_seq_len: Int
    let action_crf: CrfWeights
    let punct_pair: PairReadout
    let prefix_tokens: Bool
    let decode: Decode
    let decode_by_asr: [String: Decode]
    let schema: Schema

    enum CodingKeys: String, CodingKey {
        case schema_version, max_seq_len, action_crf, punct_pair
        case prefix_tokens, decode, decode_by_asr, schema
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        schema_version = try c.decode(Int.self, forKey: .schema_version)
        max_seq_len = try c.decode(Int.self, forKey: .max_seq_len)
        action_crf = try c.decode(CrfWeights.self, forKey: .action_crf)
        punct_pair = try c.decode(PairReadout.self, forKey: .punct_pair)
        prefix_tokens = try c.decodeIfPresent(Bool.self, forKey: .prefix_tokens) ?? false
        decode = try c.decodeIfPresent(Decode.self, forKey: .decode) ?? .defaults
        decode_by_asr = try c.decodeIfPresent([String: Decode].self, forKey: .decode_by_asr) ?? [:]
        schema = try c.decode(Schema.self, forKey: .schema)
    }

    static let actionNames = [
        "KEEP", "B_OPENER", "I_OPENER", "S_FILLER",
        "B_FILLER", "I_FILLER", "E_FILLER",
        "S_RESTART", "B_RESTART", "I_RESTART", "E_RESTART",
        "B_REPARANDUM", "I_REPARANDUM", "B_CUE", "I_CUE",
    ]
    static let punctNames = [
        "KEEP_RAW", "STRIP_PUNCT", "SET_COMMA", "SET_PERIOD",
        "SET_QUESTION", "SET_EXCLAMATION", "SET_COLON",
        "SET_NEWLINE", "SET_BULLET",
    ]
    static let caseNames = ["KEEP_RAW", "CAP_FIRST", "LOWER_FIRST", "ALL_CAPS"]
    static let spanNames = [
        "O", "B_NUMBER", "I_NUMBER", "B_EMAIL", "I_EMAIL",
        "B_URL", "I_URL", "B_CODE", "I_CODE", "B_UNIT", "I_UNIT",
    ]

    func validate() -> Bool {
        guard schema_version == 3, (5...512).contains(max_seq_len) else { return false }
        guard action_crf.start.count == 15,
              action_crf.end.count == 15,
              action_crf.trans.count == 15,
              action_crf.trans.allSatisfy({ $0.count == 15 }),
              action_crf.start.allSatisfy(\.isFinite),
              action_crf.end.allSatisfy(\.isFinite),
              action_crf.trans.allSatisfy({ $0.allSatisfy(\.isFinite) }) else { return false }
        guard punct_pair.weight.count == 9,
              punct_pair.bias.count == 9,
              punct_pair.weight.allSatisfy({ $0.count == 131 && $0.allSatisfy(\.isFinite) }),
              punct_pair.bias.allSatisfy(\.isFinite) else { return false }
        for d in [decode] + Array(decode_by_asr.values) {
            guard d.keep_bias.isFinite,
                  [d.min_span_prob, d.min_punct_edit_prob, d.min_case_edit_prob, d.min_nonseam_punct_edit_prob]
                    .allSatisfy({ $0.isFinite && (0.0...1.0).contains($0) }) else { return false }
        }
        guard schema.heads["action"] == Self.actionNames,
              schema.heads["punct_edit"] == Self.punctNames,
              schema.heads["case_edit"] == Self.caseNames,
              schema.heads["span"] == Self.spanNames else { return false }
        return true
    }

    func policy(for asr: CleanupAsr) -> Decode {
        decode_by_asr[asr.rawValue] ?? decode
    }
}

struct CleanupCrf {
    let nStates: Int
    let start: [Double]
    let end: [Double]
    let trans: [[Double]]

    private static let neg = -Double.infinity

    private static func lse(_ values: [Double]) -> Double {
        var peak = neg
        for v in values where v > peak { peak = v }
        if !peak.isFinite { return neg }
        var sum = 0.0
        for v in values where v.isFinite { sum += exp(v - peak) }
        return peak + log(sum)
    }

    private static func argmax(_ values: [Double]) -> Int {
        var bestIdx = 0
        var bestVal = neg
        for (i, v) in values.enumerated() where v > bestVal {
            bestVal = v
            bestIdx = i
        }
        return bestIdx
    }

    private static func begins(_ state: Int) -> Bool {
        switch state {
        case 0, 1, 3, 4, 7, 8, 11: return true
        default: return false
        }
    }

    private static func actionAllowed(_ i: Int, _ j: Int) -> Bool {
        switch i {
        case 4, 5: return j == 5 || j == 6
        case 8, 9: return j == 9 || j == 10
        case 11, 12: return j == 12 || j == 13
        case 1, 2: return j == 2 || begins(j)
        case 13, 14: return j == 14 || begins(j)
        default: return begins(j)
        }
    }

    static func actionCrf(weights: CleanupConfig.CrfWeights, keepBias: Double) -> CleanupCrf {
        var s = weights.start
        var e = weights.end
        var t = weights.trans
        for j in 0..<15 {
            s[j] = begins(j) ? s[j] - (j != 0 ? keepBias : 0.0) : neg
            if [4, 5, 8, 9, 11, 12].contains(j) { e[j] = neg }
            for i in 0..<15 {
                t[i][j] = actionAllowed(i, j) ? t[i][j] - (i == 0 && j != 0 ? keepBias : 0.0) : neg
            }
        }
        return CleanupCrf(nStates: 15, start: s, end: e, trans: t)
    }

    static func spanCrf() -> CleanupCrf {
        var s = Array(repeating: 0.0, count: 11)
        let e = Array(repeating: 0.0, count: 11)
        var t = Array(repeating: Array(repeating: 0.0, count: 11), count: 11)
        for j in stride(from: 2, to: 11, by: 2) {
            s[j] = neg
            for i in 0..<11 where i != j && i != j - 1 {
                t[i][j] = neg
            }
        }
        return CleanupCrf(nStates: 11, start: s, end: e, trans: t)
    }

    func viterbi(_ emissions: [[Float]]) -> [Int] {
        let len = emissions.count
        guard len > 0 else { return [] }
        var prev = (0..<nStates).map { start[$0] + Double(emissions[0][$0]) }
        var back = Array(repeating: Array(repeating: 0, count: nStates), count: len)
        for tIdx in 1..<len {
            let row = emissions[tIdx]
            var next = Array(repeating: Self.neg, count: nStates)
            for j in 0..<nStates {
                var bestFrom = 0
                var bestScore = Self.neg
                for i in 0..<nStates {
                    let cand = prev[i] + trans[i][j]
                    if cand > bestScore {
                        bestScore = cand
                        bestFrom = i
                    }
                }
                back[tIdx][j] = bestFrom
                next[j] = bestScore + Double(row[j])
            }
            prev = next
        }
        var path = Array(repeating: 0, count: len)
        path[len - 1] = Self.argmax((0..<nStates).map { prev[$0] + end[$0] })
        for tIdx in stride(from: len - 1, through: 1, by: -1) {
            path[tIdx - 1] = back[tIdx][path[tIdx]]
        }
        return path
    }

    private func forward(_ row: [Float], prev: [Double], deleted: Bool) -> [Double] {
        (0..<nStates).map { j in
            if deleted && j == 0 { return Self.neg }
            let incoming = (0..<nStates).map { i in prev[i] + trans[i][j] }
            return Double(row[j]) + Self.lse(incoming)
        }
    }

    private func posteriors(_ emissions: [[Float]]) -> (alpha: [[Double]], beta: [[Double]], z: Double)? {
        let len = emissions.count
        guard len > 0 else { return nil }
        var alpha = Array(repeating: Array(repeating: Self.neg, count: nStates), count: len)
        alpha[0] = (0..<nStates).map { start[$0] + Double(emissions[0][$0]) }
        for tIdx in 1..<len {
            alpha[tIdx] = forward(emissions[tIdx], prev: alpha[tIdx - 1], deleted: false)
        }
        var beta = Array(repeating: Array(repeating: Self.neg, count: nStates), count: len)
        beta[len - 1] = end
        if len > 1 {
            for tIdx in stride(from: len - 2, through: 0, by: -1) {
                let nextRow = emissions[tIdx + 1]
                let nextBeta = beta[tIdx + 1]
                beta[tIdx] = (0..<nStates).map { i in
                    Self.lse((0..<nStates).map { j in trans[i][j] + Double(nextRow[j]) + nextBeta[j] })
                }
            }
        }
        let z = Self.lse((0..<nStates).map { alpha[len - 1][$0] + end[$0] })
        return z.isFinite ? (alpha, beta, z) : nil
    }

    func gated(_ emissions: [[Float]], floor: Double) -> [Int] {
        var path = viterbi(emissions)
        guard !path.isEmpty else { return path }
        guard let post = posteriors(emissions) else { return Array(repeating: 0, count: path.count) }
        let len = path.count
        var a = 0
        while a < len {
            if path[a] == 0 { a += 1; continue }
            var b = a
            while b < len && path[b] != 0 { b += 1 }
            var restricted = post.alpha[a]
            restricted[0] = Self.neg
            if a + 1 < b {
                for tIdx in (a + 1)..<b {
                    restricted = forward(emissions[tIdx], prev: restricted, deleted: true)
                }
            }
            let mass = Self.lse((1..<nStates).map { restricted[$0] + post.beta[b - 1][$0] })
            if exp(mass - post.z) < floor {
                for tIdx in a..<b { path[tIdx] = 0 }
            }
            a = b
        }
        return path
    }

    func gatedBio(_ emissions: [[Float]], floor: Double) -> [Int] {
        var path = viterbi(emissions)
        guard !path.isEmpty else { return path }
        guard let post = posteriors(emissions) else { return Array(repeating: 0, count: path.count) }
        let len = path.count
        var a = 0
        while a < len {
            let begin = path[a]
            if begin == 0 || begin % 2 == 0 {
                path[a] = 0
                a += 1
                continue
            }
            let inside = begin + 1
            var b = a + 1
            while b < len && path[b] == inside { b += 1 }
            var mass = post.alpha[a][begin]
            for tIdx in (a + 1)..<b {
                let prevState = tIdx == a + 1 ? begin : inside
                mass += trans[prevState][inside] + Double(emissions[tIdx][inside])
            }
            let endState = b == a + 1 ? begin : inside
            let after: Double
            if b == len {
                after = end[endState]
            } else {
                after = Self.lse((0..<nStates).compactMap { j in
                    j == inside ? nil : trans[endState][j] + Double(emissions[b][j]) + post.beta[b][j]
                })
            }
            if exp(mass + after - post.z) < floor {
                for tIdx in a..<b { path[tIdx] = 0 }
            }
            a = b
        }
        return path
    }
}

public enum CleanupSafety {
    public static func norm(_ token: String) -> String {
        let trimmed = token.unicodeScalars.drop(while: { !CharacterSet.alphanumerics.contains($0) })
        let core = trimmed.reversed().drop(while: { !CharacterSet.alphanumerics.contains($0) }).reversed()
        return String(String.UnicodeScalarView(core)).lowercased()
    }

    public static func surfaceLocked(_ word: String) -> Bool {
        if word.unicodeScalars.contains(where: CleanupAtoms.isCJK) { return true }
        let lockedPunct: Set<Character> = ["。", "、", "，", "！", "？", "：", "；", "@", "/", "\\", "_", "`", "-"]
        if word.contains(where: { lockedPunct.contains($0) }) { return true }
        if word.hasPrefix("--") { return true }
        let hasDigit = word.unicodeScalars.contains(where: { CharacterSet.decimalDigits.contains($0) })
        if hasDigit {
            let n = norm(word)
            if !n.allSatisfy({ $0.isASCII && $0.isNumber }) { return true }
        }
        let chars = Array(word)
        for i in 0..<(max(0, chars.count - 1)) {
            if chars[i].isLowercase && chars[i + 1].isUppercase { return true }
        }
        if word.contains(".") {
            let alnumParts = word.split(separator: ".").filter { part in
                part.unicodeScalars.contains(where: { CharacterSet.alphanumerics.contains($0) })
            }
            if alnumParts.count > 1 { return true }
        }
        return false
    }

    public static func caseLocked(_ word: String) -> Bool {
        surfaceLocked(word) || word.unicodeScalars.contains(where: { CharacterSet.decimalDigits.contains($0) })
    }

    private static let vocalBackchannels: Set<String> = ["uh-huh", "mm-hmm", "mm-hm", "uh-uh"]
    private static let negations: Set<String> = [
        "no", "not", "never", "none", "nothing", "nobody", "cannot", "neither", "nor", "without",
    ]
    private static let closers: Set<Character> = ["\"", "'", "”", "’", ")", "]", "}", "\u{00BB}"]
    private static let openers: Set<Character> = ["\"", "'", "(", "[", "{", "\u{201C}", "\u{2018}", "\u{00AB}"]
    private static let terminals: Set<Character> = [".", "?", "!", "。", "？", "！"]

    private static func isNegation(_ bare: String) -> Bool {
        negations.contains(bare) || bare.hasSuffix("n't")
    }

    private static func isProtected(_ word: String) -> Bool {
        let bare = norm(word).replacingOccurrences(of: "’", with: "'")
        if vocalBackchannels.contains(bare) { return false }
        return caseLocked(word)
            || word.unicodeScalars.contains(where: CleanupAtoms.isCJK)
            || word.contains("-")
            || isNegation(bare)
    }

    static func endsTerminal(_ word: String) -> Bool {
        var s = word
        while let last = s.last, closers.contains(last) { s.removeLast() }
        return s.last.map { terminals.contains($0) } ?? false
    }

    static func startsUppercaseLetter(_ word: String) -> Bool {
        var s = word
        while let first = s.first, openers.contains(first) { s.removeFirst() }
        return s.first?.isUppercase == true
    }

    private static func endsAlnumOrApostrophe(_ word: String) -> Bool {
        guard let last = word.unicodeScalars.last else { return false }
        return CharacterSet.alphanumerics.contains(last) || last == "'" || last == "’"
    }

    private static func quotative(_ words: [String], _ i: Int) -> Bool {
        guard i > 0, i + 1 < words.count, norm(words[i]) == "like" else { return false }
        let left = norm(words[i - 1]).replacingOccurrences(of: "’", with: "'")
        let right = norm(words[i + 1]).replacingOccurrences(of: "’", with: "'")
        let leftSet: Set<String> = [
            "am", "is", "are", "was", "were", "be", "been",
            "i'm", "he's", "she's", "it's", "we're", "they're", "you're",
            "say", "says", "said", "go", "goes", "went",
        ]
        guard leftSet.contains(left) else { return false }
        if let first = words[i + 1].first, ["\"", "“", "‘"].contains(first) { return true }
        let rightSet: Set<String> = [
            "i", "we", "you", "he", "she", "they", "it",
            "let's", "wait", "stop", "hey", "wow", "oh", "what", "why", "how",
        ]
        return rightSet.contains(right)
    }

    private static func subordinateIMean(_ words: [String], _ actions: [CleanupAction], _ i: Int) -> Bool {
        guard i > 0, i + 1 < words.count,
              actions[i] == .deleteFiller, actions[i + 1] == .deleteFiller,
              norm(words[i]) == "i", norm(words[i + 1]) == "mean",
              let prevLast = words[i - 1].unicodeScalars.last,
              CharacterSet.alphanumerics.contains(prevLast) else { return false }
        return ["when", "whenever", "what", "whatever", "if"].contains(norm(words[i - 1]))
    }

    private static func grammaticalVerbLike(_ words: [String], _ i: Int) -> Bool {
        guard i > 0, i + 1 < words.count, norm(words[i]) == "like" else { return false }
        let prevRaw = words[i - 1]
        guard endsAlnumOrApostrophe(prevRaw) else { return false }
        let left = norm(prevRaw).replacingOccurrences(of: "’", with: "'")
        let right = norm(words[i + 1]).replacingOccurrences(of: "’", with: "'")
        let isGerund = right.count >= 5 && right.hasSuffix("ing")
            && !["anything", "everything", "nothing", "something"].contains(right)
        let defObjs: Set<String> = [
            "the", "this", "that", "these", "those", "it", "them", "him", "her",
            "us", "me", "you", "my", "our", "your", "his", "its", "their",
        ]
        let isDefinite = isGerund || defObjs.contains(right)
        let isAnyNP = isDefinite || right == "a" || right == "an"
        let prev2: String? = (i >= 2 && endsAlnumOrApostrophe(words[i - 2]))
            ? norm(words[i - 2]).replacingOccurrences(of: "’", with: "'")
            : nil
        switch left {
        case "don't", "doesn't", "didn't":
            return isAnyNP
        case "do", "does", "did":
            let modals: Set<String> = [
                "to", "let's", "lets", "can", "could", "will", "would",
                "shall", "should", "may", "might", "must",
            ]
            return isDefinite && prev2.map { !modals.contains($0) } == true
        case "actually", "really":
            return isAnyNP && prev2.map { ["i", "you", "we", "they", "who"].contains($0) } == true
        default:
            return false
        }
    }

    private static func idiomaticLaLa(_ words: [String], _ i: Int) -> Bool {
        norm(words[i]) == "la"
            && ((i + 1 < words.count && norm(words[i + 1]) == "la")
                || (i > 0 && norm(words[i - 1]) == "la"))
    }

    private static func clauseBoundaryRepeat(_ words: [String], _ start: Int, _ end: Int) -> Bool {
        guard end - start == 1, start > 0, end + 1 < words.count else { return false }
        let word = words[start]
        guard word.hasSuffix(",") else { return false }
        let bare = norm(word)
        guard ["it", "that", "this"].contains(bare), norm(words[end]) == bare else { return false }
        let prevRaw = words[start - 1]
        guard let prevLast = prevRaw.unicodeScalars.last, CharacterSet.alphanumerics.contains(prevLast) else { return false }
        let prev = norm(prevRaw)
        let blockedPrev: Set<String> = [
            "and", "but", "or", "nor", "so", "yet", "if", "when", "whenever", "while",
            "because", "since", "although", "though", "unless", "until", "whereas", "whether",
            "where", "i", "you", "he", "she", "we", "they", "who", "the", "a", "an",
            "am", "is", "are", "was", "were",
        ]
        if blockedPrev.contains(prev) { return false }
        if start == 1 && ["at", "by", "for", "from", "in", "of", "on", "to", "with"].contains(prev) {
            return false
        }
        let next2 = norm(words[end + 1]).replacingOccurrences(of: "’", with: "'")
        let blockedNext2: Set<String> = [
            "i", "you", "he", "she", "we", "they", "the", "a", "an",
            "my", "our", "your", "his", "her", "their",
        ]
        return !blockedNext2.contains(next2)
    }

    private static func clauseFinalActually(_ words: [String], _ actions: [CleanupAction], _ start: Int, _ end: Int) -> Bool {
        guard end - start >= 2,
              actions[start..<end].contains(.deleteCorrection),
              norm(words[end - 1]) == "actually" else { return false }
        if end == words.count || endsTerminal(words[end - 1]) { return true }
        var s = words[end - 1]
        while let last = s.last, closers.contains(last) { s.removeLast() }
        return s.last == ";" || s.last == ":"
    }

    private static func isMeridiem(_ word: String) -> Bool {
        let bare = norm(word)
        return ["am", "pm", "a.m", "p.m"].contains(bare)
    }

    private static func isDayWord(_ word: String) -> Bool {
        [
            "today", "tomorrow", "tonight",
            "monday", "tuesday", "wednesday", "thursday", "friday", "saturday", "sunday",
        ].contains(norm(word))
    }

    private static func isNumberWord(_ word: String) -> Bool {
        word.unicodeScalars.contains(where: { CharacterSet.decimalDigits.contains($0) })
            || CleanupITN.number([word]) != nil
    }

    private static func isClockAt(_ words: [String], _ idx: Int) -> Bool {
        guard idx < words.count else { return false }
        let w = words[idx]
        let bare = norm(w)
        if bare.contains(":") && bare.contains(where: { $0.isASCII && $0.isNumber }) { return true }
        if bare.first.map({ $0.isASCII && $0.isNumber }) == true && (bare.hasSuffix("am") || bare.hasSuffix("pm")) {
            return true
        }
        return isNumberWord(w) && idx + 1 < words.count && isMeridiem(words[idx + 1])
    }

    private static func spanHasClock(_ words: [String], _ start: Int, _ end: Int) -> Bool {
        (start..<end).contains { isClockAt(words, $0) }
    }

    private static func spanHasDay(_ words: [String], _ start: Int, _ end: Int) -> Bool {
        (start..<end).contains { isDayWord(words[$0]) }
    }

    private static func replacementHasDay(_ words: [String], _ end: Int) -> Bool {
        let limit = min(end + 3, words.count)
        return end < limit && (end..<limit).contains { isDayWord(words[$0]) }
    }

    private static func isExplicitCueTail(_ words: [String], _ from: Int, _ to: Int) -> Bool {
        guard from < to else { return false }
        let cueWords: Set<String> = ["sorry", "actually", "mean", "meant", "wait", "instead", "rather"]
        return (from..<to).contains { cueWords.contains(norm(words[$0])) }
    }

    private static func compatibleCrossTerminalRepair(
        _ words: [String], _ start: Int, _ termIdx: Int, _ end: Int, _ cues: [Bool]
    ) -> Bool {
        guard end < words.count, termIdx + 1 < end else { return false }
        let hasCue = (termIdx + 1..<end).contains { cues[$0] }
            || isExplicitCueTail(words, termIdx + 1, end)
        guard hasCue else { return false }
        if spanHasClock(words, start, termIdx + 1) {
            if spanHasDay(words, start, termIdx + 1) && !replacementHasDay(words, end) {
                return false
            }
            return isClockAt(words, end)
        }
        if isDayWord(words[start]) && termIdx == start {
            return isDayWord(words[end])
        }
        if isNumberWord(words[start]) && !isClockAt(words, end) {
            return isNumberWord(words[end])
        }
        return false
    }

    private static func pairedReplacementAllows(
        _ words: [String], _ start: Int, _ end: Int, _ i: Int, _ cues: [Bool]
    ) -> Bool {
        guard end < words.count else { return false }
        let word = words[i]
        let bare = norm(word).replacingOccurrences(of: "’", with: "'")
        let right = words[end]
        let rightBare = norm(right).replacingOccurrences(of: "’", with: "'")
        if isNegation(bare) {
            let blockedRight: Set<String> = [
                "what", "why", "how", "where", "who", "when",
                "one", "more", "less", "longer", "other", "way",
            ]
            let cueWords: Set<String> = ["wait", "sorry", "mean", "meant", "instead", "rather"]
            let cueNo = bare == "no"
                && !blockedRight.contains(rightBare)
                && (cues[i] || (start..<end).contains { cueWords.contains(norm(words[$0])) })
            if !cueNo && !isNegation(rightBare) { return false }
        }
        if spanHasClock(words, start, end) && !isClockAt(words, end) { return false }
        if word.unicodeScalars.contains(where: { CharacterSet.decimalDigits.contains($0) })
            && !right.unicodeScalars.contains(where: { CharacterSet.decimalDigits.contains($0) })
            && CleanupITN.number([right]) == nil {
            return false
        }
        if word.unicodeScalars.contains(where: CleanupAtoms.isCJK)
            && !right.unicodeScalars.contains(where: CleanupAtoms.isCJK) {
            return false
        }
        if (surfaceLocked(word) || word.contains("-"))
            && !surfaceLocked(right)
            && !right.contains("-")
            && !(startsUppercaseLetter(word) && startsUppercaseLetter(right)) {
            return false
        }
        return true
    }

    private static func repeatedMask(
        _ words: [String], _ actions: [CleanupAction], _ start: Int, _ end: Int
    ) -> [Bool] {
        let len = end - start
        var validTail = Array(repeating: false, count: len + 1)
        var stepEnd: [(Int, Bool)?] = Array(repeating: nil, count: len)
        validTail[len] = true
        for off in stride(from: len - 1, through: 0, by: -1) {
            let idx = start + off
            if actions[idx] == .deleteFiller && validTail[off + 1] {
                validTail[off] = true
                stepEnd[off] = (off + 1, false)
                continue
            }
            for nextOff in stride(from: len, through: off + 1, by: -1) {
                guard validTail[nextOff] else { continue }
                let n = nextOff - off
                guard end + n <= words.count,
                      actions[end..<(end + n)].allSatisfy({ !$0.isDelete }) else { continue }
                let matches = (0..<n).allSatisfy { k in
                    let a = norm(words[idx + k])
                    let b = norm(words[end + k])
                    return !a.isEmpty && a == b
                }
                if matches && !(n == 1 && ["no", "not", "never"].contains(norm(words[idx]))) {
                    validTail[off] = true
                    stepEnd[off] = (nextOff, true)
                    break
                }
            }
        }
        var mask = Array(repeating: false, count: len)
        if var cur = (0..<len).first(where: { validTail[$0] }) {
            while let (nextOff, isRep) = stepEnd[cur] {
                if isRep {
                    for k in cur..<nextOff { mask[k] = true }
                }
                cur = nextOff
                if cur >= len { break }
            }
        }
        return mask
    }

    @discardableResult
    public static func enforce(
        words: [String],
        actions: inout [CleanupAction],
        paired: [Bool],
        cues: [Bool]
    ) -> Int {
        var restored = 0
        var start = 0
        while start < actions.count {
            if !actions[start].isDelete { start += 1; continue }
            let end: Int
            if actions[start] == .deleteFiller || actions[start] == .deleteOpener {
                let kind = actions[start]
                end = (start..<actions.count).first(where: { actions[$0] != kind }) ?? actions.count
            } else {
                end = (start..<actions.count).first(where: { !actions[$0].isDelete }) ?? actions.count
            }
            let prevKept = (0..<start).reversed().first(where: { !actions[$0].isDelete })
            var crossTerminalPaired = false
            if let p = prevKept, !endsTerminal(words[p]),
               let termIdx = (start..<end).first(where: { endsTerminal(words[$0]) }),
               !(start...termIdx).allSatisfy({ actions[$0] == .deleteFiller }) {
                let n = termIdx + 1 - start
                let exactRepeat = end + n <= words.count
                    && actions[end..<(end + n)].allSatisfy({ !$0.isDelete })
                    && (0..<n).allSatisfy({ k in
                        let a = norm(words[start + k])
                        let b = norm(words[end + k])
                        return !a.isEmpty && a == b
                    })
                    && !(n == 1 && (["no", "not", "never"].contains(norm(words[start])) || !endsTerminal(words[end])))
                if compatibleCrossTerminalRepair(words, start, termIdx, end, cues) {
                    crossTerminalPaired = true
                } else if !exactRepeat {
                    if !endsTerminal(words[end - 1]) && isExplicitCueTail(words, termIdx + 1, end) {
                        for k in start..<end { actions[k] = .keep }
                        restored += end - start
                        start = end
                    } else {
                        for k in start...termIdx { actions[k] = .keep }
                        restored += n
                        start = termIdx + 1
                    }
                    continue
                }
            }
            let len = end - start
            let spanPaired = start == 0 || !paired[start - 1] || actions[start - 1].isDelete
            let repeated = repeatedMask(words, actions, start, end)
            let veto = clauseFinalActually(words, actions, start, end)
                || clauseBoundaryRepeat(words, start, end)
                || (start..<end).contains { i in
                    ((quotative(words, i) || grammaticalVerbLike(words, i)) && actions[i].isDelete)
                        || idiomaticLaLa(words, i)
                        || (!repeated[i - start]
                            && isProtected(words[i])
                            && !((crossTerminalPaired || (spanPaired && paired[i]))
                                && pairedReplacementAllows(words, start, end, i, cues)))
                }
            if veto {
                for k in start..<end { actions[k] = .keep }
                restored += len
            } else {
                for i in start..<end where subordinateIMean(words, actions, i) {
                    actions[i] = .keep
                    actions[i + 1] = .keep
                    restored += 2
                }
            }
            start = end
        }
        if !actions.isEmpty && actions.allSatisfy(\.isDelete) {
            restored += actions.count
            for k in actions.indices { actions[k] = .keep }
        }
        return restored
    }
}

enum CleanupV3 {
    static func action(for state: Int) -> CleanupAction {
        switch state {
        case 0: return .keep
        case 1, 2: return .deleteOpener
        case 3...6: return .deleteFiller
        case 7...10: return .deleteRestart
        default: return .deleteCorrection
        }
    }

    static func decode(
        atoms: CleanupAtoms,
        logits: [CleanupLogits],
        config: CleanupConfig,
        asr: CleanupAsr
    ) -> String {
        guard atoms.items.count == logits.count else { return "" }
        let settings = config.policy(for: asr)
        var emissions = logits.map(\.action)
        if !settings.delete_openers {
            for i in emissions.indices {
                emissions[i][1] = -.infinity
                emissions[i][2] = -.infinity
            }
        }
        let states = CleanupCrf.actionCrf(weights: config.action_crf, keepBias: settings.keep_bias)
            .gated(emissions, floor: settings.min_span_prob)
        let spans = CleanupCrf.spanCrf()
            .gatedBio(logits.map(\.span), floor: settings.min_span_prob)
        var actions = states.map(action(for:))
        let paired = states.map { $0 >= 11 }
        let cues = states.map { $0 == 13 || $0 == 14 }
        let words = atoms.items.map(\.core)
        CleanupSafety.enforce(words: words, actions: &actions, paired: paired, cues: cues)
        return CleanupRender.render(
            atoms: atoms,
            logits: logits,
            actions: actions,
            spans: spans,
            pair: config.punct_pair,
            decode: settings
        )
    }
}
