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

static MARKER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[ap]\.?m\.?[,.?]?$").unwrap());
fn spoken_hour(words: &[&str], i: usize) -> Option<usize> {
    if !MARKER.is_match(words.get(i + 1)?) {
        return None;
    }
    [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ]
    .iter()
    .position(|h| h.eq_ignore_ascii_case(words[i]))
    .map(|h| h + 1)
}

static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:today|tomorrow|tonight|monday|tuesday|wednesday|thursday|friday|saturday|sunday)[.?]?$").unwrap()
});

fn value_start(words: &[&str], i: usize) -> bool {
    words
        .get(i)
        .is_some_and(|w| w.starts_with(char::is_numeric) || spoken_hour(words, i).is_some())
}

// Match CleanupText.modelWords. Keep one explicit cue between numbers for inference.
// Source slices still point into the intact line for lossless fallback.
pub(super) fn model_words(line: &str) -> Vec<&str> {
    static CUE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:no|sorry|actually),?$").unwrap());
    static PAIR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^(?:i mean|make that|no,? wait),?$").unwrap());
    let mut words: Vec<_> = line.split_whitespace().collect();
    let mut skip = vec![false; words.len()];
    for number in 0..words.len() {
        if !value_start(&words, number) {
            continue;
        }
        let mut start = number + 1;
        if words.get(start).is_some_and(|w| MARKER.is_match(w)) {
            start += 1;
        }
        // Compare the two times without asking the tagger to delete the day.
        let after_value = start;
        if words.get(start).is_some_and(|w| DAY.is_match(w)) {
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
        if value_start(&words, i) {
            skip[after_value..cue.start].fill(true);
            skip[cue.end..i].fill(true);
        }
    }
    let mut flags = skip.into_iter();
    words.retain(|_| !flags.next().unwrap_or(false));
    words
}

static CUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:no|sorry|i mean|actually|make that|no,? wait),?$").unwrap());
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:(?:0?[1-9]|1[0-2])(?::[0-5][0-9])? ?[ap]\.?m\.?|(?:[01]?[0-9]|2[0-3]):[0-5][0-9])[,.?]?$").unwrap()
});
fn clock(words: &[&str], from: usize, to: usize) -> bool {
    (1..=2).contains(&(to - from))
        && value_start(words, from)
        && if words[from].starts_with(char::is_numeric) {
            CLOCK.is_match(&words[from..to].join(" ").to_ascii_lowercase())
        } else {
            to == from + 2
        }
}

// Mirror CleanupText.schedulingActions. Require two complete times and
// an explicit cue at the end of a scheduling phrase.
pub(super) fn scheduling_actions(words: &[&str], actions: &mut [Action]) {
    let Some(at) = words.iter().rposition(|w| w.eq_ignore_ascii_case("at")) else {
        return;
    };
    if at + 1 >= words.len() || words.len() - at > 9 {
        return;
    }
    let start = at + 1 + usize::from(words[at + 1].eq_ignore_ascii_case("like"));
    let end = words.len() - usize::from(DAY.is_match(words[words.len() - 1]));
    for cue in start + 1..=start + 2 {
        if cue >= end || !clock(words, start, cue) {
            continue;
        }
        for next in end.saturating_sub(2)..end {
            if next <= cue
                || !clock(words, next, end)
                || !CUE.is_match(&words[cue..next].join(" ").to_ascii_lowercase())
            {
                continue;
            }
            actions[at] = Action::Keep;
            actions[at + 1..start].fill(Action::Delete);
            actions[start..cue].fill(Action::Original);
            actions[cue..next].fill(Action::Cue);
            actions[next..].fill(Action::Keep);
            return;
        }
    }
}

enum Repair<'a> {
    Remove,
    RetainDay(&'a str),
}

fn numeric_correction<'a>(
    line: &'a str,
    words: &[&'a str],
    actions: &[Action],
    start: usize,
    end: usize,
) -> Option<Repair<'a>> {
    static COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+,?$").unwrap());
    static REPLACEMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[0-9]+[,.?]?$").unwrap());
    let cue = (start..end).find(|&i| actions[i] == Action::Cue)?;
    if actions.get(end) != Some(&Action::Keep)
        || cue == start
        || !actions[start..cue].iter().all(|a| *a == Action::Original)
        || !actions[cue..end].iter().all(|a| *a == Action::Cue)
        || !CUE.is_match(&words[cue..end].join(" ").to_ascii_lowercase())
    {
        return None;
    }
    let offset = |w: &str| w.as_ptr() as usize - line.as_ptr() as usize;
    let gap = &line[offset(words[cue - 1]) + words[cue - 1].len()..offset(words[cue])];
    let day = gap.split_whitespace().find(|w| DAY.is_match(w));
    let count = day.is_none() && cue == start + 1 && COUNT.is_match(words[start]);
    if !count && !clock(words, start, cue) {
        return None;
    }
    if count && REPLACEMENT.is_match(words[end]) {
        return Some(Repair::Remove);
    }
    let new_end = if actions.get(end + 1) == Some(&Action::Keep) && clock(words, end, end + 2) {
        end + 2
    } else {
        end + 1
    };
    if !clock(words, end, new_end) {
        return None;
    }
    let Some(day) = day else {
        return Some(Repair::Remove);
    };
    if new_end == words.len() {
        return Some(Repair::RetainDay(day));
    }
    (DAY.is_match(words[new_end]) && actions[new_end] == Action::Keep).then_some(Repair::Remove)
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
        let repair = numeric_correction(line, words, actions, number, i);
        if repair.is_none() {
            if span.iter().any(|w| MARKER.is_match(w)) {
                continue;
            }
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
        if let Some(Repair::RetainDay(day)) = repair {
            let last = words[words.len() - 1];
            let end = offset(last) + last.len();
            let mut value = &line[cursor..end];
            if value.ends_with('?')
                || (value.ends_with('.') && !last.to_ascii_lowercase().ends_with(".m."))
            {
                value = &value[..value.len() - 1];
            }
            result.push_str(value);
            result.push(' ');
            result.push_str(day);
            if !day.ends_with(['.', '?']) && last.ends_with(['.', '?']) {
                result.push(if last.ends_with('?') { '?' } else { '.' });
            }
            cursor = end;
            break;
        }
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
