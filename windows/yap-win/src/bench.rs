//! `yap --bench-components <json>`: times single components on generated data.
//!
//! These numbers never stand in for the behaviour of the whole app, which
//! `testing/runners/windows_runner.py` measures separately on the running process.

use std::fs;
use std::hint::black_box;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use yap_core::config::AppConfig;
use yap_core::fuzzy_search::{match_prepared, FuzzyCandidate, FuzzyQuery};
use yap_core::history::HistoryStore;
use yap_core::hud_render::{HudModel, HudRenderCache};
use yap_core::shortcut::ShortcutCore;

const ENTRIES: usize = 1_500;

/// Runs every benchmark and returns the process exit code.
pub fn run(output: Option<&str>) -> i32 {
    let result = output
        .ok_or_else(|| "usage: yap --bench-components <json path>".to_string())
        .and_then(|path| {
            let report = measure().map_err(|err| format!("benchmark data: {err}"))?;
            fs::write(path, format!("{report:#}\n")).map_err(|err| format!("{path}: {err}"))
        });
    match result {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("{err}");
            1
        }
    }
}

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn measure() -> std::io::Result<Value> {
    // Never the user's history.
    let dir = TempDir(std::env::temp_dir().join(format!("yap-bench-{}", std::process::id())));
    let history = dir.0.join("history");
    write_history(&history)?;

    let entries = HistoryStore::list_in(&history);
    assert_eq!(entries.len(), ENTRIES);
    let list = time(20, 1, || HistoryStore::list_in(&history));
    let latest = time(40, 1, || HistoryStore::latest_in(&history));

    let candidates: Vec<_> = entries.iter().map(|e| FuzzyCandidate::new(&e.text)).collect();
    let search = time(40, 1, || {
        let query = FuzzyQuery::new("deploy wensday");
        candidates.iter().filter(|c| match_prepared(&query, c).is_some()).count()
    });

    // Ordinary typing, which every keystroke on the computer goes through.
    let mut shortcuts = ShortcutCore::new(&AppConfig::default());
    let mut key = 0u16;
    let shortcut = time(40, 2_000, || {
        key = (key + 1) % 52;
        shortcuts.handle_key(0x41 + key / 2, key % 2 == 0, Instant::now(), |_| false)
    });

    let mut hud = HudModel::new();
    let mut cache = HudRenderCache::default();
    let mut frame = 0u32;
    hud.show_recording(false);
    let render = time(40, 30, || {
        frame += 1;
        hud.set_level((frame % 20) as f32 / 20.0);
        hud.tick(1.0 / 60.0);
        hud.render_cached(1.5, &mut cache).pixels_bgra[0]
    });

    let clip = HistoryStore::save_in("ten seconds", &speech_like(160_000), &dir.0.join("clip"))?;
    let bytes = fs::metadata(&clip.audio_path)?.len();

    Ok(json!({
        "scope": "components",
        "platform": std::env::consts::OS,
        "version": env!("CARGO_PKG_VERSION"),
        "components": {
            "history_list_ms": list.median * 1e3,
            "history_latest_ms": latest.median * 1e3,
            "fuzzy_search_1500_ms": search.median * 1e3,
            "shortcut_engine_us": shortcut.median * 1e6,
            "hud_render_us": render.median * 1e6,
            "recording_storage_bytes_per_10s": bytes,
        },
        "p95": {
            "history_list_ms": list.p95 * 1e3,
            "history_latest_ms": latest.p95 * 1e3,
            "fuzzy_search_1500_ms": search.p95 * 1e3,
            "shortcut_engine_us": shortcut.p95 * 1e6,
            "hud_render_us": render.p95 * 1e6,
        },
    }))
}

/// Seconds per call.
struct Timing {
    median: f64,
    p95: f64,
}

/// Times `samples` batches of `batch` calls, after one warm-up batch.
fn time<T>(samples: usize, batch: u32, mut work: impl FnMut() -> T) -> Timing {
    let mut run = || -> Duration {
        let started = Instant::now();
        for _ in 0..batch {
            black_box(work());
        }
        started.elapsed()
    };
    run();
    let mut times: Vec<f64> = (0..samples)
        .map(|_| run().as_secs_f64() / f64::from(batch))
        .collect();
    times.sort_by(f64::total_cmp);
    Timing {
        median: times[times.len() / 2],
        p95: times[(times.len() * 95 / 100).min(times.len() - 1)],
    }
}

fn write_history(dir: &Path) -> std::io::Result<()> {
    const TOPICS: [&str; 5] = [
        "Let's meet on Wednesday and go through the release notes.",
        "Do not run --force without 3 backups at 10.30.",
        "And then deploy it to the staging server before lunch.",
        "The invoice for October is still missing a purchase order number.",
        "Remind me to call the landlord about the broken window.",
    ];
    fs::create_dir_all(dir)?;
    for i in 0..ENTRIES {
        let id = format!(
            "2026-{:02}-{:02}_{:02}-{:02}-{:02}",
            1 + i / 28 / 24 % 12,
            1 + i / 24 % 28,
            i % 24,
            i * 7 % 60,
            i * 13 % 60
        );
        let text = format!("Note {i}. {} {}", TOPICS[i % 5], TOPICS[(i / 5) % 5]);
        fs::write(dir.join(format!("{id}.txt")), text)?;
        fs::write(dir.join(format!("{id}.wav")), b"RIFF")?;
    }
    Ok(())
}

/// A tone whose pitch and loudness change like syllables do.
fn speech_like(len: usize) -> Vec<i16> {
    (0..len)
        .map(|i| {
            let t = i as f32 / 16_000.0;
            let syllable = (t * 4.0 * std::f32::consts::PI).sin().abs();
            let pitch = 140.0 + 40.0 * (t * 1.7).sin();
            ((t * pitch * std::f32::consts::TAU).sin() * syllable * 9_000.0) as i16
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_has_every_component() {
        let report = measure().unwrap();
        for name in [
            "history_list_ms",
            "history_latest_ms",
            "fuzzy_search_1500_ms",
            "shortcut_engine_us",
            "hud_render_us",
        ] {
            assert!(report["components"][name].as_f64().unwrap() > 0.0, "{name}");
        }
        // About a quarter of the 320 KB that uncompressed audio would take.
        let bytes = report["components"]["recording_storage_bytes_per_10s"].as_u64().unwrap();
        assert!((60_000..100_000).contains(&bytes), "{bytes}");
    }
}
