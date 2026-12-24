//! Opt-in hooks for the test suites in `testing/`. Without these variables, every function here is
//! one check of a value read at startup, and nothing is written, allocated or locked:
//! - `YAP_TEST_EVENT_LOG=<file>` appends what Yap does as JSON lines
//! - `YAP_TEST_AUDIO_WAV=<file>` records from a 16 kHz mono s16le WAV file instead of a microphone
//! - `YAP_TEST_FAULT=<name>` makes one thing fail, see [`Fault`]
//!
//! Setting any of them also lets `yap --set-fault`, `yap --test-action` and
//! `yap --start-recording --wav` change the running daemon. Otherwise it refuses, so that other
//! programs can't put words in the user's mouth.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The microphone stops for good after half a second.
    MicDisconnect,
    /// The microphone opens but never delivers anything.
    MicStall,
    /// The microphone can't be opened.
    PermissionDenied,
    /// The clipboard can't be borrowed.
    ClipboardBusy,
    /// On-device models fail to load.
    ModelCorrupt,
    /// No way to press Ctrl+V.
    PasteUnavailable,
}

impl Fault {
    pub const ALL: [Self; 6] = [
        Self::MicDisconnect,
        Self::MicStall,
        Self::PermissionDenied,
        Self::ClipboardBusy,
        Self::ModelCorrupt,
        Self::PasteUnavailable,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MicDisconnect => "mic_disconnect",
            Self::MicStall => "mic_stall",
            Self::PermissionDenied => "permission_denied",
            Self::ClipboardBusy => "clipboard_busy",
            Self::ModelCorrupt => "model_corrupt",
            Self::PasteUnavailable => "paste_unavailable",
        }
    }

    /// `None` for "none" or nothing, which clears the fault.
    pub fn parse(name: &str) -> Result<Option<Self>> {
        if name.is_empty() || name == "none" {
            return Ok(None);
        }
        match Self::ALL.into_iter().find(|fault| fault.as_str() == name) {
            Some(fault) => Ok(Some(fault)),
            None => bail!("unknown fault \"{name}\""),
        }
    }
}

struct Hooks {
    log: Option<Mutex<File>>,
    started: Instant,
    changing: Mutex<Changing>,
}

#[derive(Default)]
struct Changing {
    wav: Option<PathBuf>,
    fault: Option<Fault>,
    released: Option<Instant>,
    paste: Option<Paste>,
}

/// What the last paste did, for the `paste_done` event.
pub struct Paste {
    pub text: String,
    /// Whether the app told what surrounds the caret.
    pub had_context: bool,
    pub landed: Option<Instant>,
}

/// `None` unless this is a test run.
static HOOKS: LazyLock<Option<Hooks>> = LazyLock::new(|| {
    let var = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let (log, wav, fault) = (
        var("YAP_TEST_EVENT_LOG"),
        var("YAP_TEST_AUDIO_WAV"),
        var("YAP_TEST_FAULT"),
    );
    if log.is_none() && wav.is_none() && fault.is_none() {
        return None;
    }
    let log = log.and_then(|path| {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .inspect_err(|e| eprintln!("yap: can't open the test event log: {e}"))
            .ok()
            .map(Mutex::new)
    });
    let fault = fault.and_then(|name| {
        Fault::parse(&name.to_string_lossy())
            .inspect_err(|e| eprintln!("yap: {e}"))
            .ok()
            .flatten()
    });
    Some(Hooks {
        log,
        started: Instant::now(),
        changing: Mutex::new(Changing {
            wav: wav.map(PathBuf::from),
            fault,
            ..Changing::default()
        }),
    })
});

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn changing() -> Option<MutexGuard<'static, Changing>> {
    HOOKS.as_ref().map(|hooks| lock(&hooks.changing))
}

/// Whether this is a test run.
pub fn is_active() -> bool {
    HOOKS.is_some()
}

/// Whether events are written anywhere.
pub fn is_logging() -> bool {
    HOOKS.as_ref().is_some_and(|hooks| hooks.log.is_some())
}

/// Appends an event. `data` only runs if someone is listening.
pub fn event(name: &str, data: impl FnOnce() -> Value) {
    let Some(hooks) = &*HOOKS else { return };
    let Some(log) = &hooks.log else { return };
    let line = event_line(name, data(), hooks.started.elapsed());
    // A single write, so that lines from the daemon and the window never mix.
    let _ = lock(log).write_all(line.as_bytes());
}

