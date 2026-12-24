using System.Numerics;
using System.Text;

namespace YapUI;

/// A matched run, in UTF-16 code units like `string` indexes and WinUI's `TextRange`.
public readonly record struct FuzzyRange(int Start, int Length)
{
    public int End => Start + Length;
}

/// A match's score and its matched runs, sorted and merged.
public sealed class FuzzyMatch(int score, FuzzyRange[] ranges)
{
    public int Score { get; } = score;
    public FuzzyRange[] Ranges { get; } = ranges;
}

/// A query prepared once (lowercased, whitespace removed) for repeated `FuzzySearch.Match` calls.
public sealed class FuzzyQuery
{
    internal readonly int[] Runes;

    /// The same query as bytes, or null when it has characters no ASCII text can contain.
    internal readonly byte[]? Ascii;

    /// For each ASCII character, the query positions holding it (bit `i` = position `i`).
    /// Null for non-ASCII queries and past 64 characters.
    internal readonly ulong[]? PositionMasks;

    public FuzzyQuery(string query)
    {
        var runes = new List<int>(query.Length);
        foreach (var rune in query.EnumerateRunes())
        {
            if (!Rune.IsWhiteSpace(rune))
                runes.Add(FuzzySearch.Lowercase(rune).Value);
        }
        Runes = [.. runes];

        if (!Array.TrueForAll(Runes, r => r < 0x80)) return;
        Ascii = Array.ConvertAll(Runes, r => (byte)r);
        if (Ascii.Length > 64) return;
        PositionMasks = new ulong[128];
        for (int i = 0; i < Ascii.Length; i++)
            PositionMasks[Ascii[i]] |= 1UL << i;
    }
}

/// A text prepared once (lowercased, per-position boundary bonuses) so repeated searches over the
/// same history only pay for the alignment itself.
public sealed class FuzzyCandidate
{
    public string Text { get; }

    /// Plain ASCII, i.e. nearly every transcript: one byte per character.
    internal readonly byte[]? Ascii;

    /// Everything else: one Unicode scalar per character. Null for ASCII texts.
    internal readonly int[]? Runes;

    internal readonly byte[] Bonus;

    public FuzzyCandidate(string text)
    {
        Text = text;
        // Text with a carriage return takes the Unicode path in every Yap port.
        if (System.Text.Ascii.IsValid(text) && !text.Contains('\r'))
        {
            Ascii = new byte[text.Length];
            Bonus = new byte[text.Length];
            Rune? previous = null;
            for (int i = 0; i < text.Length; i++)
            {
                var current = new Rune(text[i]);
                Ascii[i] = (byte)char.ToLowerInvariant(text[i]);
                Bonus[i] = FuzzySearch.BoundaryBonus(previous, current);
                previous = current;
            }
            return;
        }

        var runes = new List<int>(text.Length);
        var bonus = new List<byte>(text.Length);
        Rune? before = null;
        foreach (var rune in text.EnumerateRunes())
        {
            runes.Add(FuzzySearch.Lowercase(rune).Value);
            bonus.Add(FuzzySearch.BoundaryBonus(before, rune));
            before = rune;
        }
        Runes = [.. runes];
        Bonus = [.. bonus];
    }
}

/// fzf-style fuzzy matcher for history search, ported from `Sources/YapCore/FuzzySearch.swift` and
/// `crates/yap-core/src/fuzzy_search.rs`. Keep the three in step so a query finds the same
/// transcripts on every platform.
///
/// The query's characters must appear in order (case-insensitive, whitespace in the query ignored).
/// The best alignment is chosen with Smith–Waterman-style scoring that rewards word-boundary and
/// consecutive matches and penalises gaps, and weak, scattered alignments are rejected so long
/// transcripts don't match every short query.
public static class FuzzySearch
{
    public const int ScoreMatch = 16;
    public const int GapStart = -3;
    public const int GapExtension = -1;
    public const int BonusConsecutive = 4;
    public const int FirstCharMultiplier = 2;

    /// Fraction of the ideal score a match must reach. Typos and skipped letters inside a word
    /// ("fuzy", "gh pr" → "GitHub PR") stay above it; letters scattered across a transcript don't.
    public const double DefaultMinScoreRatio = 0.6;

    /// A match may span at most `query length * factor + 3` characters.
    public const int DefaultMaxSpanFactor = 3;

