import Foundation

/// A fuzzy match of a query inside a text: its relevance score and the matched character ranges
/// (offsets in `Character`s of the original text, merged into contiguous runs) for highlighting.
public struct FuzzyMatch: Equatable, Sendable {
    public let score: Int
    private let runs: Runs

    /// Searching for one letter matches most of History, so those matches don't allocate.
    private enum Runs: Sendable {
        case one(Range<Int>)
        case many([Range<Int>])
    }

    public var ranges: [Range<Int>] {
        switch runs {
        case .one(let range): return [range]
        case .many(let ranges): return ranges
        }
    }

    fileprivate init(score: Int, range: Range<Int>) {
        self.score = score
        runs = .one(range)
    }

    fileprivate init(score: Int, ranges: [Range<Int>]) {
        self.score = score
        runs = .many(ranges)
    }

    public static func == (a: FuzzyMatch, b: FuzzyMatch) -> Bool {
        a.score == b.score && a.ranges == b.ranges
    }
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

    /// A query prepared once (lowercased, whitespace removed) for repeated `match` calls.
    public struct Query: Sendable {
        let characters: [Character]
        /// The same query as ASCII bytes, or nil when it has characters no ASCII text can contain.
        let ascii: [UInt8]?
        /// For each byte, the query positions holding it (bit `i` = position `i`). Empty past 64 characters.
        let positionMasks: [UInt64]
        /// The characters that an ASCII text has to contain.
        fileprivate let required: UInt64

        init(_ query: String) {
            let characters = query.lowercased().filter { !$0.isWhitespace }.map { $0 }
            self.characters = characters
            // Normalizing first keeps canonical equivalents of ASCII (e.g. the Greek question mark) matching.
            let bytes = characters.map { Array(String($0).precomposedStringWithCanonicalMapping.utf8) }
            let ascii = bytes.allSatisfy { $0.count == 1 && $0[0] < 0x80 } ? bytes.map { $0[0] } : nil
            self.ascii = ascii
            required = ascii.map(FuzzySearch.characterSet) ?? 0
            guard let ascii, ascii.count <= 64 else {
                positionMasks = []
                return
            }
            var masks = [UInt64](repeating: 0, count: 256)
            for (i, byte) in ascii.enumerated() { masks[Int(byte)] |= 1 << UInt64(i) }
            positionMasks = masks
        }
    }

    public static func prepare(_ query: String) -> Query {
        Query(query)
    }

    /// A text prepared once (lowercased units, per-position boundary bonuses) so repeated searches
    /// over the same history only pay for the alignment itself. Plain ASCII, i.e. nearly every
    /// transcript, is stored and matched as bytes; everything else as `Character`s.
    public struct Candidate: Sendable {
        let ascii: [UInt8]
        let characters: [Character]
        let bonus: [UInt8]
        let isASCII: Bool
        /// The characters in an ASCII text.
        fileprivate let contained: UInt64

        public init(_ text: String) {
            var text = text
            let prepared = text.withUTF8 { utf8 -> (lowered: [UInt8], bonus: [UInt8])? in
                // "\r\n" is a single Character, so byte offsets would drift from Character offsets.
                guard utf8.allSatisfy({ $0 < 0x80 && $0 != 0x0D }) else { return nil }
                return AsciiTables.shared.prepare(utf8)
            }
            if let prepared {
                ascii = prepared.lowered
                bonus = prepared.bonus
                characters = []
                isASCII = true
                contained = FuzzySearch.characterSet(prepared.lowered)
                return
            }
            let original = Array(text)
            var lowered = Array(text.lowercased())
            if lowered.count != original.count {
                // Rare case-mapping that changes length (e.g. "İ"): lowercase per character to keep offsets aligned.
                lowered = original.map { $0.lowercased().first ?? $0 }
            }
            ascii = []
            characters = lowered
            bonus = original.indices.map { UInt8(FuzzySearch.boundaryBonus(at: $0, in: original)) }
            isASCII = false
            contained = 0
        }
    }

    /// Byte-level lowercasing and boundary bonuses, derived from `boundaryBonus` so both paths agree.
    private struct AsciiTables {
        static let shared = AsciiTables()
        private static let classCount = 6
        private let characterClass: [UInt8]
        private let bonuses: [UInt8]

