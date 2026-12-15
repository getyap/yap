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

    private static func spokenHour(_ words: [Substring], _ i: Int) -> Int? {
        guard i + 1 < words.count, isMeridiem(words[i + 1]) else { return nil }
        let hours = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"]
        return hours.firstIndex(of: words[i].lowercased()).map { $0 + 1 }
    }

    private static func valueStart(_ words: [Substring], _ i: Int) -> Bool {
        i < words.count && (words[i].first?.isNumber == true || spokenHour(words, i) != nil)
    }

    private static func isMeridiem(_ word: Substring) -> Bool {
        word.lowercased().wholeMatch(of: /[ap]\.?m\.?[,.?]?/) != nil
    }

    private static func isDay(_ word: Substring) -> Bool {
        word.lowercased().wholeMatch(of: /(?:today|tomorrow|tonight|monday|tuesday|wednesday|thursday|friday|saturday|sunday)[.?]?/) != nil
    }

    // Present one explicit cue between numbers to the tagger. Keep source
    // slices so rejected edits retain every hesitation and repeated cue.
    static func modelWords(_ line: String) -> [Substring] {
        let words = line.split(whereSeparator: { $0.isWhitespace })
        var skip = Set<Int>()
        for number in words.indices where valueStart(words, number) {
            var start = number + 1
            if start < words.count, isMeridiem(words[start]) { start += 1 }
            // Compare the two times without asking the tagger to delete the day.
            let afterValue = start
            if start < words.count, isDay(words[start]) { start += 1 }
            var i = start
            var firstCue: Range<Int>?
            while i < words.count {
                let word = words[i].lowercased()
                if word.wholeMatch(of: /(?:um+|uh+|erm+),?/) != nil { i += 1; continue }
                let cue = i
                if i + 1 < words.count,
                   (word + " " + words[i + 1].lowercased()).wholeMatch(of: /(?:i mean|make that|no,? wait),?/) != nil {
                    i += 2
                } else if word.wholeMatch(of: /(?:no|sorry|actually),?/) != nil {
                    i += 1
                } else { break }
                if firstCue == nil { firstCue = cue..<i }
            }
            guard let firstCue, valueStart(words, i) else { continue }
            skip.formUnion(afterValue..<firstCue.lowerBound)
            skip.formUnion(firstCue.upperBound..<i)
        }
        return skip.isEmpty ? words : words.indices.compactMap { skip.contains($0) ? nil : words[$0] }
    }

    private static func clock(_ words: [Substring], _ range: Range<Int>) -> Bool {
        guard (1...2).contains(range.count), valueStart(words, range.lowerBound) else { return false }
        if words[range.lowerBound].first?.isNumber != true { return range.count == 2 }
        let text = words[range].joined(separator: " ").lowercased()
        return text.wholeMatch(of: /(?:(?:0?[1-9]|1[0-2])(?::[0-5][0-9])? ?[ap]\.?m\.?|(?:[01]?[0-9]|2[0-3]):[0-5][0-9])[,.?]?/) != nil
    }

    // Explicit end-of-sentence scheduling repairs are unambiguous even when
    // the tagger misses the edit. Never infer a repair from bare numbers.
    static func schedulingActions(_ words: [Substring], _ predicted: [Action]) -> [Action] {
        guard let at = words.suffix(9).lastIndex(where: { $0.lowercased() == "at" }),
              at + 1 < words.count else { return predicted }
        let start = at + (words[at + 1].lowercased() == "like" ? 2 : 1)
        let end = words.count - (isDay(words[words.count - 1]) ? 1 : 0)
        for oldWidth in 1...2 where start + oldWidth < end {
            let cue = start + oldWidth
            guard clock(words, start..<cue) else { continue }
            for width in 1...2 where end - width > cue {
                let next = end - width
                guard clock(words, next..<end), isCue(words[cue..<next]) else { continue }
                var actions = predicted
                actions[at] = .keep
                if start > at + 1 { actions[at + 1] = .delete }
                for j in start..<cue { actions[j] = .original }
                for j in cue..<next { actions[j] = .cue }
                for j in next..<words.count { actions[j] = .keep }
                return actions
            }
        }
        return predicted
    }

    private static func isCue(_ words: ArraySlice<Substring>) -> Bool {
        words.joined(separator: " ").lowercased().wholeMatch(of: /(?:no|sorry|i mean|actually|make that|no,? wait),?/) != nil
    }

    // A correction replaces a value. A day inside the proposed deletion
    // still belongs to the question unless the speaker supplied another day.
    private enum Repair { case remove, retainDay(Substring) }

    private static func numericCorrection(_ line: String, _ words: [Substring], _ actions: [Action], _ range: Range<Int>) -> Repair? {
        let end = range.upperBound
        let start = range.lowerBound
        guard end < words.count, actions[end] == .keep,
              let cue = actions[range].firstIndex(of: .cue), cue > start,
              actions[start..<cue].allSatisfy({ $0 == .original }),
              actions[cue..<end].allSatisfy({ $0 == .cue }) else { return nil }
        guard isCue(words[cue..<end]) else { return nil }
        let gap = line[words[cue - 1].endIndex..<words[cue].startIndex]
        let day = gap.split(whereSeparator: { $0.isWhitespace }).first(where: isDay)
        let count = day == nil && cue == start + 1 && words[start].wholeMatch(of: /[0-9]+,?/) != nil
        guard count || clock(words, start..<cue) else { return nil }
        if count && words[end].wholeMatch(of: /[0-9]+[,.?]?/) != nil { return .remove }
        let newEnd = end + 1 < words.count && actions[end + 1] == .keep && clock(words, end..<(end + 2)) ? end + 2 : end + 1
        guard clock(words, end..<newEnd) else { return nil }
        guard let day else { return .remove }
        if newEnd == words.count { return .retainDay(day) }
        return isDay(words[newEnd]) && actions[newEnd] == .keep ? .remove : nil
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
        edits: while i < words.count {
            guard remove[i] else { i += 1; continue }
            let start = i
            while i < words.count && remove[i] { i += 1 }
            let span = words[start..<i]
            let cue = span.map { $0.lowercased().trimmingCharacters(in: .punctuationCharacters) }.joined(separator: " ")
            // Dropping just the cue would leave both alternatives side by side.
            if ["i mean", "sorry", "actually", "or rather", "make that"].contains(cue) { continue }
            // All other edits retain the normal protections.
            let protected = ["like", "not", "never", "nothing", "neither", "nor", "without", "none", "cannot"]
            // A filler directly before the old value can share its deletion span.
            var number = start
            while number < i, actions[number] == .delete {
                let token = words[number].lowercased()
                guard token.wholeMatch(of: /(?:um+|uh+|erm+),?/) != nil ||
                    (token == "like" && number > 0 && words[number - 1].lowercased() == "at") else { break }
                number += 1
            }
            let repair = numericCorrection(line, words, actions, number..<i)
            if repair == nil {
                if span.contains(where: isMeridiem) { continue edits }
                for (offset, word) in span.enumerated() {
                    let key = word.lowercased().trimmingCharacters(in: .punctuationCharacters)
                    guard !protected.contains(key), !key.hasSuffix("n't"), !key.hasSuffix("n’t"),
                          !word.contains(where: { $0.isNumber || "/@_:=#\\+<>".contains($0) }),
                          !word.contains("--"), !word.contains(where: { ".!?".contains($0) }),
                          !word.contains(where: { !$0.isASCII && $0.isLetter }),
                          key != "no" || (span.count > 1 && offset == span.count - 1 && i < words.count)
                    else { continue edits }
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
                if case let .retainDay(day) = repair, let last = words.last {
                    var value = line[cursor..<last.endIndex]
                    if value.last == "?" || (value.last == "." && !last.lowercased().hasSuffix(".m.")) { value = value.dropLast() }
                    result += value + " " + day
                    if let mark = last.last, ".?".contains(mark), day.last != ".", day.last != "?" { result.append(mark) }
                    cursor = last.endIndex
                    break
                }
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
