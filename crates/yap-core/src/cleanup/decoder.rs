//! Hex schema 3 action head, matching the macOS deletion-only policy.
//! https://github.com/anomalyco/hex/blob/main/docs/cleanup-v3-runtime.md
use regex::Regex;
use serde::Deserialize;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Keep,
    Delete,
    Original,
    Cue,
}

type Scores = [f64; 15];
const EMPTY: Scores = [f64::NEG_INFINITY; 15];
const START: &[usize] = &[0, 1, 3, 4, 7, 8, 11];

#[derive(Deserialize)]
pub(super) struct Decoder {
    action_crf: Weights,
    decode: Policy,
}
#[derive(Deserialize)]
struct Weights {
    start: Scores,
    end: Scores,
    trans: [Scores; 15],
}
#[derive(Deserialize)]
struct Policy {
    keep_bias: f64,
    min_span_prob: f64,
}

fn successors(state: usize) -> &'static [usize] {
    match state {
        1 | 2 => &[0, 1, 2, 3, 4, 7, 8, 11],
        4 | 5 => &[5, 6],
        8 | 9 => &[9, 10],
        11 | 12 => &[12, 13],
        13 | 14 => &[0, 1, 3, 4, 7, 8, 11, 14],
        _ => START,
    }
}

fn add(a: f64, b: f64) -> f64 {
    if !a.is_finite() {
        return b;
    }
    if !b.is_finite() {
        return a;
    }
    a.max(b) + (-(a - b).abs()).exp().ln_1p()
}

impl Decoder {
    pub(super) fn actions(&self, logits: &[Scores]) -> Vec<Action> {
        let n = logits.len();
        let w = &self.action_crf;
        let edge = |i: usize, a: usize, b: usize| {
            let weight = if i == 0 { w.start[b] } else { w.trans[a][b] };
            weight + logits[i][b]
                - if a == 0 && b != 0 {
                    self.decode.keep_bias
                } else {
                    0.
                }
        };
        // Viterbi path and total forward mass under the same transition constraints.
        let mut forward = vec![EMPTY; n + 1];
        forward[0][0] = 0.;
        let mut best = forward[0];
        let mut back = vec![[0; 15]; n];
        for i in 0..n {
            let mut next = EMPTY;
            for (a, &prev) in best.iter().enumerate().filter(|(_, p)| p.is_finite()) {
                for &b in successors(a) {
                    let step = edge(i, a, b);
                    forward[i + 1][b] = add(forward[i + 1][b], forward[i][a] + step);
                    if prev + step > next[b] {
                        next[b] = prev + step;
                        back[i][b] = a;
                    }
                }
            }
            best = next;
        }
        let mut suffix = vec![EMPTY; n + 1];
        let mut state = 0;
        for a in 0..15 {
            if successors(a).contains(&0) {
                suffix[n][a] = w.end[a];
                if best[a] + w.end[a] > best[state] + w.end[state] {
                    state = a;
                }
            }
        }
        let mut path = vec![0; n];
        for i in (0..n).rev() {
            path[i] = state;
            state = back[i][state];
            for a in 0..15 {
                for &b in successors(a) {
                    suffix[i][a] = add(suffix[i][a], edge(i, a, b) + suffix[i + 1][b]);
                }
            }
        }
        // Require the joint posterior for a whole edit, avoiding partial deletions.
        let mut actions = vec![Action::Keep; n];
        let mut i = 0;
        while i < n {
            if path[i] == 0 {
                i += 1;
                continue;
            }
            let start = i;
            let mut mass = forward[i];
            while i < n && path[i] != 0 {
                let mut next = EMPTY;
                for (a, &prev) in mass.iter().enumerate().filter(|(_, p)| p.is_finite()) {
                    for &b in successors(a) {
                        if b != 0 {
                            next[b] = add(next[b], prev + edge(i, a, b));
                        }
                    }
                }
                mass = next;
                i += 1;
            }
            let joint = (0..15)
                .map(|a| mass[a] + suffix[i][a])
                .fold(f64::NEG_INFINITY, add);
            if joint - suffix[0][0] < self.decode.min_span_prob.ln()
                || (i == n && path[start..i].contains(&13))
            {
                continue;
            }
            for j in start..i {
                actions[j] = match path[j] {
                    3..=10 => Action::Delete,
                    11 | 12 => Action::Original,
                    13 | 14 => Action::Cue,
                    _ => Action::Keep,
                };
            }
        }
        actions
    }
}

fn key(word: &str) -> String {
    word.trim_matches(|c: char| c.is_ascii_punctuation())
        .to_lowercase()
}

static FILLER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:um+|uh+|erm+),?$").unwrap());

