//! fzf-style fuzzy matcher for history search, ported from `Sources/YapCore/FuzzySearch.swift`.
//!
//! The query's characters must appear in order (case-insensitive, whitespace in the query
//! ignored). The best alignment is chosen with Smith–Waterman-style scoring that rewards
//! word-boundary and consecutive matches and penalises gaps, and weak, scattered alignments are
//! rejected so long transcripts don't match every short query.
use std::ops::Range;

pub const SCORE_MATCH: i32 = 16;
pub const GAP_START: i32 = -3;
pub const GAP_EXTENSION: i32 = -1;
pub const BONUS_CONSECUTIVE: i32 = 4;
pub const FIRST_CHAR_MULTIPLIER: i32 = 2;
/// Fraction of the ideal score a match must reach. Typos and skipped letters inside a word
/// ("fuzy", "gh pr" → "GitHub PR") stay above it; letters scattered across a transcript don't.
pub const DEFAULT_MIN_SCORE_RATIO: f64 = 0.6;
/// A match may span at most `query length * factor + 3` characters.
pub const DEFAULT_MAX_SPAN_FACTOR: usize = 3;

const BONUS_WHITESPACE_BOUNDARY: u8 = 10;
const BONUS_DELIMITER_BOUNDARY: u8 = 9;
const BONUS_OTHER_BOUNDARY: u8 = 8;
const BONUS_CAMEL: u8 = 7;
const DELIMITERS: &str = "/,:;|-_.\\";

/// A match's score and the matched ranges of the original text, sorted and merged into
/// contiguous runs. All three lists describe the same runs in different units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuzzyMatch {
    pub score: i32,
    /// Offsets in `char`s (Unicode scalar values).
    pub char_ranges: Vec<Range<usize>>,
    /// Offsets in UTF-8 bytes; always valid `str` slice bounds.
    pub byte_ranges: Vec<Range<usize>>,
    /// Offsets in UTF-16 code units, as used by QML, .NET and JavaScript strings.
    pub utf16_ranges: Vec<Range<usize>>,
}

/// A query prepared once (lowercased, whitespace removed) for repeated `match_prepared` calls.
#[derive(Debug, Clone)]
pub struct FuzzyQuery {
    chars: Vec<char>,
    /// The same query as bytes, or `None` when it has characters no ASCII text can contain.
    ascii: Option<Vec<u8>>,
    ascii_chars: u64,
    /// For each byte, the query positions holding it (bit `i` = position `i`). Empty for
    /// non-ASCII queries and past 64 characters.
    position_masks: Vec<u64>,
}

impl FuzzyQuery {
    pub fn new(query: &str) -> Self {
        let chars: Vec<char> = query
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(lowercase)
            .collect();
        let ascii: Option<Vec<u8>> = chars
            .iter()
            .map(|&c| u8::try_from(c).ok().filter(u8::is_ascii))
            .collect();
        let mut position_masks = Vec::new();
        if let Some(ascii) = ascii.as_ref().filter(|q| q.len() <= 64) {
            position_masks = vec![0; 256];
            for (i, &byte) in ascii.iter().enumerate() {
                position_masks[usize::from(byte)] |= 1 << i;
            }
        }
        Self {
            chars,
            ascii_chars: ascii.as_deref().map_or(0, ascii_chars),
            ascii,
            position_masks,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.chars.is_empty()
    }
}

/// A text prepared once (lowercased, per-position boundary bonuses) so repeated searches over the
/// same history only pay for the alignment itself.
#[derive(Debug, Clone)]
pub struct FuzzyCandidate {
    text: Lowered,
    bonus: Vec<u8>,
}

#[derive(Debug, Clone)]
enum Lowered {
    /// Plain ASCII, i.e. nearly every transcript: byte, char and UTF-16 offsets are all equal.
    Ascii { bytes: Vec<u8>, chars: u64 },
    Unicode {
        /// One entry per `char` of the original text.
        chars: Vec<char>,
        /// UTF-8 and UTF-16 length of each original `char`.
        widths: Vec<(u8, u8)>,
    },
}

impl FuzzyCandidate {
    pub fn new(text: &str) -> Self {
        if text.is_ascii() && !text.as_bytes().contains(&b'\r') {
            let mut bytes = Vec::with_capacity(text.len());
            let mut bonus = Vec::with_capacity(text.len());
            let mut previous = b' ';
            let mut chars = 0;
            for byte in text.bytes() {
                bonus.push(ascii_boundary_bonus(previous, byte));
                previous = byte;
                let lowered = byte.to_ascii_lowercase();
                bytes.push(lowered);
                chars |= ascii_bit(lowered);
            }
            return Self {
                text: Lowered::Ascii { bytes, chars },
                bonus,
            };
        }
        let mut previous = None;
        let bonus = text
            .chars()
            .map(|c| boundary_bonus(previous.replace(c), c))
            .collect();
        let text = Lowered::Unicode {
            chars: text.chars().map(lowercase).collect(),
            widths: text
                .chars()
                .map(|c| (c.len_utf8() as u8, c.len_utf16() as u8))
                .collect(),
        };
        Self { text, bonus }
    }

