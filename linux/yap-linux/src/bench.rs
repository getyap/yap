//! `yap --bench-components`: times parts of Yap by themselves. Says nothing about the whole app,
//! which `testing/runners/linux_runner.py bench` measures from the outside.

use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::json;
use yap_core::audio_utils::encode_ima_adpcm_wav;
use yap_core::fuzzy_search::{self, FuzzyCandidate, FuzzyQuery};
use yap_core::history::HistoryStore;
use yap_core::hud_render::{HudModel, HudRenderCache};

use crate::backend::shortcut;
use crate::config;

const ENTRIES: usize = 1500;
const WORDS: [&str; 16] = [
    "deploy", "the", "backup", "before", "meeting", "Wednesday", "review", "latency", "and",
    "history", "window", "shortcut", "budget", "please", "transcript", "release",
];

/// Text that is the same in every run.
fn sentence(seed: usize) -> String {
    let words = (0..14).map(|i| WORDS[(seed * 7 + i * i * 3 + seed / 16) % WORDS.len()]);
    words.collect::<Vec<_>>().join(" ")
}

/// Deleted when dropped.
struct Folder(PathBuf);

impl Folder {
    fn with_history() -> Result<Self> {
        let folder = Self(std::env::temp_dir().join(format!("yap-bench-{}", std::process::id())));
        std::fs::create_dir(&folder.0).with_context(|| folder.0.display().to_string())?;
        for i in 0..ENTRIES {
            let (day, hour, minute, second) = (i / 50 % 28 + 1, i / 3600 % 24, i / 60 % 60, i % 60);
            let id = format!("2026-{:02}-{day:02}_{hour:02}-{minute:02}-{second:02}", i / 1400 + 1);
            std::fs::write(folder.0.join(format!("{id}.txt")), sentence(i))?;
            std::fs::write(folder.0.join(format!("{id}.wav")), b"RIFF")?;
        }
        Ok(folder)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Median time of `work`, run once beforehand to warm up.
fn median<T>(runs: usize, mut work: impl FnMut() -> T) -> Duration {
    black_box(work());
    let mut times: Vec<Duration> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            black_box(work());
            started.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[runs / 2]
}

fn measure() -> Result<serde_json::Value> {
    let ms = |time: Duration| time.as_secs_f64() * 1e3;
    let us = |time: Duration| time.as_secs_f64() * 1e6;

    let history = Folder::with_history()?;
    let entries = HistoryStore::list_in(&history.0);
    let list = median(25, || HistoryStore::list_in(&history.0));
    let latest = median(50, || HistoryStore::latest_in(&history.0));

    // The first search prepares every transcript. Later ones, such as the next letter, reuse that.
    let prepare = || -> Vec<_> { entries.iter().map(|e| FuzzyCandidate::new(&e.text)).collect() };
    let preparing = median(10, prepare);
    let candidates = prepare();
    let search = median(50, || {
        let query = FuzzyQuery::new("wednsday relese");
        candidates
            .iter()
            .filter(|&candidate| fuzzy_search::match_prepared(&query, candidate).is_some())
            .count()
    });

    let mut hud = HudModel::new();
    let mut cache = HudRenderCache::default();
    hud.show_recording(true);
    let mut frame = 0u32;
    let render = median(500, || {
        frame += 1;
        hud.set_level((frame % 10) as f32 / 10.0);
        hud.tick(1.0 / 60.0);
        hud.render_cached(1.0, &mut cache).pixels_bgra.len()
    });

    let ten_seconds: Vec<i16> = (0..HistoryStore::SAMPLE_RATE * 10)
        .map(|i| ((f64::from(i) * 0.15).sin() * 8_000.0) as i16)
        .collect();
    let storage = encode_ima_adpcm_wav(&ten_seconds, HistoryStore::SAMPLE_RATE).len();

    Ok(json!({
        "version": config::VERSION,
        "history_entries": entries.len(),
        "history_list_ms": ms(list),
        "history_latest_ms": ms(latest),
        "fuzzy_search_1500_ms": ms(search),
        "fuzzy_prepare_1500_ms": ms(preparing),
        "shortcut_engine_us": us(shortcut::time_signals(200_000)),
        "hud_render_us": us(render),
        "recording_storage_bytes_per_10s": storage,
    }))
}

pub fn run(output: &Path) -> Result<()> {
    let json = serde_json::to_vec_pretty(&measure()?)?;
    std::fs::write(output, json).with_context(|| format!("writing {}", output.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_every_component_and_cleans_up() {
        let results = measure().unwrap();
        assert_eq!(results["history_entries"], ENTRIES);
        for (name, value) in results.as_object().unwrap() {
            if name != "version" {
                assert!(value.as_f64().is_some_and(|v| v > 0.0), "{name}: {value}");
            }
        }
        // Over 3.8 times smaller than the 320 kB of raw audio.
        assert!(results["recording_storage_bytes_per_10s"].as_u64().unwrap() < 84_000);
        let folder = std::env::temp_dir().join(format!("yap-bench-{}", std::process::id()));
        assert!(!folder.exists());
    }
}
