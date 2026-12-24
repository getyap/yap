//! PipeWire / PulseAudio audio backend:
//! - Live 16 kHz mono s16le capture via `pw-record` (with optional pinned microphone `--target`)
//! - Microphone enumeration via `pactl list sources`
//! - Auto-mute system audio output while dictating (`MediaMuter`)
//! - Subtle start/stop chimes via `yap_core::sound_synth` + `pw-play`

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::OnceLock;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::task::JoinHandle;
use yap_core::audio_utils;
use yap_core::google_speech::AudioSender;
use yap_core::sound_synth;

use crate::config;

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

/// Active PipeWire microphone recording streaming PCM directly into Google Speech.
pub struct Recording {
    child: Child,
    reader: JoinHandle<std::io::Result<Vec<u8>>>,
}

impl Recording {
    /// Starts recording 16 kHz mono s16le PCM.
    /// Streams raw PCM chunks to `audio` as they arrive and emits meter levels (`0.0..=1.0`) to `on_level`.
    pub fn start(
        selected_mic_id: Option<&str>,
        audio: AudioSender,
        on_level: impl Fn(f32) + Send + 'static,
    ) -> Result<Self> {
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
                if stdout.read_buf(&mut pcm).await? == 0 {
                    return Ok(pcm);
                }
                let end = pcm.len() & !1;
                if end > metered {
                    let chunk = &pcm[metered..end];
                    on_level(audio_utils::level_le_bytes(chunk));
                    audio.send(chunk.to_vec());
                    metered = end;
                }
            }
        });
        Ok(Self { child, reader })
    }

    /// Stops recording cleanly (`SIGINT` so `pw-record` flushes trailing samples) and returns all 16 kHz mono PCM samples.
    pub async fn stop(self) -> Result<Vec<i16>> {
        if let Some(pid) = self.child.id() {
            unsafe { libc::kill(pid as i32, libc::SIGINT) };
        }
        let out = self.child.wait_with_output().await?;
        let pcm = self.reader.await?.context("reading audio from pw-record")?;
        if pcm.len() < MIN_PCM_BYTES {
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

/// Resolves the friendly name of the currently effective microphone (pinned or system default).
pub fn active_mic_label(selected_mic_id: Option<&str>) -> Option<String> {
    let devices = list_input_devices();
    if let Some(id) = selected_mic_id {
        if let Some(dev) = devices.iter().find(|d| d.id == id) {
            return Some(dev.name.clone());
        }
    }
    devices
        .iter()
        .find(|d| d.is_default)
        .or_else(|| devices.first())
        .map(|d| d.name.clone())
}

/// Mutes the default output sink while dictating, and restores it on `restore()` or drop
/// — ONLY if it was not already muted before dictation started.
pub struct MediaMuter {
    did_mute: bool,
}

impl MediaMuter {
    pub fn new() -> Self {
        Self { did_mute: false }
    }

    pub fn mute_if_enabled(&mut self, enabled: bool) {
        if !enabled || self.did_mute {
            return;
        }
        if is_default_sink_muted().unwrap_or(true) {
            // Already muted (or unknown) — leave user's mute state untouched.
            return;
        }
        if set_default_sink_mute(true) {
            self.did_mute = true;
        }
    }

    pub fn restore(&mut self) {
        if self.did_mute {
            let _ = set_default_sink_mute(false);
            self.did_mute = false;
        }
    }
}

impl Drop for MediaMuter {
    fn drop(&mut self) {
        self.restore();
    }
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
}