    fn finish(&self, best: Option<Alignment>, limits: &Limits) -> Option<FuzzyMatch> {
        // Matched characters must stay local: a query can't be assembled from letters spread
        // across a paragraph.
        let Alignment { score, ranges } = best?;
        let span = ranges.last()?.end - ranges.first()?.start;
        if score < limits.min_score || span > limits.max_span {
            return None;
        }
        let (byte_ranges, utf16_ranges) = match &self.text {
            Lowered::Ascii { .. } => (ranges.clone(), ranges.clone()),
            Lowered::Unicode { widths, .. } => {
                let (mut position, mut byte, mut utf16) = (0, 0, 0);
                let mut offsets_at = |target: usize| {
                    for &(utf8_width, utf16_width) in &widths[position..target] {
                        byte += usize::from(utf8_width);
                        utf16 += usize::from(utf16_width);
                    }
                    position = target;
                    (byte, utf16)
                };
                ranges
                    .iter()
                    .map(|range| {
                        let (start, end) = (offsets_at(range.start), offsets_at(range.end));
                        (start.0..end.0, start.1..end.1)
                    })
                    .unzip()
            }
        };
        Some(FuzzyMatch {
            score,
            char_ranges: ranges,
            byte_ranges,
            utf16_ranges,
        })
    }
}

/// Matches once. Use [`FuzzyQuery`], [`FuzzyCandidate`] and [`match_prepared`] to search many texts.
pub fn fuzzy_match(query: &str, text: &str) -> Option<FuzzyMatch> {
    match_prepared(&FuzzyQuery::new(query), &FuzzyCandidate::new(text))
}

pub fn match_prepared(query: &FuzzyQuery, candidate: &FuzzyCandidate) -> Option<FuzzyMatch> {
    match_prepared_with(
        query,
        candidate,
        DEFAULT_MIN_SCORE_RATIO,
        DEFAULT_MAX_SPAN_FACTOR,
    )
}

pub fn match_prepared_with(
    query: &FuzzyQuery,
    candidate: &FuzzyCandidate,
    min_score_ratio: f64,
    max_span_factor: usize,
) -> Option<FuzzyMatch> {
    let m = query.chars.len();
    if m == 0 || candidate.bonus.len() < m {
        return None;
    }
    let limits = Limits::new(m, min_score_ratio, max_span_factor);
    let best = match &candidate.text {
        Lowered::Ascii { bytes, chars } => {
            if query.ascii_chars & chars != query.ascii_chars {
                return None;
            }
            match_ascii(
                query.ascii.as_ref()?,
                &query.position_masks,
                bytes,
                &candidate.bonus,
                &limits,
            )
        }
        Lowered::Unicode { chars, .. } => align_whole(&query.chars, chars, &candidate.bonus),
    };
    candidate.finish(best, &limits)
}

fn ascii_chars(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |mask, &byte| mask | ascii_bit(byte))
}

