//! Opt-in hooks for the automated tests in `testing/`: an event log, a WAV file instead of the
//! microphone, and injected faults.
//!
//! Without the `YAP_TEST_*` variables each hook is one atomic load or lock-free check, and it does
//! nothing. No timer, thread or allocation is added to a normal run.

#![cfg_attr(not(windows), allow(dead_code))]

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

const SAMPLE_RATE: u32 = 16_000;

/// Audio delivered before an injected microphone fault hits.
pub const MIC_FAULT_AFTER: Duration = Duration::from_millis(500);

static LOGGING: AtomicBool = AtomicBool::new(false);
static FAULTS: AtomicU32 = AtomicU32::new(0);
static TRACE: Mutex<Trace> = Mutex::new(Trace {
    log: None,
    audio: None,
    released_at: None,
    last_history_id: None,
});

struct Trace {
    log: Option<File>,
    audio: Option<PathBuf>,
    /// When the user ended the latest recording, until its transcript is pasted.
    released_at: Option<Instant>,
    last_history_id: Option<String>,
}

fn trace() -> MutexGuard<'static, Trace> {
    TRACE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn started_at() -> Instant {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    *STARTED.get_or_init(Instant::now)
}

/// Reads the `YAP_TEST_*` variables. Call once, early in `main`.
pub fn init() {
    started_at();
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    if let Some(path) = var("YAP_TEST_EVENT_LOG") {
        match OpenOptions::new().create(true).append(true).open(&path) {
            Ok(file) => {
                trace().log = Some(file);
                LOGGING.store(true, Ordering::Release);
            }
            Err(err) => eprintln!("yap: couldn't open YAP_TEST_EVENT_LOG {path}: {err}"),
        }
    }
    if let Some(path) = var("YAP_TEST_AUDIO_WAV") {
        trace().audio = Some(path.into());
    }
    if let Some(list) = var("YAP_TEST_FAULT") {
        if let Err(err) = set_faults(&list) {
            eprintln!("yap: YAP_TEST_FAULT: {err}");
        }
    }
}

/// Appends one JSON line to the event log. `data` isn't evaluated unless a log is open.
pub fn emit(event: &str, data: impl FnOnce() -> Value) {
    if !LOGGING.load(Ordering::Acquire) {
        return;
    }
    let line = event_line(event, data());
    if let Some(log) = trace().log.as_mut() {
        let _ = log.write_all(line.as_bytes());
    }
}

fn event_line(event: &str, data: Value) -> String {
    let ts_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut line = json!({
        "ts_ms": ts_ms,
        "mono_ms": millis(started_at().elapsed()),
        "event": event,
        "data": data,
    })
    .to_string();
    line.push('\n');
    line
}

/// Milliseconds, rounded to microseconds.
pub fn millis(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 1e6).round() / 1e3
}

/// Marks the moment the user ended a recording, where release-to-paste latency starts.
pub fn mark_released() {
    if LOGGING.load(Ordering::Acquire) {
        let mut trace = trace();
        trace.released_at = Some(Instant::now());
        trace.last_history_id = None;
    }
}

pub fn history_saved(id: &str, text: &str) {
    if LOGGING.load(Ordering::Acquire) {
        trace().last_history_id = Some(id.to_string());
        emit("history_saved", || json!({ "history_id": id, "text": text }));
    }
}

