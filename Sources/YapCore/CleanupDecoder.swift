import Foundation

// Hex CleanupTagger v3 action head. Decode only disfluencies, leaving unrelated
// spelling, punctuation, number formatting and style exactly as dictated.
// https://github.com/anomalyco/hex/blob/main/docs/cleanup-v3-runtime.md
struct CleanupDecoder: Decodable {
    struct Weights: Decodable {
        let start, end: [Double]
        let trans: [[Double]]
    }
    struct Policy: Decodable {
        let keep_bias, min_span_prob: Double
    }
    let action_crf: Weights
    let decode_by_asr: [String: Policy]

    private static let starts = [0, 1, 3, 4, 7, 8, 11]
    private static func successors(_ state: Int) -> [Int] {
        switch state {
        case 1, 2: starts + [2]
        case 4, 5: [5, 6]
        case 8, 9: [9, 10]
        case 11, 12: [12, 13]
        case 13, 14: starts + [14]
        default: starts
        }
    }

    // Viterbi with the schema's hard transition constraints. Forward and
    // backward log masses let us reject a whole uncertain edit as one unit.
    func actions(_ emissions: [[Double]], policy: Policy) -> [CleanupText.Action] {
        let n = emissions.count
        let states = 0..<15
        let empty = Array(repeating: -Double.infinity, count: 15)
        var forward = Array(repeating: empty, count: n + 1)
        forward[0][0] = 0
        var best = forward[0]
        var back = Array(repeating: Array(repeating: 0, count: 15), count: n)
        func score(_ i: Int, _ a: Int, _ b: Int) -> Double {
            let edge = i == 0 ? action_crf.start[b] : action_crf.trans[a][b]
            return edge + emissions[i][b] - (a == 0 && b != 0 ? policy.keep_bias : 0)
        }
        func add(_ a: Double, _ b: Double) -> Double {
            if !a.isFinite { return b }
            if !b.isFinite { return a }
            return max(a, b) + log1p(exp(-abs(a - b)))
        }
        for i in emissions.indices {
            var next = empty
            for a in states where best[a].isFinite {
                for b in Self.successors(a) {
                    let step = score(i, a, b)
                    forward[i + 1][b] = add(forward[i + 1][b], forward[i][a] + step)
                    if best[a] + step > next[b] {
                        next[b] = best[a] + step
                        back[i][b] = a
                    }
                }
            }
            best = next
        }
        var suffix = Array(repeating: empty, count: n + 1)
        for a in states where Self.successors(a).contains(0) {
            suffix[n][a] = action_crf.end[a]
        }
        var state = states.max { best[$0] + suffix[n][$0] < best[$1] + suffix[n][$1] } ?? 0
        var path = Array(repeating: 0, count: n)
        for i in emissions.indices.reversed() {
            path[i] = state
            state = back[i][state]
            for a in states {
                for b in Self.successors(a) {
                    suffix[i][a] = add(suffix[i][a], score(i, a, b) + suffix[i + 1][b])
                }
            }
        }
        var actions = Array(repeating: CleanupText.Action.keep, count: n)
        var i = 0
        while i < n {
            guard path[i] != 0 else { i += 1; continue }
            let start = i
            var mass = forward[i]
            while i < n && path[i] != 0 {
                var next = empty
                for a in states where mass[a].isFinite {
                    for b in Self.successors(a) where b != 0 {
                        next[b] = add(next[b], mass[a] + score(i, a, b))
                    }
                }
                mass = next
                i += 1
            }
            let joint = states.reduce(-Double.infinity) { add($0, mass[$1] + suffix[i][$1]) }
            guard joint - suffix[0][0] >= log(policy.min_span_prob) else { continue }
            // Openers can convey intent. A correction cue needs a replacement.
            if i == n && path[start..<i].contains(13) { continue }
            for j in start..<i {
                switch path[j] {
                case 3...10: actions[j] = .delete
                case 11, 12: actions[j] = .original
                case 13, 14: actions[j] = .cue
                default: break
                }
            }
        }
        return actions
    }
}

public enum CleanupText {
    public enum Action { case keep, delete, original, cue }

