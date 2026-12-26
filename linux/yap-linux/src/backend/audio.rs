//! PipeWire / PulseAudio audio backend:
//! - Live 16 kHz mono s16le capture via `pw-record` (with optional pinned microphone `--target`)
//! - Microphone enumeration via `pactl list sources`
//! - Microphone hot-plug events via `pactl subscribe`
//! - Auto-mute system audio output while dictating (`MediaMuter`)
//! - Subtle start/stop chimes via `yap_core::sound_synth` + `pw-play`

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use yap_core::audio_utils;
use yap_core::google_speech::AudioSender;
use yap_core::sound_synth;

use crate::config;
use crate::telemetry::{self, Fault};

/// Less than ~30 ms of audio means the mic never delivered anything.
const MIN_PCM_BYTES: usize = 1024;

/// A physical audio input device discovered via PipeWire/PulseAudio.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioInputDevice {
    /// PipeWire/PulseAudio source name (passed to `pw-record --target`).
    pub id: String,
    /// Human-readable description shown in Settings and Tray.
    pub name: String,
    /// Whether this source is currently the system default input.
    pub is_default: bool,
}

/// How much a microphone delivers before a test disconnects it: half a second.
const PCM_BEFORE_DISCONNECT: usize = 16_000;

/// Active PipeWire microphone recording.
pub enum Recording {
    Microphone {
        child: Child,
        reader: JoinHandle<std::io::Result<Vec<u8>>>,
    },
    /// Audio from a file, only in a test.
    File(Vec<u8>),
}

impl Recording {
    /// Starts recording 16 kHz mono s16le PCM.
    /// Streams raw PCM chunks to `audio`, if there is one, as they arrive and emits meter levels (`0.0..=1.0`) to `on_level`.
    pub fn start(
        selected_mic_id: Option<&str>,
        audio: Option<AudioSender>,
        on_level: impl Fn(f32) + Send + 'static,
    ) -> Result<Self> {
        telemetry::check(Fault::PermissionDenied)?;
        let disconnects = telemetry::fails(Fault::MicDisconnect);
        let stalls = telemetry::fails(Fault::MicStall);
        if let Some(wav) = telemetry::wav() {
            let mut pcm = telemetry::read_wav(&wav)?;
            if disconnects {
                pcm.truncate(PCM_BEFORE_DISCONNECT);
            } else if stalls {
                pcm.clear();
            }
            on_level(audio_utils::level_le_bytes(&pcm));
            if let Some(audio) = &audio {
                // In pieces of 100 ms, as the microphone delivers small ones too.
                pcm.chunks(3200).for_each(|chunk| audio.send(chunk.to_vec()));
            }
            return Ok(Self::File(pcm));
        }

        let mut cmd = Command::new("stdbuf");
        cmd.args(["-o0", "pw-record"]);
        if let Some(flag) = raw_flag() {
            cmd.arg(flag);
        }
        if let Some(target) = selected_mic_id.filter(|s| !s.trim().is_empty()) {
            cmd.args(["--target", target]);
        }
        cmd.args(["--rate", "16000", "--channels", "1", "--format", "s16", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .context("starting pw-record (is pipewire installed?)")?;
        let mut stdout = child.stdout.take().context("pw-record has no stdout")?;

        let reader = tokio::spawn(async move {
            let mut pcm = Vec::new();
            let mut metered = 0usize;
            loop {
                pcm.reserve(4096);
                if stdout.read_buf(&mut pcm).await? == 0
                    || (disconnects && pcm.len() >= PCM_BEFORE_DISCONNECT)
                {
                    return Ok(pcm);
                }
                if stalls {
                    pcm.clear();
                    continue;
                }
                let end = pcm.len() & !1;
                if end > metered {
                    let chunk = &pcm[metered..end];
                    on_level(audio_utils::level_le_bytes(chunk));
                    if let Some(audio) = &audio {
                        audio.send(chunk.to_vec());
                    }
                    metered = end;
                }
            }
        });
        Ok(Self::Microphone { child, reader })
    }

    /// Stops recording cleanly (`SIGINT` so `pw-record` flushes trailing samples) and returns all 16 kHz mono PCM samples.
    pub async fn stop(self) -> Result<Vec<i16>> {
        let (child, reader) = match self {
            Self::Microphone { child, reader } => (child, reader),
            Self::File(pcm) if pcm.len() < MIN_PCM_BYTES => bail!("recording was empty"),
            Self::File(pcm) => return Ok(audio_utils::pcm_le_bytes_to_i16(&pcm)),
        };
        if let Some(pid) = child.id() {
            unsafe { libc::kill(pid as i32, libc::SIGINT) };
        }
        // PipeWire closes stdout once all PCM has been delivered. The child can be reaped
        // in parallel with transcription, and only an empty clip needs its exit diagnostics.
        let exit = tokio::spawn(child.wait_with_output());
        let pcm = reader.await?.context("reading audio from pw-record")?;
        if pcm.len() < MIN_PCM_BYTES {
            let out = exit.await??;
            let err = String::from_utf8_lossy(&out.stderr);
            if !out.status.success() && !err.trim().is_empty() {
                bail!("pw-record failed: {}", err.trim());
            }
            bail!("recording was empty");
        }
        Ok(audio_utils::pcm_le_bytes_to_i16(&pcm))
    }
}

/// Recent `pw-record` requires `--raw` to write headerless PCM to stdout.
/// Older versions (PipeWire 1.0 in Ubuntu 24.04) reject `--raw`.
fn raw_flag() -> Option<&'static str> {
    static SUPPORTED: OnceLock<bool> = OnceLock::new();
    let supported = *SUPPORTED.get_or_init(|| {
        std::process::Command::new("pw-record")
            .arg("--help")
            .output()
            .is_ok_and(|out| {
                [out.stdout, out.stderr]
                    .iter()
                    .any(|text| String::from_utf8_lossy(text).contains("--raw"))
            })
    });
    supported.then_some("--raw")
}

/// Enumerates physical microphones (excluding `.monitor` loopback sources) via `pactl`.
pub fn list_input_devices() -> Vec<AudioInputDevice> {
    let default_source = std::process::Command::new("pactl")
        .arg("get-default-source")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty() && !s.starts_with('@'));