/// Reports a finished paste that the focused app read at `fetched_at`.
pub fn paste_done(
    raw: &str,
    pasted: &str,
    smart_context: bool,
    before: Option<&str>,
    after: Option<&str>,
    fetched_at: Instant,
) {
    if !LOGGING.load(Ordering::Acquire) {
        return;
    }
    let (released_at, history_id) = {
        let mut trace = trace();
        // A later "paste last" isn't the end of a recording.
        let released_at = trace.released_at.take();
        let history_id = released_at.and(trace.last_history_id.take());
        (released_at, history_id)
    };
    emit("paste_done", || {
        json!({
            "raw_text": raw,
            "pasted_text": pasted,
            "smart_context": smart_context,
            "context_before": before,
            "context_after": after,
            "release_to_paste_ms":
                released_at.map(|at| millis(fetched_at.saturating_duration_since(at))),
            "history_id": history_id,
        })
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Fault {
    MicDisconnect = 1,
    MicStall = 1 << 1,
    PermissionDenied = 1 << 2,
    ClipboardBusy = 1 << 3,
    ModelCorrupt = 1 << 4,
    PasteUnavailable = 1 << 5,
}

impl Fault {
    const ALL: [Self; 6] = [
        Self::MicDisconnect,
        Self::MicStall,
        Self::PermissionDenied,
        Self::ClipboardBusy,
        Self::ModelCorrupt,
        Self::PasteUnavailable,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::MicDisconnect => "mic_disconnect",
            Self::MicStall => "mic_stall",
            Self::PermissionDenied => "permission_denied",
            Self::ClipboardBusy => "clipboard_busy",
            Self::ModelCorrupt => "model_corrupt",
            Self::PasteUnavailable => "paste_unavailable",
        }
    }
}

fn parse_faults(list: &str) -> Result<u32, String> {
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty() && *name != "none")
        .try_fold(0, |mask, name| {
            Fault::ALL
                .into_iter()
                .find(|fault| fault.name() == name)
                .map(|fault| mask | fault as u32)
                .ok_or_else(|| format!("unknown fault \"{name}\""))
        })
}

/// Replaces the active faults with a comma-separated list. An empty list clears them.
pub fn set_faults(list: &str) -> Result<(), String> {
    FAULTS.store(parse_faults(list)?, Ordering::Relaxed);
    Ok(())
}

pub fn active_faults() -> Vec<&'static str> {
    let mask = FAULTS.load(Ordering::Relaxed);
    Fault::ALL
        .into_iter()
        .filter(|fault| mask & *fault as u32 != 0)
        .map(Fault::name)
        .collect()
}

/// Whether to fail here. Logs `fault_injected` if so.
#[inline]
pub fn fault(fault: Fault) -> bool {
    if FAULTS.load(Ordering::Relaxed) & fault as u32 == 0 {
        return false;
    }
    emit("fault_injected", || json!({ "fault": fault.name() }));
    true
}

/// The active microphone fault, if any.
pub fn mic_fault() -> Option<Fault> {
    [Fault::MicDisconnect, Fault::MicStall]
        .into_iter()
        .find(|f| fault(*f))
}

pub fn set_audio(path: Option<PathBuf>) {
    trace().audio = path;
}

pub fn audio_source() -> &'static str {
    if trace().audio.is_some() {
        "injected_wav"
    } else {
        "wasapi"
    }
}

/// Samples to use instead of the microphone. `None` in a normal run.
pub fn injected_audio() -> Option<Result<Vec<i16>, String>> {
    let path = trace().audio.clone()?;
    Some(read_wav(&path).map_err(|err| format!("test audio {}: {err}", path.display())))
}

/// How many injected samples a recorder has delivered after `elapsed`.
///
/// Audio arrives in real time, but stopping delivers the rest of the clip at once. A recording then
/// always holds the same samples, however fast the test stops it.
pub fn injected_samples_due(
    elapsed: Duration,
    stopping: bool,
    len: usize,
    mic_fault: Option<Fault>,
) -> usize {
    let at = |d: Duration| (d.as_secs_f64() * f64::from(SAMPLE_RATE)) as usize;
    let end = mic_fault.map_or(len, |_| len.min(at(MIC_FAULT_AFTER)));
    if stopping {
        end
    } else {
        at(elapsed).min(end)
    }
}

/// Reads a 16 kHz mono 16-bit PCM WAV.
fn read_wav(path: &Path) -> Result<Vec<i16>, String> {
    parse_wav(&std::fs::read(path).map_err(|e| e.to_string())?)
}