    private const byte BonusWhitespaceBoundary = 10;
    private const byte BonusDelimiterBoundary = 9;
    private const byte BonusOtherBoundary = 8;
    private const byte BonusCamel = 7;

    private const int Impossible = int.MinValue / 4;

    public static FuzzyMatch? Match(string query, string text) =>
        Match(new FuzzyQuery(query), new FuzzyCandidate(text));

    public static FuzzyMatch? Match(
        FuzzyQuery query,
        FuzzyCandidate candidate,
        double minScoreRatio = DefaultMinScoreRatio,
        int maxSpanFactor = DefaultMaxSpanFactor)
    {
        int m = query.Runes.Length;
        if (m == 0 || candidate.Bonus.Length < m) return null;

        var limits = new Limits(m, minScoreRatio, maxSpanFactor);
        Alignment? best = null;
        if (candidate.Ascii is { } ascii)
        {
            if (query.Ascii is null) return null;
            MatchAscii(query, ascii, candidate.Bonus, limits, ref best);
        }
        else
        {
            AlignWhole<int>(query.Runes, candidate.Runes, candidate.Bonus, ref best);
        }

        if (best is not { } found) return null;
        // Matched characters must stay local: a query can't be assembled from letters spread
        // across a paragraph.
        int span = found.Ranges[^1].End - found.Ranges[0].Start;
        if (found.Score < limits.MinScore || span > limits.MaxSpan) return null;
        return new FuzzyMatch(found.Score, ToUtf16(found.Ranges, candidate.Runes));
    }

    /// Whether a query can match an entry's `HH:MM` time: only digits and colons, and not empty.
    public static bool IsTimeQuery(string query)
    {
        foreach (char c in query)
        {
            if (!char.IsAsciiDigit(c) && c != ':') return false;
        }
        return query.Length > 0;
    }

    /// Lowercases to exactly one scalar so offsets stay aligned with the original text, even for
    /// "İ", whose full lowercase is two.
    internal static Rune Lowercase(Rune rune) =>
        rune.Value == 0x130 ? new Rune('i') : Rune.ToLowerInvariant(rune);

    internal static byte BoundaryBonus(Rune? before, Rune current)
    {
        if (before is not { } previous || Rune.IsWhiteSpace(previous)) return BonusWhitespaceBoundary;
        if (previous.Value is '/' or ',' or ':' or ';' or '|' or '-' or '_' or '.' or '\\')
            return BonusDelimiterBoundary;
        if (!IsWordCharacter(previous) && IsWordCharacter(current)) return BonusOtherBoundary;
        if (Rune.IsLower(previous) && Rune.IsUpper(current)) return BonusCamel;
        if (!Rune.IsNumber(previous) && Rune.IsNumber(current)) return BonusCamel;
        return 0;
    }

    /// Combining marks count too: in scripts such as Devanagari they sit inside words.
    private static bool IsWordCharacter(Rune rune) =>
        Rune.IsLetter(rune) || Rune.IsNumber(rune) || Rune.GetUnicodeCategory(rune)
            is System.Globalization.UnicodeCategory.SpacingCombiningMark
            or System.Globalization.UnicodeCategory.NonSpacingMark;

    /// Best score a query of length `m` can reach: every character matched in a row from a word start.
    internal static int IdealScore(int m) =>
        ScoreMatch * m + BonusWhitespaceBoundary * FirstCharMultiplier + BonusWhitespaceBoundary * (m - 1);

    /// Acceptance thresholds for a query, plus the widest span that could still reach the minimum score.
    private readonly struct Limits
    {
        public readonly int MinScore;
        public readonly int MaxSpan;
        public readonly int WidestScoringSpan;

        public Limits(int m, double ratio, int factor)
        {
            int ideal = IdealScore(m);
            MinScore = (int)Math.Ceiling(ideal * ratio);
            MaxSpan = m * factor + 3;
            // Every skipped character costs at least `GapExtension` (-1) from the ideal score.
            WidestScoringSpan = m + Math.Max(0, ideal - MinScore);
        }
    }

    /// Ranges are in characters of the candidate: bytes for ASCII texts, scalars otherwise.
    private readonly record struct Alignment(int Score, List<FuzzyRange> Ranges);

