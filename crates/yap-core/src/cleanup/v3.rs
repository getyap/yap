// Ported from anomalyco/hex (MIT License): https://github.com/anomalyco/hex
//! Schema-3 decoder shared by live cleanup and tests.
use super::atoms::Atoms;
use super::config::{Asr, Config, WIDTHS};
use super::{crf, render, safety};
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Action {
    Keep,
    DeleteFiller,
    DeleteOpener,
    DeleteRestart,
    DeleteCorrection,
}

impl Action {
    pub(super) fn is_delete(self) -> bool {
        self != Self::Keep
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct ProtectedTerms(HashSet<String>);

impl ProtectedTerms {
    pub(super) fn contains(&self, word: &str) -> bool {
        self.0.contains(&bare_term(word))
    }

    #[allow(dead_code)]
    pub(super) fn new<'a>(terms: impl IntoIterator<Item = &'a str>) -> Self {
        Self(
            terms
                .into_iter()
                .flat_map(str::split_whitespace)
                .map(bare_term)
                .filter(|word| word.chars().count() >= 2)
                .collect(),
        )
    }
}

fn bare_term(word: &str) -> String {
    let lowered = word.to_lowercase();
    lowered
        .trim_start_matches(|ch: char| !(is_word_character(ch) || ch == '$' || ch == '#'))
        .trim_end_matches(|ch: char| !(is_word_character(ch) || ch == '%'))
        .to_owned()
}

fn is_word_character(ch: char) -> bool {
    ch.is_alphabetic() || ch.is_numeric() || ch == '_'
}

#[derive(Clone, Debug)]
pub(super) struct Logits {
    pub action: [f32; 15],
    pub left: [f32; 64],
    pub right: [f32; 64],
    pub case: [f32; 4],
    pub span: [f32; 11],
}

impl Default for Logits {
    fn default() -> Self {
        Self {
            action: [0.; 15],
            left: [0.; 64],
            right: [0.; 64],
            case: [0.; 4],
            span: [0.; 11],
        }
    }
}

impl Logits {
    #[allow(dead_code)]
    pub fn from_heads(heads: &[Vec<f32>], count: usize) -> Result<Vec<Self>, String> {
        if heads.len() != 5
            || heads
                .iter()
                .zip(WIDTHS)
                .any(|(h, w)| h.len() != count * w || h.iter().any(|x| !x.is_finite()))
        {
            return Err("cleanup v3 head dimensions or values are invalid".into());
        }
        fn row<const N: usize>(head: &[f32], i: usize) -> [f32; N] {
            std::array::from_fn(|j| head[i * N + j])
        }
        Ok((0..count)
            .map(|i| Self {
                action: row(&heads[0], i),
                left: row(&heads[1], i),
                right: row(&heads[2], i),
                case: row(&heads[3], i),
                span: row(&heads[4], i),
            })
            .collect())
    }
}

pub(super) fn decode(
    atoms: &Atoms<'_>,
    logits: &[Logits],
    config: &Config,
    asr: Asr,
    protected: &ProtectedTerms,
) -> Result<(String, Vec<usize>, usize), String> {
    if atoms.items.len() != logits.len() {
        return Err("cleanup v3 atom count mismatch".into());
    }
    let settings = config.decode(asr);
    let mut emissions: Vec<_> = logits.iter().map(|l| l.action).collect();
    if !settings.delete_openers {
        for row in &mut emissions {
            row[1] = f32::NEG_INFINITY;
            row[2] = f32::NEG_INFINITY;
        }
    }
    let mut states = crf::action_crf(&config.action_crf, settings.keep_bias)
        .gated(&emissions, settings.min_span_prob);
    let spans = crf::span_crf().gated_bio(
        &logits.iter().map(|l| l.span).collect::<Vec<_>>(),
        settings.min_span_prob,
    );
    let mut actions: Vec<_> = states.iter().map(|&s| action(s)).collect();
    let paired: Vec<_> = states.iter().map(|s| *s >= 11).collect();
    let cues: Vec<_> = states.iter().map(|s| matches!(*s, 13 | 14)).collect();
    let words: Vec<_> = atoms.items.iter().map(|a| a.core).collect();
    let restored = safety::enforce_with_cues(&words, &mut actions, &paired, &cues, protected);
    for (state, action) in states.iter_mut().zip(&actions) {
        if !action.is_delete() {
            *state = 0;
        }
    }
    Ok((
        render::render(
            atoms,
            logits,
            &actions,
            &spans,
            &config.punct_pair,
            settings,
            asr,
        ),
        states,
        restored,
    ))
}

pub(super) fn action(state: usize) -> Action {
    match state {
        0 => Action::Keep,
        1 | 2 => Action::DeleteOpener,
        3..=6 => Action::DeleteFiller,
        7..=10 => Action::DeleteRestart,
        _ => Action::DeleteCorrection,
    }
}
