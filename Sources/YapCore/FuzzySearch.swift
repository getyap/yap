import Foundation

/// A fuzzy match of a query inside a text: its relevance score and the matched character ranges
/// (offsets in `Character`s of the original text, merged into contiguous runs) for highlighting.
public struct FuzzyMatch: Equatable, Sendable {
    public let score: Int
    public let ranges: [Range<Int>]
}

/// fzf-style fuzzy matcher: the query's characters must appear in order (case-insensitive,
/// whitespace in the query ignored). The best alignment is chosen with Smith–Waterman-style
/// scoring that rewards word-boundary and consecutive matches and penalises gaps, and weak,
/// scattered alignments are rejected so long transcripts don't match every short query.
public enum FuzzySearch {
    static let scoreMatch = 16
    static let gapStart = -3
    static let gapExtension = -1
    static let bonusConsecutive = 4
    static let bonusWhitespaceBoundary = 10
    static let bonusDelimiterBoundary = 9
    static let bonusOtherBoundary = 8
    static let bonusCamel = 7
    static let firstCharMultiplier = 2

    /// Lowercased query characters with whitespace removed, ready for repeated `match` calls.
    public static func prepare(_ query: String) -> [Character] {
        query.lowercased().filter { !$0.isWhitespace }.map { $0 }
    }

    /// A text prepared once (characters, lowercased characters, per-position boundary bonuses)
    /// so repeated searches over the same history only pay for the alignment itself.
    public struct Candidate: Sendable {
        let lowered: [Character]
        let bonus: [Int]

        public init(_ text: String) {
            let original = Array(text)
            var lowered = Array(text.lowercased())
            if lowered.count != original.count {
                // Rare case-mapping that changes length (e.g. "İ"): lowercase per character to keep offsets aligned.
                lowered = original.map { $0.lowercased().first ?? $0 }
            }
            self.lowered = lowered
            self.bonus = original.indices.map { FuzzySearch.boundaryBonus(at: $0, in: original) }
        }
    }

    public static func match(_ query: String, in text: String) -> FuzzyMatch? {
        match(prepared: prepare(query), in: Candidate(text))
    }