    private static FuzzyRange[] ToUtf16(List<FuzzyRange> ranges, int[]? runes)
    {
        if (runes is null) return [.. ranges];

        var result = new FuzzyRange[ranges.Count];
        int position = 0, utf16 = 0;
        // Lowercasing never moves a scalar in or out of the BMP, so its width is the original's.
        int OffsetAt(int target)
        {
            for (; position < target; position++)
                utf16 += runes[position] > 0xFFFF ? 2 : 1;
            return utf16;
        }
        for (int i = 0; i < result.Length; i++)
        {
            int start = OffsetAt(ranges[i].Start);
            result[i] = new FuzzyRange(start, OffsetAt(ranges[i].End) - start);
        }
        return result;
    }

    /// Finds, in one pass, the stretches of text close-knit enough to reach the minimum score and
    /// aligns only those. Most transcripts have none.
    private static void MatchAscii(
        FuzzyQuery prepared, byte[] text, byte[] bonus, in Limits limits, ref Alignment? best)
    {
        byte[] query = prepared.Ascii!;
        int m = query.Length;
        if (!TryFindSubsequence<byte>(query, text, out int first)) return;

        if (m == 1)
        {
            // The first occurrence with the highest boundary bonus wins.
            int position = first;
            for (int index = first + 1; index < text.Length && bonus[position] < BonusWhitespaceBoundary; index++)
            {
                if (text[index] == query[0] && bonus[index] > bonus[position])
                    position = index;
            }
            best = new Alignment(
                ScoreMatch + bonus[position] * FirstCharMultiplier,
                [new FuzzyRange(position, 1)]);
            return;
        }
        if (prepared.PositionMasks is not { } masks)
        {
            AlignWhole<byte>(query, text, bonus, ref best);
            return;
        }

        // starts[i]: latest start of an in-order match of query[0..=i] seen so far. At each
        // occurrence of the final character that gives the tightest span ending there.
        Span<int> starts = stackalloc int[m];
        starts.Fill(-1);
        List<(int Start, int End)>? regions = null;
        bool isLocal = false;
        for (int j = first; j < text.Length; j++)
        {
            // Highest position first, so one character can't fill two query positions.
            for (ulong pending = masks[text[j]]; pending != 0;)
            {
                int i = BitOperations.Log2(pending);
                pending ^= 1UL << i;
                starts[i] = i == 0 ? j : starts[i - 1];
                if (i != m - 1 || starts[i] < 0) continue;

                int span = j + 1 - starts[i];
                if (span > limits.WidestScoringSpan) continue;
                isLocal |= span <= limits.MaxSpan;
                int lower = Math.Max(first, j + 1 - limits.WidestScoringSpan);
                regions ??= [];
                if (regions.Count > 0 && lower <= regions[^1].End)
                    regions[^1] = (regions[^1].Start, j + 1);
                else
                    regions.Add((lower, j + 1));
            }
        }
        if (!isLocal || regions is null) return;
        foreach (var (start, end) in regions)
            Align<byte>(query, masks, text, bonus, start, end, ref best);
    }

    /// Aligns against the full text: for non-ASCII text and very long queries.
    private static void AlignWhole<T>(
        ReadOnlySpan<T> query, ReadOnlySpan<T> text, ReadOnlySpan<byte> bonus, ref Alignment? best)
        where T : unmanaged, IBinaryInteger<T>
    {
        if (!TryFindSubsequence(query, text, out int first)) return;
        // The alignment can't end after the last occurrence of the final character.
        int last = text.LastIndexOf(query[^1]);
        Align(query, null, text, bonus, first, last + 1, ref best);
    }

    /// Cheaply rejects texts that don't contain the query in order.
    private static bool TryFindSubsequence<T>(ReadOnlySpan<T> query, ReadOnlySpan<T> text, out int first)
        where T : unmanaged, IBinaryInteger<T>
    {
        first = text.IndexOf(query[0]);
        if (first < 0) return false;
        int cursor = first + 1;
        foreach (T c in query[1..])
        {
            int offset = text[cursor..].IndexOf(c);
            if (offset < 0) return false;
            cursor += offset + 1;
        }
        return true;
    }

    /// Alignment state of one query position while scanning the text.
    private struct Row
    {
        /// Most recent cell where this query position matched (-1 if none), and its text position.
        public int Cell;
        public int Position;
        public int Score;