// Match CleanupText.modelWords. Keep one explicit cue between numbers for inference.
// Source slices still point into the intact line for lossless fallback.
pub(super) fn model_words(line: &str) -> Vec<&str> {
    static CUE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:no|sorry|actually),?$").unwrap());
    static PAIR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:i mean|make that|no,? wait),?$").unwrap());
    static MARKER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^[ap]\.?m\.?[,.?]?$").unwrap());
    let mut words: Vec<_> = line.split_whitespace().collect();
    let mut skip = vec![false; words.len()];
    for number in 0..words.len() {
        if !words[number].starts_with(char::is_numeric) {
            continue;
        }
        let mut start = number + 1;
        if words.get(start).is_some_and(|w| MARKER.is_match(w)) {
            start += 1;
        }
        let mut i = start;
        let mut first_cue = None;
        while i < words.len() {
            if FILLER.is_match(words[i]) {
                i += 1;
                continue;
            }
            let cue = i;
            if i + 1 < words.len() && PAIR.is_match(&words[i..=i + 1].join(" ")) {
                i += 2;
            } else if CUE.is_match(words[i]) {
                i += 1;
            } else {
                break;
            }
            first_cue.get_or_insert(cue..i);
        }
        let Some(cue) = first_cue else { continue };
        if i < words.len() && words[i].starts_with(char::is_numeric) {
            skip[start..cue.start].fill(true);
            skip[cue.end..i].fill(true);
        }
    }
    let mut flags = skip.into_iter();
    words.retain(|_| !flags.next().unwrap_or(false));
    words
}

// Keep in sync with CleanupText.numericCorrection. Only the model's paired
// original + cue states can override the digit and sentence-boundary guards.
fn numeric_correction(words: &[&str], actions: &[Action], start: usize, end: usize) -> bool {
    static CUE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:no|sorry|i mean|actually|make that|no,? wait),?$").unwrap()
    });
    static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:(?:0?[1-9]|1[0-2])(?::[0-5][0-9])? ?[ap]\.?m\.?|(?:[01]?[0-9]|2[0-3]):[0-5][0-9])[,.?]?$").unwrap()
    });
    static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+,?$").unwrap());
    static REPLACEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+[,.?]?$").unwrap());
    let Some(cue) = (start..end).find(|&i| actions[i] == Action::Cue) else {
        return false;
    };
    if end == words.len()
        || cue == start
        || !actions[start..cue].iter().all(|a| *a == Action::Original)
        || !actions[cue..end].iter().all(|a| *a == Action::Cue)
        || !CUE.is_match(&words[cue..end].join(" ").to_ascii_lowercase())
    {
        return false;
    }
    let original = words[start..cue].join(" ").to_ascii_lowercase();
    let count = COUNT.is_match(&original);
    if !count && !CLOCK.is_match(&original) {
        return false;
    }
    let next = words[end].to_ascii_lowercase();
    (count && REPLACEMENT.is_match(&next))
        || CLOCK.is_match(&next)
        || (actions.get(end + 1) == Some(&Action::Keep)
            && CLOCK.is_match(&words[end..=end + 1].join(" ").to_ascii_lowercase()))
}

pub(super) fn render(line: &str, words: &[&str], actions: &[Action]) -> String {
    if !actions.contains(&Action::Keep) || actions.iter().all(|a| *a == Action::Keep) {
        return line.into();
    }
    let offset = |word: &str| word.as_ptr() as usize - line.as_ptr() as usize;
    let mut result = String::new();
    let mut cursor = 0;
    let mut i = 0;
    'edits: while i < words.len() {
        if actions[i] == Action::Keep {
            i += 1;
            continue;
        }
        let start = i;
        while i < words.len() && actions[i] != Action::Keep {
            i += 1;
        }
        let span = &words[start..i];
        let cue = span.iter().map(|w| key(w)).collect::<Vec<_>>().join(" ");
        if matches!(
            cue.as_str(),
            "i mean" | "sorry" | "actually" | "or rather" | "make that"
        ) {
            continue;
        }
        let mut number = start;
        while number < i && actions[number] == Action::Delete {
            let like = words[number].eq_ignore_ascii_case("like")
                && number > 0
                && words[number - 1].eq_ignore_ascii_case("at");
            if !like && !FILLER.is_match(words[number]) {
                break;
            }
            number += 1;
        }
        if !numeric_correction(words, actions, number, i) {
            for (idx, word) in span.iter().enumerate() {
                let k = key(word);
                if matches!(
                    k.as_str(),
                    "like"
                        | "not"
                        | "never"
                        | "nothing"
                        | "neither"
                        | "nor"
                        | "without"
                        | "none"
                        | "cannot"
                ) || k.ends_with("n't")
                    || k.ends_with("n’t")
                    || word.contains("--")
                    || word.chars().any(|c| {
                        c.is_numeric()
                            || "/@_:=#\\+<>.!?".contains(c)
                            || (!c.is_ascii() && c.is_alphabetic())
                    })
                    || (k == "no" && !(span.len() > 1 && idx + 1 == span.len() && i < words.len()))
                {
                    continue 'edits;
                }
            }
        }
        let left = if start == 0 {
            offset(words[start])
        } else {
            offset(words[start - 1]) + words[start - 1].len()
        };
        result.push_str(&line[cursor..left]);
        if start > 0 && result.ends_with(',') {
            result.pop();
        }
        if i == words.len() {
            cursor = line.len();
            break;
        }
        if start > 0 {
            result.push(' ');
        }
        cursor = offset(words[i]);
        if start == 0
            && words[0].starts_with(char::is_uppercase)
            && words[i].starts_with(char::is_lowercase)
        {
            if let Some(c) = words[i].chars().next() {
                result.extend(c.to_uppercase());
                cursor += c.len_utf8();
            }
        }
    }
    result.push_str(&line[cursor..]);
    result
}