        init() {
            // One representative per class: whitespace, delimiter, lowercase, uppercase, digit, other.
            let representatives: [Character] = [" ", "/", "a", "A", "0", "!"]
            characterClass = (UInt8(0)..<128).map { byte in
                let c = Character(UnicodeScalar(byte))
                if c.isWhitespace { return 0 }
                if FuzzySearch.delimiters.contains(c) { return 1 }
                if c.isLowercase { return 2 }
                if c.isUppercase { return 3 }
                if c.isNumber { return 4 }
                return 5
            }
            bonuses = representatives.flatMap { previous in
                representatives.map { UInt8(FuzzySearch.boundaryBonus(at: 1, in: [previous, $0])) }
            }
        }

        func prepare(_ utf8: UnsafeBufferPointer<UInt8>) -> (lowered: [UInt8], bonus: [UInt8]) {
            let lowered = [UInt8](unsafeUninitializedCapacity: utf8.count) { out, count in
                for i in 0..<utf8.count {
                    let b = utf8[i]
                    out[i] = b &- 0x41 < 26 ? b | 0x20 : b
                }
                count = utf8.count
            }
            let bonus = [UInt8](unsafeUninitializedCapacity: utf8.count) { out, count in
                var previous = 0 // The start of the text scores like a position after whitespace.
                for i in 0..<utf8.count {
                    let current = Int(characterClass[Int(utf8[i])])
                    out[i] = bonuses[previous * Self.classCount + current]
                    previous = current
                }
                count = utf8.count
            }
            return (lowered, bonus)
        }
    }

    public static func match(_ query: String, in text: String) -> FuzzyMatch? {
        match(prepared: prepare(query), in: Candidate(text))
    }

    public static func match(
        prepared query: Query,
        in candidate: Candidate,
        minimumScoreRatio: Double = defaultMinimumScoreRatio,
        maximumSpanFactor: Int = defaultMaximumSpanFactor
    ) -> FuzzyMatch? {
        let m = query.characters.count
        let n = candidate.bonus.count
        guard m > 0, n >= m else { return nil }
        let limits = Limits(queryLength: m, ratio: minimumScoreRatio, factor: maximumSpanFactor)

        return candidate.bonus.withUnsafeBufferPointer { bonus in
            if candidate.isASCII {
                guard let ascii = query.ascii, query.required & ~candidate.contained == 0 else { return nil }
                return ascii.withUnsafeBufferPointer { q in
                    candidate.ascii.withUnsafeBufferPointer { text in
                        matchASCII(q, masks: query.positionMasks, in: text, bonus: bonus, limits: limits)
                    }
                }
            }
            return query.characters.withUnsafeBufferPointer { q in
                candidate.characters.withUnsafeBufferPointer { text in
                    alignWhole(q, in: text, bonus: bonus, limits: limits)
                }
            }
        }
    }

    /// Acceptance thresholds for a query, plus the widest span that could still reach the minimum score.
    private struct Limits {
        let minimumScore: Int
        let maximumSpan: Int
        let widestScoringSpan: Int

        init(queryLength m: Int, ratio: Double, factor: Int) {
            minimumScore = FuzzySearch.minimumScore(forQueryLength: m, ratio: ratio)
            maximumSpan = FuzzySearch.maximumSpan(forQueryLength: m, factor: factor)
            // Every skipped character costs at least `gapExtension` (-1) from the ideal score.
            widestScoringSpan = m + max(0, FuzzySearch.idealScore(forQueryLength: m) - minimumScore)
        }
    }

    private struct Alignment {
        var score: Int
        var start: Int
        var end: Int
        var ranges: [Range<Int>]
    }

    private static func finish(_ best: Alignment, limits: Limits) -> FuzzyMatch? {
        guard best.score >= limits.minimumScore else { return nil }
        // Matched characters must stay local: a query can't be assembled from letters spread across a paragraph.
        guard best.end - best.start + 1 <= limits.maximumSpan else { return nil }
        return FuzzyMatch(score: best.score, ranges: best.ranges)
    }

    /// Bounds of every possible alignment, or nil if the query isn't a subsequence of the text.
    private static func subsequenceRange<T: Equatable>(
        of query: UnsafeBufferPointer<T>,
        in text: UnsafeBufferPointer<T>
    ) -> Range<Int>? {
        let m = query.count
        var qi = 0
        var first = -1
        for j in 0..<text.count where text[j] == query[qi] {
            if qi == 0 { first = j }
            qi += 1
            if qi == m { break }
        }
        guard qi == m else { return nil }
        // The alignment can't end after the last occurrence of the final character.
        var last = text.count - 1
        while text[last] != query[m - 1] { last -= 1 }
        return first..<(last + 1)
    }