        /// Boundary bonus of the consecutive run that cell belongs to.
        public int Chunk;

        /// Best earlier cell to continue from after a gap, with its score made position-independent.
        public int GapScore;
        public int GapCell;

        public static readonly Row Empty = new()
        {
            Cell = -1,
            Score = Impossible,
            GapScore = Impossible,
            GapCell = -1
        };

        /// Best cell to jump from once the most recent one is also at least one character behind.
        public readonly (int Score, int Cell) GapIncludingLatest()
        {
            int latest = Score - GapExtension * Position;
            return Cell >= 0 && latest >= GapScore ? (latest, Cell) : (GapScore, GapCell);
        }
    }

    /// Smith–Waterman-style alignment of the query within `[start, end)`, replacing `best` if it
    /// scores higher. Only matching (query position, text position) pairs cost anything: gaps are
    /// linear, so a row's best predecessor is a running maximum. `masks`, when given, holds each
    /// text byte's query positions; otherwise characters are compared directly.
    private static void Align<T>(
        ReadOnlySpan<T> query,
        ulong[]? masks,
        ReadOnlySpan<T> text,
        ReadOnlySpan<byte> bonus,
        int start,
        int end,
        ref Alignment? best)
        where T : unmanaged, IBinaryInteger<T>
    {
        int m = query.Length;
        var cells = new List<(int Position, int Previous)>(end - start);
        var rows = new Row[m];
        Array.Fill(rows, Row.Empty);
        int bestScore = best?.Score ?? Impossible;
        int bestCell = -1;

        for (int index = start; index < end; index++)
        {
            // Query positions are visited in descending order, so each row reads its predecessor
            // from before the current character.
            if (masks is not null)
            {
                for (ulong pending = masks[int.CreateTruncating(text[index])]; pending != 0;)
                {
                    int i = BitOperations.Log2(pending);
                    pending ^= 1UL << i;
                    Visit(i, index, bonus[index]);
                }
            }
            else
            {
                for (int i = m - 1; i >= 0; i--)
                {
                    if (query[i] == text[index])
                        Visit(i, index, bonus[index]);
                }
            }
        }
        if (bestCell < 0) return;

        // Walk back from the last matched character, merging neighbours into runs.
        var ranges = new List<FuzzyRange>();
        for (int cell = bestCell; cell >= 0; cell = cells[cell].Previous)
        {
            int position = cells[cell].Position;
            if (ranges.Count > 0 && ranges[^1].Start == position + 1)
                ranges[^1] = new FuzzyRange(position, ranges[^1].Length + 1);
            else
                ranges.Add(new FuzzyRange(position, 1));
        }
        ranges.Reverse();
        best = new Alignment(bestScore, ranges);

        void Visit(int i, int index, int b)
        {
            int k = index - start;
            int score = ScoreMatch + b * FirstCharMultiplier;
            int chunk = b;
            int previous = -1;
            if (i > 0)
            {
                ref readonly Row prior = ref rows[i - 1];
                score = Impossible;
                (int Score, int Cell) gap;
                if (prior.Cell >= 0 && prior.Position == k - 1)
                {
                    // Consecutive characters inherit the bonus of the run's first character.
                    chunk = Math.Max(b, prior.Chunk);
                    score = prior.Score + ScoreMatch + Math.Max(chunk, BonusConsecutive);
                    previous = prior.Cell;
                    gap = (prior.GapScore, prior.GapCell);
                }
                else
                {
                    gap = prior.GapIncludingLatest();
                }
                if (gap.Cell >= 0)
                {
                    int viaGap = gap.Score + GapExtension * (k - 2) + GapStart + ScoreMatch + b;
                    if (viaGap > score)
                    {
                        score = viaGap;
                        chunk = b;
                        previous = gap.Cell;
                    }
                }
                if (previous < 0) return;
            }

            int cell = cells.Count;
            cells.Add((index, previous));
            var (gapScore, gapCell) = rows[i].GapIncludingLatest();
            rows[i] = new Row
            {
                Cell = cell,
                Position = k,
                Score = score,
                Chunk = chunk,
                GapScore = gapScore,
                GapCell = gapCell
            };
            if (i == m - 1 && score > bestScore)
            {
                bestScore = score;
                bestCell = cell;
            }
        }
    }
}