    let Ok(output) = std::process::Command::new("pactl")
        .args(["list", "sources"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_pactl_sources(&text, default_source.as_deref())
}

pub fn prepare_recording() {
    let _ = raw_flag();
}

fn parse_pactl_sources(output: &str, default_source: Option<&str>) -> Vec<AudioInputDevice> {
    let mut devices = Vec::new();
    let mut cur_name: Option<String> = None;
    let mut cur_desc: Option<String> = None;
    let mut is_monitor = false;

    let flush = |devices: &mut Vec<AudioInputDevice>,
                 cur_name: &mut Option<String>,
                 cur_desc: &mut Option<String>,
                 is_monitor: &mut bool| {
        if let Some(id) = cur_name.take() {
            let desc = cur_desc.take().unwrap_or_else(|| id.clone());
            let skip = *is_monitor || id.ends_with(".monitor");
            if !skip {
                devices.push(AudioInputDevice {
                    is_default: default_source == Some(id.as_str()),
                    id,
                    name: desc,
                });
            }
        }
        *cur_desc = None;
        *is_monitor = false;
    };

    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Source #") {
            flush(&mut devices, &mut cur_name, &mut cur_desc, &mut is_monitor);
        } else if let Some(val) = trimmed.strip_prefix("Name:") {
            cur_name = Some(val.trim().to_string());
        } else if let Some(val) = trimmed.strip_prefix("Description:") {
            cur_desc = Some(val.trim().to_string());
        } else if let Some(val) = trimmed.strip_prefix("Monitor of Sink:") {
            let v = val.trim();
            if !v.is_empty() && !v.eq_ignore_ascii_case("n/a") {
                is_monitor = true;
            }
        }
    }
    flush(&mut devices, &mut cur_name, &mut cur_desc, &mut is_monitor);
    devices
}

/// The microphone that records right now: the pinned one while it is plugged in, else the default.
pub fn active_device<'a>(
    devices: &'a [AudioInputDevice],
    selected_mic_id: Option<&str>,
) -> Option<&'a AudioInputDevice> {
    devices
        .iter()
        .find(|d| Some(d.id.as_str()) == selected_mic_id)
        .or_else(|| devices.iter().find(|d| d.is_default))
        .or_else(|| devices.first())
}