    // Parakeet can group "um" with the old time or label the entire cue
    // as filler. Hide hesitations around explicit numeric cues from inference
    // only. Keep source slices so an unconfirmed correction remains verbatim.
    static func modelWords(_ line: String) -> [Substring] {
        let words = line.split(whereSeparator: { $0.isWhitespace })
        func hesitation(_ word: Substring) -> Bool {
            word.lowercased().wholeMatch(of: /(?:um+|uh+|erm+),?/) != nil
        }
        var skip = Set<Int>()
        for i in words.indices where words[i].lowercased().wholeMatch(of: /(?:no|sorry|actually),?/) != nil {
            var left = i
            var right = i + 1
            while left > 0 && hesitation(words[left - 1]) { left -= 1 }
            while right < words.count && hesitation(words[right]) { right += 1 }
            guard left > 0, right < words.count, left < i || right > i + 1,
                  words[right].first?.isNumber == true else { continue }
            let marker = words[left - 1].lowercased().wholeMatch(of: /[ap]\.?m\.?[,.?]?/) != nil
            let number = left - (marker ? 2 : 1)
            guard number >= 0, words[number].first?.isNumber == true else { continue }
            skip.formUnion(left..<i)
            skip.formUnion((i + 1)..<right)
        }
        return skip.isEmpty ? words : words.indices.compactMap { skip.contains($0) ? nil : words[$0] }
    }

    // Only a complete, confidence-gated original + cue pair can override
    // digit protection. A terminal is allowed on a clock time, never a bare count.
    private static func numericCorrection(_ words: [Substring], _ actions: [Action], _ range: Range<Int>) -> Bool {
        let end = range.upperBound
        guard end < words.count, actions[end] == .keep,
              let cue = actions[range].firstIndex(of: .cue), cue > range.lowerBound,
              actions[range.lowerBound..<cue].allSatisfy({ $0 == .original }),
              actions[cue..<end].allSatisfy({ $0 == .cue }) else { return false }
        let phrase = words[cue..<end].joined(separator: " ").lowercased()
        guard phrase.wholeMatch(of: /(?:no|sorry|i mean|actually|make that|no,? wait),?/) != nil else { return false }

        let old = words[range.lowerBound..<cue].joined(separator: " ").lowercased()
        let clock = /(?:(?:0?[1-9]|1[0-2])(?::[0-5][0-9])? ?[ap]\.?m\.?|(?:[01]?[0-9]|2[0-3]):[0-5][0-9])[,.?]?/
        let count = old.wholeMatch(of: /[0-9]+,?/) != nil
        guard count || old.wholeMatch(of: clock) != nil else { return false }

        let next = words[end].lowercased()
        if count && next.wholeMatch(of: /[0-9]+[,.?]?/) != nil { return true }
        if next.wholeMatch(of: clock) != nil { return true }
        guard end + 1 < words.count, actions[end + 1] == .keep else { return false }
        return (next + " " + words[end + 1].lowercased()).wholeMatch(of: clock) != nil
    }

    // Preserve original ranges so untouched whitespace and punctuation survive.
    public static func render(_ line: String, remove: [Bool]) -> String {
        render(line, actions: remove.map { $0 ? .delete : .keep })
    }

    public static func render(_ line: String, actions: [Action]) -> String {
        render(line, words: line.split(whereSeparator: { $0.isWhitespace }), actions: actions)
    }

    static func render(_ line: String, words: [Substring], actions: [Action]) -> String {
        let remove = actions.map { $0 != .keep }
        guard words.count == remove.count, remove.contains(true), remove.contains(false) else { return line }
        var result = ""
        var cursor = line.startIndex
        var i = 0
        while i < words.count {
            guard remove[i] else { i += 1; continue }
            let start = i
            while i < words.count && remove[i] { i += 1 }
            let span = words[start..<i]
            let cue = span.map { $0.lowercased().trimmingCharacters(in: .punctuationCharacters) }.joined(separator: " ")
            // Dropping just the cue would leave both alternatives side by side.
            if start > 0 && ["i mean", "sorry", "actually", "or rather", "make that"].contains(cue) { return line }
            // All other edits retain the normal protections.
            let protected = ["like", "not", "never", "nothing", "neither", "nor", "without", "none", "cannot"]
            if !numericCorrection(words, actions, start..<i) {
                for (offset, word) in span.enumerated() {
                    let key = word.lowercased().trimmingCharacters(in: .punctuationCharacters)
                    guard !protected.contains(key), !key.hasSuffix("n't"), !key.hasSuffix("n’t"),
                          !word.contains(where: { $0.isNumber || "/@_:=#\\+<>".contains($0) }),
                          !word.contains("--"), !word.contains(where: { ".!?".contains($0) }),
                          !word.contains(where: { !$0.isASCII && $0.isLetter }),
                          key != "no" || (span.count > 1 && offset == span.count - 1 && i < words.count)
                    else { return line }
                }
            }
            let left = start == 0 ? words[start].startIndex : words[start - 1].endIndex
            result += line[cursor..<left]
            if result.last == "," && start > 0 { result.removeLast() }
            if i == words.count {
                cursor = line.endIndex
            } else {
                if start > 0 { result += " " }
                cursor = words[i].startIndex
                if start == 0, words[0].first?.isUppercase == true, line[cursor].isLowercase {
                    result += line[cursor].uppercased()
                    cursor = line.index(after: cursor)
                }
            }
        }
        result += line[cursor...]
        return result
    }
}
