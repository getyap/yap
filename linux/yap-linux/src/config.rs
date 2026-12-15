//! Linux configuration, XDG paths, autostart management, and rotating log file.
//!
//! Config lives at `$XDG_CONFIG_HOME/yap/config.json` (`~/.config/yap/config.json`).
//! History recordings, portal tokens, and logs live under `$XDG_DATA_HOME/yap` (`~/.local/share/yap`).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const APP_ID: &str = "io.github.mohiwalla.yap";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const MAX_LOG_BYTES: u64 = 1_048_576; // 1 MiB

static LOG_LOCK: Mutex<()> = Mutex::new(());

/// How the primary dictation shortcut behaves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShortcutMode {
    #[default]
    Hold,
    Toggle,
}

impl ShortcutMode {
    pub fn is_toggle(self) -> bool {
        matches!(self, Self::Toggle)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hold => "hold",
            Self::Toggle => "toggle",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        if s.eq_ignore_ascii_case("toggle") {
            Self::Toggle
        } else {
            Self::Hold
        }
    }
}

/// Persisted Linux user settings (`~/.config/yap/config.json`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LinuxConfig {
    /// Whether the primary shortcut holds-to-talk or toggles on press.
    pub shortcut_mode: ShortcutMode,
    /// PipeWire/PulseAudio source name of pinned microphone, or `None` for System Default.
    pub selected_mic_id: Option<String>,
    /// Mute system audio output while dictating so speakers don't bleed into the mic.
    pub mute_media_while_dictating: bool,
    /// Play subtle start/stop chimes when dictation starts and stops.
    pub sound_effects_enabled: bool,
    pub cleanup_enabled: bool,
    /// Ask before deleting a transcription from History.
    pub confirm_delete: bool,
}

impl Default for LinuxConfig {
    fn default() -> Self {
        Self {
            shortcut_mode: ShortcutMode::Hold,
            selected_mic_id: None,
            mute_media_while_dictating: true,
            sound_effects_enabled: false,
            cleanup_enabled: false,
            confirm_delete: true,
        }
    }
}

/// `$XDG_CONFIG_HOME/yap` (defaults to `~/.config/yap`).
pub fn config_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| anyhow::anyhow!("neither XDG_CONFIG_HOME nor HOME is set"))?;
    Ok(base.join("yap"))
}

/// `$XDG_CONFIG_HOME/yap/config.json`.
pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.json"))
}

/// `$XDG_DATA_HOME/yap` (defaults to `~/.local/share/yap`).
pub fn data_dir() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or_else(|| anyhow::anyhow!("neither XDG_DATA_HOME nor HOME is set"))?;
    Ok(base.join("yap"))
}

/// `$XDG_DATA_HOME/yap/history`.
pub fn history_dir() -> Result<PathBuf> {
    Ok(data_dir()?.join("history"))
}

/// `$XDG_DATA_HOME/yap/yap.log`.
pub fn log_path() -> Result<PathBuf> {
    Ok(data_dir()?.join("yap.log"))
}

/// `$XDG_CONFIG_HOME/autostart/io.github.mohiwalla.yap.desktop`.
pub fn autostart_path() -> Result<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .ok_or_else(|| anyhow::anyhow!("neither XDG_CONFIG_HOME nor HOME is set"))?;
    Ok(base.join("autostart").join(format!("{APP_ID}.desktop")))
}

pub fn load() -> LinuxConfig {
    let Ok(path) = config_path() else {
        return LinuxConfig::default();
    };
    load_from(&path)
}

pub fn load_from(path: &Path) -> LinuxConfig {
    let Ok(bytes) = fs::read(path) else {
        return LinuxConfig::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn save(cfg: &LinuxConfig) -> Result<()> {
    let path = config_path()?;
    save_to(cfg, &path)
}

pub fn save_to(cfg: &LinuxConfig, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let data = serde_json::to_vec_pretty(cfg)?;
    let tmp = path.with_file_name(".config.json.tmp");
    fs::write(&tmp, &data).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

/// Whether the user's XDG autostart entry for Yap exists and is enabled.
pub fn is_autostart_enabled() -> bool {
    let Ok(path) = autostart_path() else {
        return false;
    };
    let Ok(content) = fs::read_to_string(&path) else {
        return false;
    };
    !content
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("Hidden=true"))
}

/// Enables or disables launch-at-login via `~/.config/autostart/io.github.mohiwalla.yap.desktop`.
pub fn set_autostart_enabled(enabled: bool) -> Result<()> {
    let path = autostart_path()?;
    if !enabled {
        if path.exists() {
            fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
        }
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let exe = current_exe_clean()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "yap".to_string());
    let desktop_entry = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Yap\n\
         Comment=Lightweight native voice dictation\n\
         Exec={exe}\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=AudioVideo;Utility;\n\
         X-GNOME-Autostart-enabled=true\n\
         X-KDE-autostart-after=panel\n"
    );
    fs::write(&path, desktop_entry).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// Returns the current executable path with any trailing ` (deleted)` stripped
/// (which Linux appends after an in-place binary upgrade).
pub fn current_exe_clean() -> Result<PathBuf> {
    let exe = std::env::current_exe().context("locating current yap binary")?;
    let s = exe.to_string_lossy();
    Ok(s.strip_suffix(" (deleted)").map(PathBuf::from).unwrap_or(exe))
}

/// Appends one timestamped diagnostic line to `~/.local/share/yap/yap.log` (and stderr).
pub fn log_line(msg: &str) {
    eprintln!("yap: {msg}");
    let Ok(path) = log_path() else {
        return;
    };
    let Ok(_guard) = LOG_LOCK.lock() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = fs::rename(&path, &rotated);
        }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(file, "[{now}] {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_handles_partial_json() {
        let dir = std::env::temp_dir().join(format!("yap-linux-cfg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("config.json");

        assert_eq!(load_from(&path), LinuxConfig::default());

        let cfg = LinuxConfig {
            shortcut_mode: ShortcutMode::Toggle,
            selected_mic_id: Some("alsa_input.usb-mic".into()),
            mute_media_while_dictating: false,
            sound_effects_enabled: true,
            cleanup_enabled: true,
            confirm_delete: false,
        };
        save_to(&cfg, &path).unwrap();
        assert_eq!(load_from(&path), cfg);

        fs::write(&path, r#"{"shortcut_mode":"toggle","sound_effects_enabled":true}"#).unwrap();
        let partial = load_from(&path);
        assert_eq!(partial.shortcut_mode, ShortcutMode::Toggle);
        assert!(partial.sound_effects_enabled);
        assert!(partial.mute_media_while_dictating);
        assert!(partial.confirm_delete);
        assert_eq!(partial.selected_mic_id, None);

        fs::write(&path, b"{broken").unwrap();
        assert_eq!(load_from(&path), LinuxConfig::default());

        let _ = fs::remove_dir_all(&dir);
    }
}