/// How long to wait for more events, since plugging in one headset causes several.
const DEVICE_DEBOUNCE: Duration = Duration::from_millis(250);

/// Calls `on_change` after microphones come, go, or the default changes, until it returns `false`.
/// `pactl` sleeps until PipeWire has something to say, so an idle Yap does nothing here.
pub async fn watch_devices(on_change: impl Fn() -> bool) {
    let mut failures = 0u32;
    loop {
        let started = Instant::now();
        match subscribe(&on_change).await {
            Ok(true) => {}
            Ok(false) => return,
            Err(e) => {
                config::log_line(&format!("can't watch for microphones: {e:#}"));
                return;
            }
        }
        // The sound server restarted, which takes a moment. Give up if it keeps failing.
        failures = if started.elapsed() > Duration::from_secs(60) {
            1
        } else {
            failures + 1
        };
        if failures > 5 {
            config::log_line("stopped watching for microphones: pactl keeps exiting");
            return;
        }
        tokio::time::sleep(Duration::from_secs(1 << failures)).await;
        if !on_change() {
            return;
        }
    }
}

/// Returns `Ok(true)` when `pactl` exits, and `Ok(false)` once `on_change` has had enough.
async fn subscribe(on_change: &impl Fn() -> bool) -> Result<bool> {
    let mut child = Command::new("pactl")
        .arg("subscribe")
        // Event names are translated otherwise.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("starting pactl")?;
    let stdout = child.stdout.take().context("pactl has no stdout")?;
    let mut lines = BufReader::new(stdout).lines();
    while let Some(line) = lines.next_line().await? {
        if !is_device_event(&line) {
            continue;
        }
        loop {
            match tokio::time::timeout(DEVICE_DEBOUNCE, lines.next_line()).await {
                Ok(Ok(Some(_))) => {}
                Ok(_) => return Ok(true),
                Err(_) => break,
            }
        }
        if !on_change() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `change` on a source is only its volume or a recording starting, so it is left out.
fn is_device_event(line: &str) -> bool {
    let Some((kind, on)) = line
        .strip_prefix("Event '")
        .and_then(|rest| rest.split_once("' on "))
    else {
        return false;
    };
    match kind {
        "new" | "remove" => on.starts_with("source #"),
        "change" => on.starts_with("server"),
        _ => false,
    }
}

/// Mutes the default output sink while dictating, and restores it on `restore()` or drop
/// — ONLY if it was not already muted before dictation started.
#[derive(Default)]
pub struct MediaMuter {
    state: Arc<Mutex<MuteState>>,
}

#[derive(Default)]
struct MuteState {
    did_mute: bool,
    /// Which `mute_after` call still wants output muted. `restore` clears it.
    wanted: Option<u64>,
    calls: u64,
}

impl MediaMuter {
    /// Mutes output after `delay`, off the event loop, unless `restore` comes first.
    pub fn mute_after(&self, delay: Duration) {
        let call = {
            let mut state = lock(&self.state);
            state.calls += 1;
            state.wanted = Some(state.calls);
            state.calls
        };
        let state = Arc::clone(&self.state);
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            tokio::task::spawn_blocking(move || {
                // Held while muting, so that `restore` can't slip in between.
                let mut state = lock(&state);
                // Already muted (or unknown): leave the user's mute state untouched.
                if state.wanted == Some(call)
                    && !state.did_mute
                    && !is_default_sink_muted().unwrap_or(true)
                {
                    state.did_mute = set_default_sink_mute(true);
                }
            });
        });
    }

    pub fn restore(&self) {
        let mut state = lock(&self.state);
        state.wanted = None;
        if state.did_mute {
            let _ = set_default_sink_mute(false);
            state.did_mute = false;
        }
    }
}

impl Drop for MediaMuter {
    fn drop(&mut self) {
        self.restore();
    }
}