fn event_line(name: &str, data: Value, elapsed: Duration) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut line = json!({
        "ts_ms": now.as_millis() as u64,
        "mono_ms": millis(elapsed),
        "pid": std::process::id(),
        "event": name,
        "data": data,
    })
    .to_string();
    line.push('\n');
    line
}

/// Milliseconds with microsecond precision.
pub fn millis(duration: Duration) -> f64 {
    duration.as_micros() as f64 / 1000.0
}

/// Whether `fault` should happen now. Logs it if so.
pub fn fails(fault: Fault) -> bool {
    let fails = changing().is_some_and(|c| c.fault == Some(fault));
    if fails {
        event("fault_injected", || json!({ "fault": fault.as_str() }));
    }
    fails
}

/// Like [`fails`], as an error to return.
pub fn check(fault: Fault) -> Result<()> {
    ensure!(!fails(fault), "{} (injected by a test)", fault.as_str());
    Ok(())
}

pub fn set_fault(name: &str) -> Result<()> {
    let fault = Fault::parse(name)?;
    changing().context("Yap wasn't started for testing")?.fault = fault;
    Ok(())
}

/// Records from `path` from now on, or from the microphone if it is empty.
pub fn set_wav(path: &str) -> Result<()> {
    let wav = (!path.is_empty()).then(|| PathBuf::from(path));
    if let Some(wav) = &wav {
        read_wav(wav)?;
    }
    changing().context("Yap wasn't started for testing")?.wav = wav;
    Ok(())
}

/// Name of the active fault, for `--status`.
pub fn fault_name() -> Option<&'static str> {
    changing()?.fault.map(Fault::as_str)
}

/// The file to record from instead of a microphone.
pub fn wav() -> Option<PathBuf> {
    changing()?.wav.clone()
}

pub fn audio_source() -> &'static str {
    if wav().is_some() { "injected_wav" } else { "live_device" }
}

/// Starts the clock for `release_to_paste_ms`.
pub fn mark_release() {
    if let Some(mut c) = changing() {
        c.released = Some(Instant::now());
        c.paste = None;
    }
}

/// Remembers what was pasted. `paste` only runs in a test.
pub fn note_paste(paste: impl FnOnce() -> Paste) {
    if let Some(mut c) = changing() {
        c.paste = Some(paste());
    }
}

/// Remembers when an app took the pasted text.
pub fn note_landed(at: Instant) {
    if let Some(paste) = changing().as_deref_mut().and_then(|c| c.paste.as_mut()) {
        paste.landed = Some(at);
    }
}

/// Logs `paste_done`. A `release_to_paste_ms` of null means that nothing took the text, or that it
/// isn't a new dictation.
pub fn paste_done(raw: &str, pasted: bool, history_id: Option<String>) {
    let Some((released, paste)) = changing().map(|mut c| (c.released.take(), c.paste.take())) else {
        return;
    };
    event("paste_done", || {
        let landed = paste.as_ref().and_then(|p| p.landed);
        let latency = released.zip(landed).map(|(from, to)| millis(to.saturating_duration_since(from)));
        json!({
            "raw_text": raw,
            "pasted_text": paste.as_ref().map(|p| p.text.as_str()),
            "pasted": pasted,
            "smart_context": paste.as_ref().is_some_and(|p| p.had_context),
            "release_to_paste_ms": latency,
            "history_id": history_id,
        })
    });
}

/// Reads the samples of a 16 kHz mono s16le WAV file as little-endian bytes.
pub fn read_wav(path: &Path) -> Result<Vec<u8>> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    pcm_of_wav(&bytes).with_context(|| format!("{} is not a 16 kHz mono s16le WAV", path.display()))
}

fn pcm_of_wav(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.get(..4)? != b"RIFF" || bytes.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut rest = &bytes[12..];
    let mut is_supported = false;
    while let Some((header, body)) = rest.split_at_checked(8) {
        let size = u32::from_le_bytes(header[4..].try_into().ok()?) as usize;
        let body_size = size.min(body.len());
        match &header[..4] {
            b"fmt " => {
                let format = body.get(..16)?;
                is_supported = format[..8] == [1, 0, 1, 0, 0x80, 0x3e, 0, 0] && format[14..] == [16, 0];
            }
            b"data" => return is_supported.then(|| body[..body_size & !1].to_vec()),
            _ => {}
        }
        // Chunks are padded to an even size.
        rest = body.get(size + size % 2..)?;
    }
    None
}