    /// One bit for each letter and digit in `text`, and one for all other characters except spaces, which
    /// queries don't have.
    private static func characterSet(_ text: [UInt8]) -> UInt64 {
        var set: UInt64 = 0
        for byte in text {
            switch byte {
            case 0x61...0x7A: set |= 1 << UInt64(byte - 0x61)
            case 0x30...0x39: set |= 1 << UInt64(byte - 0x30 + 26)
            case 0x20: break
            default: set |= 1 << 63
            }
        }
        return set
    }

    /// Finds, in one pass, the stretches of text close-knit enough to reach the minimum score and
    /// aligns only those. Most transcripts have none.
    private static func matchASCII(
        _ query: UnsafeBufferPointer<UInt8>,
        masks: [UInt64],
        in text: UnsafeBufferPointer<UInt8>,
        bonus: UnsafeBufferPointer<UInt8>,
        limits: Limits
    ) -> FuzzyMatch? {
        let m = query.count
        let base = text.baseAddress!

        // `memchr` rejects texts missing a query character far faster than any table.
        var cursor = 0
        var first = 0
        for i in 0..<m {
            guard let hit = memchr(base + cursor, Int32(query[i]), text.count - cursor) else { return nil }
            let index = UnsafeRawPointer(hit) - UnsafeRawPointer(base)
            if i == 0 { first = index }
            cursor = index + 1
        }

        if m == 1 {
            // The first occurrence with the highest boundary bonus wins.
            var position = first
            var next = cursor
            while bonus[position] < UInt8(bonusWhitespaceBoundary),
                  let hit = memchr(base + next, Int32(query[0]), text.count - next) {
                let index = UnsafeRawPointer(hit) - UnsafeRawPointer(base)
                if bonus[index] > bonus[position] { position = index }
                next = index + 1
            }
            let score = scoreMatch + Int(bonus[position]) * firstCharMultiplier
            guard score >= limits.minimumScore, limits.maximumSpan >= 1 else { return nil }
            return FuzzyMatch(score: score, range: position..<(position + 1))
        }

        guard !masks.isEmpty else {
            return alignWhole(query, in: text, bonus: bonus, limits: limits)
        }

        // starts[i]: latest start of an in-order match of query[0...i] seen so far. At each occurrence of
        // the final character that gives the tightest span ending there.
        var regions: [Range<Int>] = []
        var isLocal = false
        withUnsafeTemporaryAllocation(of: Int.self, capacity: m) { starts in
            starts.initialize(repeating: -1)
            masks.withUnsafeBufferPointer { masks in
                for j in first..<text.count {
                    var pending = masks[Int(text[j])]
                    // Highest position first, so one character can't fill two query positions.
                    while pending != 0 {
                        let i = 63 - pending.leadingZeroBitCount
                        pending ^= 1 << UInt64(i)
                        starts[i] = i == 0 ? j : starts[i - 1]
                        guard i == m - 1, starts[i] >= 0 else { continue }
                        let span = j - starts[i] + 1
                        guard span <= limits.widestScoringSpan else { continue }
                        if span <= limits.maximumSpan { isLocal = true }
                        let lower = max(first, j + 1 - limits.widestScoringSpan)
                        if let last = regions.last, lower <= last.upperBound {
                            regions[regions.count - 1] = last.lowerBound..<(j + 1)
                        } else {
                            regions.append(lower..<(j + 1))
                        }
                    }
                }
            }
        }
        guard isLocal else { return nil }
        var best: Alignment?
        masks.withUnsafeBufferPointer { masks in
            for region in regions {
                align(queryLength: m, bonus: bonus, range: region, best: &best) { j, visit in
                    var pending = masks[Int(text[j])]
                    while pending != 0 {
                        let i = 63 - pending.leadingZeroBitCount
                        pending ^= 1 << UInt64(i)
                        visit(i)
                    }
                }
            }
        }
        return best.flatMap { finish($0, limits: limits) }
    }

    /// Aligns against the full text by comparing characters directly: for non-ASCII text and very long queries.
    private static func alignWhole<T: Equatable>(
        _ query: UnsafeBufferPointer<T>,
        in text: UnsafeBufferPointer<T>,
        bonus: UnsafeBufferPointer<UInt8>,
        limits: Limits
    ) -> FuzzyMatch? {
        guard let range = subsequenceRange(of: query, in: text) else { return nil }
        var best: Alignment?
        align(queryLength: query.count, bonus: bonus, range: range, best: &best) { j, visit in
            for i in stride(from: query.count - 1, through: 0, by: -1) where query[i] == text[j] { visit(i) }
        }
        return best.flatMap { finish($0, limits: limits) }
    }