fn ascii_bit(byte: u8) -> u64 {
    // Collisions only trigger the usual alignment for more candidates.
    1u64.wrapping_shl(u32::from(byte))
}

fn ascii_boundary_bonus(previous: u8, current: u8) -> u8 {
    if previous.is_ascii_whitespace() || previous == b'\x0b' {
        BONUS_WHITESPACE_BOUNDARY
    } else if DELIMITERS.as_bytes().contains(&previous) {
        BONUS_DELIMITER_BOUNDARY
    } else if !previous.is_ascii_alphanumeric() && current.is_ascii_alphanumeric() {
        BONUS_OTHER_BOUNDARY
    } else if (previous.is_ascii_lowercase() && current.is_ascii_uppercase())
        || (!previous.is_ascii_digit() && current.is_ascii_digit())
    {
        BONUS_CAMEL
    } else {
        0
    }
}

/// Whether a query can match an entry's `HH:MM` time: only digits and colons, and not empty.
pub fn is_time_query(query: &str) -> bool {
    !query.is_empty() && query.bytes().all(|b| b.is_ascii_digit() || b == b':')
}

/// Lowercases to exactly one `char` so offsets stay aligned with the original text, even for the
/// rare mappings that change length ("İ").
fn lowercase(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn boundary_bonus(previous: Option<char>, current: char) -> u8 {
    let Some(previous) = previous.filter(|c| !c.is_whitespace()) else {
        return BONUS_WHITESPACE_BOUNDARY;
    };
    if DELIMITERS.contains(previous) {
        BONUS_DELIMITER_BOUNDARY
    } else if !previous.is_alphanumeric() && current.is_alphanumeric() {
        BONUS_OTHER_BOUNDARY
    } else if (previous.is_lowercase() && current.is_uppercase())
        || (!previous.is_numeric() && current.is_numeric())
    {
        BONUS_CAMEL
    } else {
        0
    }
}

/// Best score a query of length `m` can reach: every character matched in a row from a word start.
fn ideal_score(m: usize) -> i32 {
    let m = m as i32;
    let boundary = i32::from(BONUS_WHITESPACE_BOUNDARY);
    SCORE_MATCH * m + boundary * FIRST_CHAR_MULTIPLIER + boundary * (m - 1)
}

/// Acceptance thresholds for a query, plus the widest span that could still reach the minimum score.
struct Limits {
    min_score: i32,
    max_span: usize,
    widest_scoring_span: usize,
}

impl Limits {
    fn new(m: usize, ratio: f64, factor: usize) -> Self {
        let ideal = ideal_score(m);
        let min_score = (f64::from(ideal) * ratio).ceil() as i32;
        Self {
            min_score,
            max_span: m * factor + 3,
            // Every skipped character costs at least `GAP_EXTENSION` (-1) from the ideal score.
            widest_scoring_span: m + (ideal - min_score).max(0) as usize,
        }
    }
}

struct Alignment {
    score: i32,
    ranges: Vec<Range<usize>>,
}

/// Calls `visit` with each set bit's index, highest first, so one character can't fill two query
/// positions.
#[inline]
fn for_each_bit_descending(mut mask: u64, mut visit: impl FnMut(usize)) {
    while mask != 0 {
        let i = 63 - mask.leading_zeros() as usize;
        mask ^= 1 << i;
        visit(i);
    }
}

/// Finds, in one pass, the stretches of text close-knit enough to reach the minimum score and
/// aligns only those. Most transcripts have none.
fn match_ascii(
    query: &[u8],
    masks: &[u64],
    text: &[u8],
    bonus: &[u8],
    limits: &Limits,
) -> Option<Alignment> {
    let m = query.len();
    // Cheaply reject texts that don't contain the query in order.
    let first = text.iter().position(|b| *b == query[0])?;
    let mut cursor = first + 1;
    for byte in &query[1..] {
        cursor += text[cursor..].iter().position(|b| b == byte)? + 1;
    }

    if m == 1 {
        // The first occurrence with the highest boundary bonus wins.
        let mut position = first;
        for index in first + 1..text.len() {
            if bonus[position] >= BONUS_WHITESPACE_BOUNDARY {
                break;
            }
            if text[index] == query[0] && bonus[index] > bonus[position] {
                position = index;
            }
        }
        return Some(Alignment {
            score: SCORE_MATCH + i32::from(bonus[position]) * FIRST_CHAR_MULTIPLIER,
            ranges: std::iter::once(position..position + 1).collect(),
        });
    }
    if masks.is_empty() {
        return align_whole(query, text, bonus);
    }

    // starts[i]: latest start of an in-order match of query[0..=i] seen so far. At each occurrence
    // of the final character that gives the tightest span ending there.
    let mut starts: [Option<usize>; 64] = [None; 64];
    let mut regions: Vec<Range<usize>> = Vec::new();
    let mut is_local = false;
    for (j, &byte) in text.iter().enumerate().skip(first) {
        for_each_bit_descending(masks[usize::from(byte)], |i| {
            starts[i] = if i == 0 { Some(j) } else { starts[i - 1] };
            let Some(start) = starts[i].filter(|_| i == m - 1) else {
                return;
            };
            let span = j + 1 - start;
            if span > limits.widest_scoring_span {
                return;
            }
            is_local |= span <= limits.max_span;
            let lower = first.max((j + 1).saturating_sub(limits.widest_scoring_span));
            match regions.last_mut() {
                Some(last) if lower <= last.end => last.end = j + 1,
                _ => regions.push(lower..j + 1),
            }
        });
    }
    if !is_local {
        return None;
    }
    let mut best = None;
    for region in regions {
        align(m, bonus, region, &mut best, |j, visit| {
            for_each_bit_descending(masks[usize::from(text[j])], visit);
        });
    }
    best
}

/// Aligns against the full text by comparing characters directly: for non-ASCII text and very
/// long queries.
fn align_whole<T: PartialEq>(query: &[T], text: &[T], bonus: &[u8]) -> Option<Alignment> {
    let first = text.iter().position(|c| *c == query[0])?;
    let mut cursor = first + 1;
    for c in &query[1..] {
        cursor += text[cursor..].iter().position(|t| t == c)? + 1;
    }
    // The alignment can't end after the last occurrence of the final character.
    let last = text.iter().rposition(|c| Some(c) == query.last())?;
    let mut best = None;
    align(
        query.len(),
        bonus,
        first..last + 1,
        &mut best,
        |j, visit| {
            for i in (0..query.len()).rev() {
                if query[i] == text[j] {
                    visit(i);
                }
            }
        },
    );
    best
}

const IMPOSSIBLE: i32 = i32::MIN / 4;

/// Alignment state of one query position while scanning the text.
#[derive(Clone, Copy)]
struct Row {
    /// Most recent cell where this query position matched, and its text position.
    cell: Option<usize>,
    position: i32,
    score: i32,
    /// Boundary bonus of the consecutive run that cell belongs to.
    chunk: i32,
    /// Best earlier cell to continue from after a gap, with its score made position-independent.
    gap_score: i32,
    gap_cell: Option<usize>,
}

impl Row {
    const EMPTY: Self = Self {
        cell: None,
        position: 0,
        score: IMPOSSIBLE,
        chunk: 0,
        gap_score: IMPOSSIBLE,
        gap_cell: None,
    };

    /// Best cell to jump from once the most recent one is also at least one character behind.
    fn gap_including_latest(&self) -> (i32, Option<usize>) {
        let latest = self.score - GAP_EXTENSION * self.position;
        if self.cell.is_some() && latest >= self.gap_score {
            (latest, self.cell)
        } else {
            (self.gap_score, self.gap_cell)
        }
    }
}

/// Smith–Waterman-style alignment of the query within `range`, replacing `best` if it scores
/// higher. Only matching (query position, text position) pairs cost anything: gaps are linear, so a
/// row's best predecessor is a running maximum. `matches` must visit a text index's query positions
/// in descending order, so each row reads its predecessor from before the current character.
fn align(
    m: usize,
    bonus: &[u8],
    range: Range<usize>,
    best: &mut Option<Alignment>,
    matches: impl Fn(usize, &mut dyn FnMut(usize)),
) {
    // (text position, previous cell)
    let mut cells: Vec<(usize, Option<usize>)> = Vec::with_capacity(range.len());
    let mut rows = vec![Row::EMPTY; m];
    let mut best_score = best.as_ref().map_or(IMPOSSIBLE, |b| b.score);
    let mut best_cell = None;

    for index in range.clone() {
        let k = (index - range.start) as i32;
        let b = i32::from(bonus[index]);
        matches(index, &mut |i| {
            let mut score = SCORE_MATCH + b * FIRST_CHAR_MULTIPLIER;
            let mut chunk = b;
            let mut previous = None;
            if i > 0 {
                let prior = rows[i - 1];
                score = IMPOSSIBLE;
                let (gap_score, gap_cell) = if prior.cell.is_some() && prior.position == k - 1 {
                    // Consecutive characters inherit the bonus of the run's first character.
                    chunk = b.max(prior.chunk);
                    score = prior.score + SCORE_MATCH + chunk.max(BONUS_CONSECUTIVE);
                    previous = prior.cell;
                    (prior.gap_score, prior.gap_cell)
                } else {
                    prior.gap_including_latest()
                };
                if gap_cell.is_some() {
                    let via_gap = gap_score + GAP_EXTENSION * (k - 2) + GAP_START + SCORE_MATCH + b;
                    if via_gap > score {
                        score = via_gap;
                        chunk = b;
                        previous = gap_cell;
                    }
                }
                if previous.is_none() {
                    return;
                }
            }

            let cell = cells.len();
            cells.push((index, previous));
            let (gap_score, gap_cell) = rows[i].gap_including_latest();
            rows[i] = Row {
                cell: Some(cell),
                position: k,
                score,
                chunk,
                gap_score,
                gap_cell,
            };
            if i == m - 1 && score > best_score {
                best_score = score;
                best_cell = Some(cell);
            }
        });
    }
    if best_cell.is_none() {
        return;
    }

    let mut ranges: Vec<Range<usize>> = Vec::new();
    let mut next = best_cell;
    while let Some(cell) = next {
        let (position, previous) = cells[cell];
        match ranges.last_mut() {
            Some(last) if last.start == position + 1 => last.start = position,
            _ => ranges.push(position..position + 1),
        }
        next = previous;
    }
    ranges.reverse();
    *best = Some(Alignment {
        score: best_score,
        ranges,
    });
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    #[test]
    fn ascii_boundaries_match_unicode_scoring() {
        for previous in 0..=127 {
            for current in 0..=127 {
                assert_eq!(
                    ascii_boundary_bonus(previous, current),
                    boundary_bonus(Some(char::from(previous)), char::from(current)),
                    "{previous} followed by {current}"
                );
            }
        }
    }

    fn ranges(query: &str, text: &str) -> Vec<Range<usize>> {
        fuzzy_match(query, text).map_or(vec![], |m| m.char_ranges)
    }

    fn score(query: &str, text: &str) -> i32 {
        fuzzy_match(query, text).unwrap().score
    }

    /// Every unit must select the same text.
    fn assert_aligned(text: &str, found: &FuzzyMatch) -> String {
        let chars: Vec<char> = text.chars().collect();
        let utf16: Vec<u16> = text.encode_utf16().collect();
        assert_eq!(found.char_ranges.len(), found.byte_ranges.len());
        assert_eq!(found.char_ranges.len(), found.utf16_ranges.len());
        for pair in found.char_ranges.windows(2) {
            assert!(pair[0].end < pair[1].start, "sorted and merged: {pair:?}");
        }
        let mut selected = Vec::new();
        for i in 0..found.char_ranges.len() {
            let by_char: String = chars[found.char_ranges[i].clone()].iter().collect();
            assert_eq!(by_char, text[found.byte_ranges[i].clone()]);
            let by_utf16 = String::from_utf16(&utf16[found.utf16_ranges[i].clone()]).unwrap();
            assert_eq!(by_char, by_utf16);
            selected.push(by_char);
        }
        selected.join("|")
    }

    // The same cases as `Tests/YapTests/main.swift`, so both ports stay in step.
    #[test]
    fn matches_like_the_macos_app() {
        assert_eq!(ranges("prox", "The proxy selects this account"), [4..8]);
        assert_eq!(ranges("PROX", "the proxy"), [4..8]);
        assert_eq!(
            ranges("gh pr", "Open the GitHub PR now"),
            [9..10, 12..13, 16..18]
        );
        assert!(fuzzy_match("xyz", "proxy").is_none());
        assert!(fuzzy_match("", "anything").is_none());
        assert!(fuzzy_match(" \t", "anything").is_none());
        assert!(fuzzy_match("a", "").is_none());
        assert!(fuzzy_match("hello", "hel").is_none());
        assert_eq!(ranges("run", "a brunch and run"), [13..16]);
        assert_eq!(
            ranges("shorcut", "set the shortcut for it"),
            [8..12, 13..16]
        );
        assert!(score("proxy", "proxy server") > score("proxy", "pr ox y server"));
        assert_eq!(ranges("caf", "👍 Café"), [2..5]);
        assert!(fuzzy_match("é", "cafe").is_none());
    }

    #[test]
    fn scores_use_the_shared_constants() {
        // Start of text: 16 + 10*2, then 16 + the run's inherited bonus of 10 each.
        assert_eq!(score("proxy", "proxy"), 36 + 4 * 26);
        assert_eq!(score("proxy", "proxy"), ideal_score(5));
        // One-character queries take the best boundary.
        assert_eq!(score("b", "ab b"), 16 + 10 * 2);
        assert_eq!(ranges("b", "ab b"), [3..4]);
        assert_eq!(score("b", "a/b"), 16 + 9 * 2);
        assert_eq!(score("b", "a(b"), 16 + 8 * 2);
        assert_eq!(score("b", "aB"), 16 + 7 * 2);
        assert_eq!(score("4", "mp4"), 16 + 7 * 2);
        // Skipping one character: gap start only.
        assert_eq!(
            match_prepared_with(&FuzzyQuery::new("ac"), &FuzzyCandidate::new("abc"), 0.0, 3)
                .unwrap()
                .score,
            36 - 3 + 16
        );
        // Skipping three: start plus two extensions.
        assert_eq!(
            match_prepared_with(
                &FuzzyQuery::new("ac"),
                &FuzzyCandidate::new("axyzc"),
                0.0,
                3
            )
            .unwrap()
            .score,
            36 - 3 - 2 + 16
        );
    }

    #[test]
    fn boundary_bonuses_follow_the_previous_character() {
        assert_eq!(boundary_bonus(None, 'a'), 10);
        assert_eq!(boundary_bonus(Some('\n'), 'a'), 10);
        for delimiter in DELIMITERS.chars() {
            assert_eq!(boundary_bonus(Some(delimiter), 'a'), 9, "{delimiter}");
        }
        assert_eq!(boundary_bonus(Some('('), 'a'), 8);
        assert_eq!(boundary_bonus(Some('('), ')'), 0);
        assert_eq!(boundary_bonus(Some('a'), 'B'), 7);
        assert_eq!(boundary_bonus(Some('é'), 'É'), 7);
        assert_eq!(boundary_bonus(Some('a'), '1'), 7);
        assert_eq!(boundary_bonus(Some('1'), '2'), 0);
        assert_eq!(boundary_bonus(Some('A'), 'b'), 0);
        assert_eq!(ranges("hp", "the shop HudPanel"), [9..10, 12..13]);
    }

    #[test]
    fn weak_and_scattered_matches_are_rejected() {
        let long = "Please check the overview of the deployment process and then report back on the results tomorrow";
        assert!(fuzzy_match("prox", long).is_none());
        assert_eq!(ranges("deploy", long), [33..39]);
        assert!(
            fuzzy_match("release", "r xxxx e xxxx l xxxx e xxxx a xxxx s xxxx e").is_none(),
            "letters spread across many words"
        );
        // The span limit is m * 3 + 3 = 9 for two characters, whatever the score.
        let query = FuzzyQuery::new("ab");
        let matches = |text: &str| {
            match_prepared_with(
                &query,
                &FuzzyCandidate::new(text),
                0.0,
                DEFAULT_MAX_SPAN_FACTOR,
            )
            .is_some()
        };
        assert!(matches("a1234567b"));
        assert!(!matches("a12345678b"));
        assert!(!matches("a12345678b é"), "same limit off the ASCII path");
        // Mid-word letters with a gap stay under 60% of the ideal score.
        assert!(fuzzy_match("oe", "xxoxxxexx").is_none());
        // Like on macOS, one or two letters only match from a word start, so short queries stay
        // useful. In scripts without spaces that means the start of the text.
        assert!(fuzzy_match("ox", "boxer").is_none());
        assert!(fuzzy_match("会議", "明日の会議は何時").is_none());
        assert!(fuzzy_match("明日", "明日の会議は何時").is_some());
    }

    #[test]
    fn ranges_line_up_in_every_unit() {
        for (query, text, expected) in [
            ("time", "👍 café time", "time"),
            ("café", "un CAFÉ noir", "CAFÉ"),
            ("caf", "👨‍👩‍👧 👍🏽 Café", "Caf"),
            ("会議は", "明日の会議は何時", "会議は"),
            ("👍", "ok 👍 done", "👍"),
            ("istanbul", "Trip to İstanbul", "İstanbul"),
            ("b", "a\r\nb", "b"),
            ("gh pr", "é GitHub PR", "G|H|PR"),
            ("नमस्ते", "अरे नमस्ते दोस्त", "नमस्ते"),
        ] {
            let found = fuzzy_match(query, text).unwrap_or_else(|| panic!("{query} in {text}"));
            assert_eq!(assert_aligned(text, &found).replace("Hub", ""), expected);
        }
        let found = fuzzy_match("time", "👍 café time").unwrap();
        assert_eq!(found.char_ranges, [7..11]);
        assert_eq!(found.byte_ranges, [11..15]);
        assert_eq!(found.utf16_ranges, [8..12]);
    }

    /// Small deterministic generator, so a failure is reproducible.
    fn random(seed: &mut u64, below: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % below as u64) as usize
    }

    #[test]
    fn ascii_and_unicode_paths_agree() {
        // A trailing "é" forces the char path without being able to take part in a match.
        let alphabet: Vec<char> = "aabcdeAB  .-/x1".chars().collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15;
        let mut matched = 0;
        for _ in 0..20_000 {
            let mut string = |max: usize| -> String {
                let length = 1 + random(&mut seed, max);
                (0..length)
                    .map(|_| alphabet[random(&mut seed, alphabet.len())])
                    .collect()
            };
            let (query, text) = (string(7), string(60));
            let ascii = fuzzy_match(&query, &text);
            assert_eq!(
                ascii,
                fuzzy_match(&query, &format!("{text}é")),
                "{query:?} in {text:?}"
            );
            matched += usize::from(ascii.is_some());
        }
        assert!(matched > 1_000, "{matched} matched");
    }

    #[test]
    fn queries_past_64_characters_still_match() {
        let text = "the quick brown fox jumps over the lazy dog and then keeps on running through the forest";
        let found = fuzzy_match(text, text).unwrap();
        let letters = text.chars().filter(|c| !c.is_whitespace()).count();
        assert!(letters > 64);
        assert_eq!(
            found.char_ranges.iter().map(Range::len).sum::<usize>(),
            letters
        );
    }

    #[test]
    fn time_queries_are_digits_and_colons() {
        for query in ["1", "09:4", ":", "12:30"] {
            assert!(is_time_query(query), "{query}");
        }
        for query in ["", "12 30", "9am", "١٢", "12:30 "] {
            assert!(!is_time_query(query), "{query}");
        }
    }
}