/// What `/proc` says about this process.
#[derive(Debug, PartialEq, Eq)]
pub struct Usage {
    pub rss_kb: u64,
    pub threads: u64,
    pub open_fds: u64,
}

pub fn usage() -> Usage {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    Usage {
        rss_kb: status_field(&status, "VmRSS:"),
        threads: status_field(&status, "Threads:"),
        open_fds: std::fs::read_dir("/proc/self/fd").map_or(0, |fds| fds.count() as u64),
    }
}

fn status_field(status: &str, name: &str) -> u64 {
    status
        .lines()
        .find_map(|line| line.strip_prefix(name)?.split_whitespace().next()?.parse().ok())
        .unwrap_or(0)
}

/// Time since the kernel started this process, which includes loading its libraries. It counts in
/// steps of 10 ms.
pub fn since_process_start() -> Option<Duration> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    // The program's name is in parentheses and may contain spaces. The start time is field 22.
    let ticks: u64 = stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is valid for writing, and `sysconf` has no preconditions.
    let per_second = unsafe {
        libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut now);
        libc::sysconf(libc::_SC_CLK_TCK)
    };
    let uptime = Duration::new(now.tv_sec as u64, now.tv_nsec as u32);
    uptime.checked_sub(Duration::from_secs_f64(ticks as f64 / per_second as f64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use yap_core::audio_utils;

    #[test]
    fn nothing_happens_outside_of_tests() {
        // The test runner doesn't set any of the variables.
        assert!(!is_active() && !is_logging());
        event("never", || panic!("built data that nobody reads"));
        note_paste(|| panic!("copied text that nobody reads"));
        assert!(Fault::ALL.into_iter().all(|fault| check(fault).is_ok()));
        assert_eq!((wav(), audio_source()), (None, "live_device"));
        assert!(set_fault("mic_stall").is_err() && set_wav("").is_err());
        assert_eq!(fault_name(), None);
    }

    #[test]
    fn fault_names_round_trip() {
        for fault in Fault::ALL {
            assert_eq!(Fault::parse(fault.as_str()).unwrap(), Some(fault));
        }
        assert_eq!(Fault::parse("none").unwrap(), None);
        assert_eq!(Fault::parse("").unwrap(), None);
        assert!(Fault::parse("earthquake").is_err());
    }

    #[test]
    fn events_are_single_json_lines() {
        let line = event_line("paste_done", json!({"text": "a\nb"}), Duration::from_micros(1500));
        assert_eq!(line.matches('\n').count(), 1);
        let event: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(event["event"], "paste_done");
        assert_eq!(event["mono_ms"], 1.5);
        assert_eq!(event["data"]["text"], "a\nb");
        assert!(event["ts_ms"].as_u64().unwrap() > 1_700_000_000_000);
    }

    #[test]
    fn only_reads_audio_like_the_microphone_delivers() {
        let samples = [1i16, -2, 300];
        let wav = audio_utils::encode_wav(&samples, 16_000);
        assert_eq!(pcm_of_wav(&wav).unwrap(), audio_utils::to_little_endian_bytes(&samples));

        // Other programs put more chunks in front of the audio.
        let mut tagged = wav[..36].to_vec();
        tagged.extend_from_slice(b"LIST\x03\0\0\0abc\0");
        tagged.extend_from_slice(&wav[36..]);
        assert_eq!(pcm_of_wav(&tagged).unwrap(), audio_utils::to_little_endian_bytes(&samples));

        assert!(pcm_of_wav(&audio_utils::encode_wav(&samples, 44_100)).is_none());
        assert!(pcm_of_wav(&audio_utils::encode_ima_adpcm_wav(&samples, 16_000)).is_none());
        assert!(pcm_of_wav(b"RIFF").is_none());
        assert!(pcm_of_wav(b"").is_none());
    }

    #[test]
    fn reads_its_own_usage() {
        let status = "Name:\tyap\nVmRSS:\t   12345 kB\nThreads:\t4\n";
        assert_eq!(status_field(status, "VmRSS:"), 12345);
        assert_eq!(status_field(status, "Threads:"), 4);
        assert_eq!(status_field(status, "VmSwap:"), 0);
        let usage = usage();
        assert!(usage.rss_kb > 0 && usage.threads > 0 && usage.open_fds > 0);
        assert!(since_process_start().unwrap() < Duration::from_secs(3600));
    }
}
