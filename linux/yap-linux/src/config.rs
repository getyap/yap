//! Linux configuration, XDG paths, autostart management, and rotating log file.
//!
//! Config lives at `$XDG_CONFIG_HOME/yap/config.json` (`~/.config/yap/config.json`).
//! History recordings, portal tokens, and logs live under `$XDG_DATA_HOME/yap` (`~/.local/share/yap`).
//! `YAP_DATA_DIR` replaces both folders, and the autostart one, so that a test run can't reach the
//! user's own files.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use yap_core::local_asr::{self, TranscriptionModelId};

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
    /// Speech-to-text model. IDs this version doesn't know load as Yap Cloud.
    #[serde(deserialize_with = "local_asr::deserialize_model_id")]
    pub transcription_model: TranscriptionModelId,
    /// When Yap Cloud can't be reached, transcribe with `fallback_model` instead.
    pub offline_fallback_enabled: bool,
    /// Downloaded on-device model to use as the offline fallback. Unknown IDs load as `None`.
    #[serde(deserialize_with = "local_asr::deserialize_opt_model_id")]
    pub fallback_model: Option<TranscriptionModelId>,
    /// Inspect surrounding text to fix spacing and mid-sentence casing.
    pub smart_context_formatting: bool,
    /// Whether first-run setup is done. Missing from configs older than setup itself, whose owners
    /// must not be asked to set Yap up again: see `load_from`.
    pub has_completed_onboarding: bool,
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
            transcription_model: TranscriptionModelId::Cloud,
            offline_fallback_enabled: true,
            fallback_model: None,
            smart_context_formatting: true,
            has_completed_onboarding: false,
        }
    }
}

/// Where Yap keeps its files.
struct Folders {
    /// `$YAP_DATA_DIR`, which holds everything.
    own: Option<PathBuf>,
    /// `$XDG_CONFIG_HOME`
    config: Option<PathBuf>,
    /// `$XDG_DATA_HOME`
    data: Option<PathBuf>,
}

impl Folders {
    fn from_vars(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Self {
        let dir = |name| var(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let in_home = |path| dir("HOME").map(|home| home.join(path));
        Self {
            own: dir("YAP_DATA_DIR"),
            config: dir("XDG_CONFIG_HOME").or_else(|| in_home(".config")),
            data: dir("XDG_DATA_HOME").or_else(|| in_home(".local/share")),
        }
    }

    fn current() -> Self {
        Self::from_vars(|name| std::env::var_os(name))
    }

    fn config_dir(&self) -> Option<PathBuf> {
        self.own.clone().or_else(|| Some(self.config.as_ref()?.join("yap")))
    }

    fn data_dir(&self) -> Option<PathBuf> {
        self.own.clone().or_else(|| Some(self.data.as_ref()?.join("yap")))
    }

    fn autostart_dir(&self) -> Option<PathBuf> {
        Some(self.own.as_ref().or(self.config.as_ref())?.join("autostart"))
    }

    fn data_home(&self) -> Option<PathBuf> {
        self.own.clone().or_else(|| self.data.clone())
    }
}

/// `$XDG_CONFIG_HOME/yap` (defaults to `~/.config/yap`).
pub fn config_dir() -> Result<PathBuf> {
    Folders::current()
        .config_dir()
        .context("neither XDG_CONFIG_HOME nor HOME is set")
}

/// `$XDG_CONFIG_HOME/yap/config.json`.
pub fn config_path() -> Result<PathBuf> {
    Ok(config_dir()?.join("config.json"))
}

/// `$XDG_DATA_HOME/yap` (defaults to `~/.local/share/yap`).
pub fn data_dir() -> Result<PathBuf> {
    Folders::current()
        .data_dir()
        .context("neither XDG_DATA_HOME nor HOME is set")
}

/// `$XDG_DATA_HOME`, where `install.sh --user` puts the launcher entry and icon.
pub fn data_home() -> Result<PathBuf> {
    Folders::current()
        .data_home()
        .context("neither XDG_DATA_HOME nor HOME is set")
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
    let dir = Folders::current()
        .autostart_dir()
        .context("neither XDG_CONFIG_HOME nor HOME is set")?;
    Ok(dir.join(format!("{APP_ID}.desktop")))
}

pub fn load() -> LinuxConfig {
    let mut cfg = config_path().map_or_else(|_| LinuxConfig::default(), |path| load_from(&path));
    // Yap only writes a config once a setting changes, so someone who dictated with an older
    // version may have nothing but history.
    if !cfg.has_completed_onboarding && history_dir().is_ok_and(|dir| has_transcripts(&dir)) {
        cfg.has_completed_onboarding = true;
    }
    cfg
}

/// A missing file means a new install. An existing file without `has_completed_onboarding`, or one
/// that can't be read, belongs to someone who already uses Yap.
pub fn load_from(path: &Path) -> LinuxConfig {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            return LinuxConfig {
                has_completed_onboarding: e.kind() != std::io::ErrorKind::NotFound,
                ..LinuxConfig::default()
            };
        }
    };
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let asked = json.get("has_completed_onboarding").is_some();
    let mut cfg: LinuxConfig = serde_json::from_value(json).unwrap_or_default();
    cfg.has_completed_onboarding |= !asked;
    cfg
}