fn parse_wav(bytes: &[u8]) -> Result<Vec<i16>, String> {
    let u32_at = |i: usize| -> Option<usize> {
        let raw = bytes.get(i..i + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(raw)).ok()
    };
    if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err("not a WAV file".into());
    }
    let mut at = 12;
    let mut supported = false;
    while let (Some(tag), Some(size)) = (bytes.get(at..at + 4), u32_at(at + 4)) {
        let body = at + 8;
        let end = body.saturating_add(size).min(bytes.len());
        match tag {
            b"fmt " => {
                // PCM, 1 channel, 16 kHz, 32000 bytes per second, 2 bytes per frame, 16 bits.
                supported = bytes.get(body..body + 16)
                    == Some(&[1, 0, 1, 0, 0x80, 0x3e, 0, 0, 0, 0x7d, 0, 0, 2, 0, 16, 0]);
            }
            b"data" if supported => {
                return Ok(yap_core::audio_utils::pcm_le_bytes_to_i16(&bytes[body..end]));
            }
            b"data" => break,
            _ => {}
        }
        at = end + (size & 1);
    }
    Err("expected 16 kHz mono 16-bit PCM".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use yap_core::audio_utils::{encode_ima_adpcm_wav, encode_wav};

    #[test]
    fn events_are_single_json_lines() {
        let line = event_line("paste_done", json!({ "raw_text": "a\nb" }));
        assert_eq!(line.matches('\n').count(), 1);
        let value: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(value["event"], "paste_done");
        assert_eq!(value["data"]["raw_text"], "a\nb");
        assert!(value["ts_ms"].as_u64().unwrap() > 1_600_000_000_000);
        assert!(value["mono_ms"].is_number());
    }

    #[test]
    fn events_cost_nothing_without_a_log() {
        emit("app_ready", || panic!("must not be evaluated"));
        assert!(injected_audio().is_none());
        assert_eq!(audio_source(), "wasapi");
    }

    #[test]
    fn faults_parse() {
        assert_eq!(parse_faults("").unwrap(), 0);
        assert_eq!(parse_faults("none").unwrap(), 0);
        assert_eq!(
            parse_faults("mic_stall, clipboard_busy").unwrap(),
            Fault::MicStall as u32 | Fault::ClipboardBusy as u32
        );
        for fault in Fault::ALL {
            assert_eq!(parse_faults(fault.name()).unwrap(), fault as u32);
        }
        assert!(parse_faults("mic_stal").is_err(), "a typo must not pass as no fault");
    }

    #[test]
    fn a_recording_holds_the_whole_clip_however_fast_it_stops() {
        let due = injected_samples_due;
        let ms = Duration::from_millis;
        assert_eq!(due(ms(100), false, 40_000, None), 1_600);
        assert_eq!(due(ms(9_000), false, 40_000, None), 40_000);
        assert_eq!(due(ms(1), true, 40_000, None), 40_000);
        for fault in [Fault::MicDisconnect, Fault::MicStall] {
            assert_eq!(due(ms(9_000), false, 40_000, Some(fault)), 8_000);
            assert_eq!(due(ms(1), true, 40_000, Some(fault)), 8_000);
            assert_eq!(due(ms(1), true, 100, Some(fault)), 100);
        }
    }

    #[test]
    fn only_the_capture_format_is_accepted() {
        let samples: Vec<i16> = (0..1_000).map(|i| i * 7).collect();
        assert_eq!(parse_wav(&encode_wav(&samples, 16_000)).unwrap(), samples);

        let mut tagged = encode_wav(&samples, 16_000);
        tagged.splice(36..36, *b"LIST\x03\x00\x00\x00abc\x00");
        assert_eq!(parse_wav(&tagged).unwrap(), samples);

        for bytes in [
            encode_wav(&samples, 48_000),
            encode_ima_adpcm_wav(&samples, 16_000),
            b"RIFF\0\0\0\0WAVEdata\xff\xff\xff\xff".to_vec(),
            b"nope".to_vec(),
        ] {
            assert!(parse_wav(&bytes).is_err());
        }
    }
}
