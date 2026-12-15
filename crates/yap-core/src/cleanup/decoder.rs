//! Hex schema 3 action head, matching the macOS deletion-only policy.
//! https://github.com/anomalyco/hex/blob/main/docs/cleanup-v3-runtime.md
use serde::Deserialize;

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
    pub(super) fn deletions(&self, logits: &[Scores]) -> Vec<bool> {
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
        let mut remove = vec![false; n];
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
                remove[j] = path[j] >= 3;
            }
        }
        remove
    }
}

fn key(word: &str) -> String {
    word.trim_matches(|c: char| c.is_ascii_punctuation())
        .to_lowercase()
}

pub(super) fn render(line: &str, words: &[&str], remove: &[bool]) -> String {
    if !remove.contains(&true) || !remove.contains(&false) {
        return line.into();
    }
    let offset = |word: &str| word.as_ptr() as usize - line.as_ptr() as usize;
    let mut result = String::new();
    let mut cursor = 0;
    let mut i = 0;
    while i < words.len() {
        if !remove[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < words.len() && remove[i] {
            i += 1;
        }
        let span = &words[start..i];
        let cue = span.iter().map(|w| key(w)).collect::<Vec<_>>().join(" ");
        if start > 0
            && matches!(
                cue.as_str(),
                "i mean" | "sorry" | "actually" | "or rather" | "make that"
            )
        {
            return line.into();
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
                return line.into();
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