fn lock(state: &Mutex<MuteState>) -> std::sync::MutexGuard<'_, MuteState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn is_default_sink_muted() -> Option<bool> {
    if let Ok(out) = std::process::Command::new("pactl")
        .args(["get-sink-mute", "@DEFAULT_SINK@"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            if text.contains("yes") {
                return Some(true);
            }
            if text.contains("no") {
                return Some(false);
            }
        }
    }
    if let Ok(out) = std::process::Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            return Some(text.contains("[MUTED]"));
        }
    }
    None
}

fn set_default_sink_mute(muted: bool) -> bool {
    let val = if muted { "1" } else { "0" };
    if std::process::Command::new("pactl")
        .args(["set-sink-mute", "@DEFAULT_SINK@", val])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
    {
        return true;
    }
    std::process::Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", val])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Plays the subtle synthesized start or stop chime asynchronously via `pw-play`.
pub fn play_chime(is_start: bool) {
    let Some(path) = chime_wav_path(is_start) else {
        return;
    };
    let mut player = std::process::Command::new("pw-play");
    player
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // The daemon's runtime reaps the player. Only a caller outside Tokio needs a thread for it.
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        if let Ok(mut child) = Command::from(player).spawn() {
            runtime.spawn(async move {
                let _ = child.wait().await;
            });
        }
    } else if let Ok(mut child) = player.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn chime_wav_path(is_start: bool) -> Option<PathBuf> {
    static START_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    static STOP_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    let slot = if is_start { &START_PATH } else { &STOP_PATH };
    slot.get_or_init(|| {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let name = if is_start {
            "yap-chime-start.wav"
        } else {
            "yap-chime-stop.wav"
        };
        let path = base.join(name);
        let bytes = if is_start {
            sound_synth::start_chime_wav()
        } else {
            sound_synth::stop_chime_wav()
        };
        if let Err(e) = std::fs::write(&path, bytes) {
            config::log_line(&format!("couldn't write chime wav {}: {e}", path.display()));
            return None;
        }
        Some(path)
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_sources_and_skips_monitors() {
        let sample = "\
Source #53
\tState: SUSPENDED
\tName: auto_null.monitor
\tDescription: Monitor of Dummy Output
\tMonitor of Sink: auto_null

Source #61
\tState: IDLE
\tName: alsa_input.usb-Shure_MV7-00.mono-fallback
\tDescription: Shure MV7 Mono
\tMonitor of Sink: n/a

Source #62
\tState: SUSPENDED
\tName: alsa_input.pci-0000_00_1f.3.analog-stereo
\tDescription: Built-in Audio Analog Stereo
\tMonitor of Sink: n/a
";
        let devs = parse_pactl_sources(sample, Some("alsa_input.usb-Shure_MV7-00.mono-fallback"));
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].id, "alsa_input.usb-Shure_MV7-00.mono-fallback");
        assert_eq!(devs[0].name, "Shure MV7 Mono");
        assert!(devs[0].is_default);
        assert_eq!(devs[1].name, "Built-in Audio Analog Stereo");
        assert!(!devs[1].is_default);
    }

    #[test]
    fn pinned_microphone_wins_while_it_is_plugged_in() {
        let device = |id: &str, is_default| AudioInputDevice {
            id: id.into(),
            name: id.to_uppercase(),
            is_default,
        };
        let devices = [device("usb", false), device("built-in", true)];
        let active = |pinned| active_device(&devices, pinned).map(|d| d.id.as_str());
        assert_eq!(active(None), Some("built-in"));
        assert_eq!(active(Some("usb")), Some("usb"));
        assert_eq!(active(Some("unplugged")), Some("built-in"));
        assert_eq!(active_device(&devices[..1], None).map(|d| d.id.as_str()), Some("usb"));
        assert_eq!(active_device(&[], Some("usb")), None);
    }

    #[test]
    fn only_microphone_changes_count_as_device_events() {
        for line in [
            "Event 'new' on source #61",
            "Event 'remove' on source #61",
            "Event 'change' on server #4294967295",
            "Event 'change' on server",
        ] {
            assert!(is_device_event(line), "{line}");
        }
        for line in [
            "Event 'change' on source #61",
            "Event 'new' on source-output #70",
            "Event 'remove' on source-output #70",
            "Event 'new' on sink-input #71",
            "Event 'new' on client #72",
            "",
        ] {
            assert!(!is_device_event(line), "{line}");
        }
    }
}