    public static func match(
        prepared query: [Character],
        in candidate: Candidate,
        minimumScoreRatio: Double = defaultMinimumScoreRatio,
        maximumSpanFactor: Int = defaultMaximumSpanFactor
    ) -> FuzzyMatch? {
        let m = query.count
        guard m > 0 else { return nil }
        let lowered = candidate.lowered
        let n = lowered.count
        guard n >= m else { return nil }

        // Greedy forward pass: is the query a subsequence at all, and where can the alignment start?
        var qi = 0
        var firstIdx = -1
        for j in 0..<n where lowered[j] == query[qi] {
            if qi == 0 { firstIdx = j }
            qi += 1
            if qi == m { break }
        }
        guard qi == m else { return nil }
        // Backward pass: the alignment can't end after the last occurrence of the final character.
        var lastIdx = n - 1
        while lastIdx >= 0 && lowered[lastIdx] != query[m - 1] { lastIdx -= 1 }

        let start = firstIdx
        let width = lastIdx - start + 1
        guard width >= m else { return nil }

        // Flat m × width tables. score: best score with query[i] matched at text[start + k] (or `impossible`);
        // chunk: boundary bonus of the run that cell belongs to; from: predecessor offset on the best path.
        let impossible = Int.min / 4
        var score = [Int](repeating: impossible, count: m * width)
        var chunk = [Int](repeating: 0, count: m * width)
        var from = [Int](repeating: -1, count: m * width)

        for k in 0..<width where lowered[start + k] == query[0] {
            let b = candidate.bonus[start + k]
            score[k] = scoreMatch + b * firstCharMultiplier
            chunk[k] = b
        }

        if m > 1 {
            for i in 1..<m {
                let row = i * width
                let prevRow = row - width
                let qc = query[i]
                // Best predecessor at least 2 positions back, already charged for the gap up to here.
                var gapBest = impossible
                var gapFrom = -1
                for k in 1..<width {
                    if k >= 2 {
                        let viaNewGap = score[prevRow + k - 2] + gapStart
                        let extended = gapBest + gapExtension
                        if viaNewGap >= extended {
                            gapBest = viaNewGap
                            gapFrom = k - 2
                        } else {
                            gapBest = extended
                        }
                    }
                    guard lowered[start + k] == qc else { continue }
                    let b = candidate.bonus[start + k]

                    var best = impossible
                    var pred = -1
                    var runBonus = b
                    let prevScore = score[prevRow + k - 1]
                    if prevScore > impossible {
                        // Consecutive characters inherit the bonus of the run's first character.
                        runBonus = max(b, chunk[prevRow + k - 1])
                        best = prevScore + scoreMatch + max(runBonus, bonusConsecutive)
                        pred = k - 1
                    }
                    if gapFrom >= 0, gapBest > impossible {
                        let viaGap = gapBest + scoreMatch + b
                        if viaGap > best {
                            best = viaGap
                            pred = gapFrom
                            runBonus = b
                        }
                    }
                    guard pred >= 0 else { continue }
                    score[row + k] = best
                    chunk[row + k] = runBonus
                    from[row + k] = pred
                }
            }
        }

        let lastRow = (m - 1) * width
        var bestScore = impossible
        var bestEnd = -1
        for k in 0..<width where score[lastRow + k] > bestScore {
            bestScore = score[lastRow + k]
            bestEnd = k
        }
        guard bestEnd >= 0, bestScore >= minimumScore(forQueryLength: m, ratio: minimumScoreRatio) else { return nil }

        var positions = [Int](repeating: 0, count: m)
        var k = bestEnd
        for i in stride(from: m - 1, through: 0, by: -1) {
            positions[i] = start + k
            k = from[i * width + k]
        }
        // Matched characters must stay local: a query can't be assembled from letters spread across a paragraph.
        guard positions[m - 1] - positions[0] + 1 <= maximumSpan(forQueryLength: m, factor: maximumSpanFactor) else {
            return nil
        }
        return FuzzyMatch(score: bestScore, ranges: mergedRanges(positions))
    }

    public static let defaultMaximumSpanFactor = 3

    static func maximumSpan(forQueryLength m: Int, factor: Int) -> Int {
        m * factor + 3
    }

    /// Best score a query of length `m` can reach: every character matched consecutively from a word start.
    static func idealScore(forQueryLength m: Int) -> Int {
        scoreMatch * m + bonusWhitespaceBoundary * firstCharMultiplier + bonusWhitespaceBoundary * (m - 1)
    }

    /// Fraction of the ideal score a match must reach. Typos and skipped letters inside a word
    /// ("fuzy", "scrl", "gh pr" → "GitHub PR") stay above it; letters scattered across a long
    /// transcript fall below it.
    public static let defaultMinimumScoreRatio: Double = 0.6

    static func minimumScore(forQueryLength m: Int, ratio: Double) -> Int {
        Int((Double(idealScore(forQueryLength: m)) * ratio).rounded(.up))
    }

    static func boundaryBonus(at index: Int, in chars: [Character]) -> Int {
        guard index > 0 else { return bonusWhitespaceBoundary }
        let prev = chars[index - 1]
        let cur = chars[index]
        if prev.isWhitespace { return bonusWhitespaceBoundary }
        if "/,:;|-_.\\".contains(prev) { return bonusDelimiterBoundary }
        if !(prev.isLetter || prev.isNumber) && (cur.isLetter || cur.isNumber) { return bonusOtherBoundary }
        if prev.isLowercase && cur.isUppercase { return bonusCamel }
        if !prev.isNumber && cur.isNumber { return bonusCamel }
        return 0
    }

    private static func mergedRanges(_ positions: [Int]) -> [Range<Int>] {
        var ranges: [Range<Int>] = []
        for p in positions {
            if let last = ranges.last, last.upperBound == p {
                ranges[ranges.count - 1] = last.lowerBound..<(p + 1)
            } else {
                ranges.append(p..<(p + 1))
            }
        }
        return ranges
    }
}