    /// Alignment state of one query position while scanning the text.
    private struct Row {
        static let impossible = Int32.min / 4
        /// Most recent cell where this query position matched.
        var position: Int32 = -1
        var score: Int32 = impossible
        /// Boundary bonus of the consecutive run that cell belongs to.
        var chunk: Int32 = 0
        var cell: Int32 = -1
        /// Best earlier cell to continue from after a gap, with its score made position-independent.
        var gapScore: Int32 = impossible
        var gapCell: Int32 = -1

        /// Best cell to jump from once the most recent one is also at least one character behind.
        func gapIncludingLatest() -> (score: Int32, cell: Int32) {
            guard position >= 0 else { return (gapScore, gapCell) }
            let latest = score - Int32(gapExtension) * position
            return latest >= gapScore ? (latest, cell) : (gapScore, gapCell)
        }
    }

    /// Smith–Waterman-style alignment of the query within `range`, replacing `best` if it scores higher.
    /// Only matching (query position, text position) pairs cost anything: gaps are linear, so a row's best
    /// predecessor is a running maximum. `matches` must visit a text index's query positions in
    /// descending order, so each row reads its predecessor from before the current character.
    @inline(__always)
    private static func align(
        queryLength m: Int,
        bonus: UnsafeBufferPointer<UInt8>,
        range: Range<Int>,
        best: inout Alignment?,
        matches: (_ textIndex: Int, _ visit: (_ queryIndex: Int) -> Void) -> Void
    ) {
        var cells: [(position: Int32, previous: Int32)] = []
        cells.reserveCapacity(range.count)
        var bestScore = best.map { Int32($0.score) } ?? Row.impossible
        var bestCell: Int32 = -1

        withUnsafeTemporaryAllocation(of: Row.self, capacity: m) { rows in
            rows.initialize(repeating: Row())
            for index in range {
                let k = Int32(index - range.lowerBound)
                matches(index) { i in
                    let b = Int32(bonus[index])
                    var score = Row.impossible
                    var chunk = b
                    var previous: Int32 = -1
                    if i == 0 {
                        score = Int32(scoreMatch) + b * Int32(firstCharMultiplier)
                    } else {
                        let prior = rows[i - 1]
                        var gap = (score: prior.gapScore, cell: prior.gapCell)
                        if prior.position == k - 1, k > 0 {
                            // Consecutive characters inherit the bonus of the run's first character.
                            chunk = max(b, prior.chunk)
                            score = prior.score + Int32(scoreMatch) + max(chunk, Int32(bonusConsecutive))
                            previous = prior.cell
                        } else {
                            gap = prior.gapIncludingLatest()
                        }
                        if gap.cell >= 0 {
                            let viaGap = gap.score + Int32(gapExtension) * (k - 2) + Int32(gapStart) + Int32(scoreMatch) + b
                            if viaGap > score {
                                score = viaGap
                                chunk = b
                                previous = gap.cell
                            }
                        }
                        guard previous >= 0 else { return }
                    }

                    let cell = Int32(cells.count)
                    cells.append((Int32(index), previous))
                    let gap = rows[i].gapIncludingLatest()
                    rows[i] = Row(position: k, score: score, chunk: chunk, cell: cell, gapScore: gap.score, gapCell: gap.cell)
                    if i == m - 1, score > bestScore {
                        bestScore = score
                        bestCell = cell
                    }
                }
            }
        }
        guard bestCell >= 0 else { return }

        let end = Int(cells[Int(bestCell)].position)
        var start = end
        var ranges: [Range<Int>] = []
        var cell = bestCell
        while cell >= 0 {
            start = Int(cells[Int(cell)].position)
            if let last = ranges.last, last.lowerBound == start + 1 {
                ranges[ranges.count - 1] = start..<last.upperBound
            } else {
                ranges.append(start..<(start + 1))
            }
            cell = cells[Int(cell)].previous
        }
        ranges.reverse()
        best = Alignment(score: Int(bestScore), start: start, end: end, ranges: ranges)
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

    private static let delimiters = "/,:;|-_.\\"

    static func boundaryBonus(at index: Int, in chars: [Character]) -> Int {
        guard index > 0 else { return bonusWhitespaceBoundary }
        let prev = chars[index - 1]
        let cur = chars[index]
        if prev.isWhitespace { return bonusWhitespaceBoundary }
        if delimiters.contains(prev) { return bonusDelimiterBoundary }
        if !(prev.isLetter || prev.isNumber) && (cur.isLetter || cur.isNumber) { return bonusOtherBoundary }
        if prev.isLowercase && cur.isUppercase { return bonusCamel }
        if !prev.isNumber && cur.isNumber { return bonusCamel }
        return 0
    }
}