fn has_transcripts(history: &Path) -> bool {
    fs::read_dir(history).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "txt"))
    })
}

/// Changes the saved settings, keeping whatever the daemon or the window saved in the meantime.
pub fn update(change: impl FnOnce(&mut LinuxConfig)) -> Result<LinuxConfig> {
    let mut cfg = load();
    change(&mut cfg);
    save(&cfg)?;
    Ok(cfg)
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

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("yap-linux-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_test_folder_replaces_all_of_the_users_folders() {
        let folders = |vars: &'static [(&str, &str)]| {
            Folders::from_vars(|name| {
                let (_, value) = vars.iter().find(|(var, _)| *var == name)?;
                Some((*value).into())
            })
        };
        let path = |path: &str| Some(PathBuf::from(path));

        let user = folders(&[("HOME", "/home/me"), ("XDG_DATA_HOME", "/data"), ("YAP_DATA_DIR", "")]);
        assert_eq!(user.config_dir(), path("/home/me/.config/yap"));
        assert_eq!(user.data_dir(), path("/data/yap"));
        assert_eq!(user.data_home(), path("/data"));
        assert_eq!(user.autostart_dir(), path("/home/me/.config/autostart"));

        let test = folders(&[("HOME", "/home/me"), ("XDG_DATA_HOME", "/data"), ("YAP_DATA_DIR", "/t")]);
        assert_eq!(test.config_dir(), path("/t"));
        assert_eq!(test.data_dir(), path("/t"));
        assert_eq!(test.data_home(), path("/t"));
        assert_eq!(test.autostart_dir(), path("/t/autostart"));

        assert_eq!(folders(&[]).config_dir(), None);
    }

    #[test]
    fn config_round_trips_and_handles_partial_json() {
        let dir = temp_dir("cfg-test");
        let path = dir.join("config.json");

        assert_eq!(load_from(&path), LinuxConfig::default());

        let cfg = LinuxConfig {
            shortcut_mode: ShortcutMode::Toggle,
            selected_mic_id: Some("alsa_input.usb-mic".into()),
            mute_media_while_dictating: false,
            sound_effects_enabled: true,
            cleanup_enabled: true,
            confirm_delete: false,
            transcription_model: TranscriptionModelId::ParakeetV3,
            offline_fallback_enabled: false,
            fallback_model: Some(TranscriptionModelId::CohereTranscribe2Nano),
            smart_context_formatting: false,
            has_completed_onboarding: true,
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
        assert_eq!(partial.transcription_model, TranscriptionModelId::Cloud);
        assert!(partial.offline_fallback_enabled);
        assert_eq!(partial.fallback_model, None);
        assert!(partial.smart_context_formatting);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_new_installs_are_onboarded() {
        let dir = temp_dir("onboarding-test");
        let path = dir.join("config.json");
        let done = |json: &str| {
            fs::write(&path, json).unwrap();
            load_from(&path).has_completed_onboarding
        };

        assert!(!load_from(&path).has_completed_onboarding, "no config yet");
        assert!(done(r#"{"shortcut_mode":"hold","confirm_delete":true}"#), "older config");
        assert!(done("{}"), "empty config");
        assert!(done("{broken"), "unreadable config");
        // Changing a setting before finishing setup saves the flag as false.
        assert!(!done(r#"{"has_completed_onboarding":false}"#));
        assert!(done(r#"{"has_completed_onboarding":true}"#));

        assert!(!has_transcripts(&dir), "a config is not a transcript");
        fs::write(dir.join("2026-10-06_14-03-22.txt"), "hi").unwrap();
        assert!(has_transcripts(&dir));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_models_keep_the_other_settings() {
        let cfg: LinuxConfig = serde_json::from_str(
            r#"{"confirm_delete":false,"transcription_model":"apple-speech","fallback_model":"bark"}"#,
        )
        .unwrap();
        assert_eq!(cfg.transcription_model, TranscriptionModelId::Cloud);
        assert_eq!(cfg.fallback_model, None);
        assert!(!cfg.confirm_delete);
    }
}
