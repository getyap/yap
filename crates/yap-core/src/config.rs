use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::shortcut::ShortcutBinding;

/// Persisted user settings in `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Hold-to-talk shortcut (hold while speaking, release to paste). `None` disables hold-to-talk.
    pub push_to_talk: Option<ShortcutBinding>,
    /// Hands-free shortcut (press once to start or lock in from hold, press again to stop). `None` disables hands-free.
    pub hands_free: Option<ShortcutBinding>,
    /// Paste-last transcription shortcut.
    pub paste_last: ShortcutBinding,
    pub confirm_delete: bool,
    /// Audio input device ID of pinned microphone, or `None` for System Default (Auto).
    pub selected_mic_id: Option<String>,
    /// Play subtle start/stop audio cues when dictation starts and finishes.
    pub sound_effects_enabled: bool,
    pub cleanup_enabled: bool,
    /// Mute system audio output while dictating so speakers don't bleed into the mic.
    pub mute_media_while_dictating: bool,
    /// Inspect surrounding text to fix spacing and mid-sentence casing.
    pub smart_context_formatting: bool,
    /// Whether the first-run onboarding flow has been completed.
    pub has_completed_onboarding: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            push_to_talk: Some(ShortcutBinding::default_push_to_talk()),
            hands_free: Some(ShortcutBinding::default_hands_free()),
            paste_last: ShortcutBinding::default_paste_last(),
            confirm_delete: true,
            selected_mic_id: None,
            sound_effects_enabled: false,
            cleanup_enabled: false,
            mute_media_while_dictating: true,
            smart_context_formatting: true,
            has_completed_onboarding: false,
        }
    }
}

pub struct AppPaths;

impl AppPaths {
    /// `%APPDATA%\Yap` on Windows; `$XDG_CONFIG_HOME/yap` or `$HOME/.config/yap` on Unix.
    pub fn data_dir() -> PathBuf {
        #[cfg(windows)]
        {
            if let Some(appdata) = std::env::var_os("APPDATA") {
                if !appdata.is_empty() {
                    return PathBuf::from(appdata).join("Yap");
                }
            }
            if let Some(profile) = std::env::var_os("USERPROFILE") {
                if !profile.is_empty() {
                    return PathBuf::from(profile)
                        .join("AppData")
                        .join("Roaming")
                        .join("Yap");
                }
            }
            PathBuf::from("Yap")
        }

        #[cfg(not(windows))]
        {
            if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
                if !xdg.is_empty() {
                    return PathBuf::from(xdg).join("yap");
                }
            }
            if let Some(home) = std::env::var_os("HOME") {
                if !home.is_empty() {
                    return PathBuf::from(home).join(".config").join("yap");
                }
            }
            PathBuf::from(".yap")
        }
    }

    pub fn history_dir() -> PathBuf {
        Self::data_dir().join("history")
    }

    pub fn config_file() -> PathBuf {
        Self::data_dir().join("config.json")
    }
}

pub struct ConfigStore;

impl ConfigStore {
    pub fn load_default() -> AppConfig {
        Self::load_from(&AppPaths::config_file())
    }

    pub fn load_from(path: &Path) -> AppConfig {
        let Ok(data) = fs::read(path) else {
            return AppConfig::default();
        };
        serde_json::from_slice(&data).unwrap_or_default()
    }

    pub fn save_default(cfg: &AppConfig) -> io::Result<()> {
        Self::save_to(cfg, &AppPaths::config_file())
    }

    pub fn save_to(cfg: &AppConfig, path: &Path) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
        }
        let data = serde_json::to_vec_pretty(cfg)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("config.json");
        let tmp = path.with_file_name(format!(".{file_name}.tmp"));
        fs::write(&tmp, &data)?;

        if let Err(err) = fs::rename(&tmp, path) {
            // Fallback if destination replacement failed on an unusual filesystem.
            let _ = fs::remove_file(path);
            if fs::rename(&tmp, path).is_err() {
                let _ = fs::remove_file(&tmp);
                fs::write(path, &data).map_err(|_| err)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcut::ModifierFlags;

    #[test]
    fn config_json_round_trip_and_partial_defaults() {
        let tmp_dir = tempfile::tempdir().unwrap();
        let tmp_file = tmp_dir.path().join("nested").join("config.json");

        // Missing file falls back to default.
        assert_eq!(ConfigStore::load_from(&tmp_file), AppConfig::default());

        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::new(0xA5, ModifierFlags::NONE, true));
        cfg.hands_free = None;
        cfg.confirm_delete = false;
        cfg.selected_mic_id = Some("BuiltInMicrophoneDevice".to_string());
        cfg.sound_effects_enabled = true;
        cfg.mute_media_while_dictating = false;
        cfg.smart_context_formatting = false;
        cfg.has_completed_onboarding = true;

        ConfigStore::save_to(&cfg, &tmp_file).unwrap();
        let loaded = ConfigStore::load_from(&tmp_file);
        assert_eq!(loaded, cfg, "config round-trips cleanly with None hands_free");

        // Partial JSON fills in defaults for omitted fields while preserving explicit values.
        fs::write(&tmp_file, r#"{"confirm_delete":false,"sound_effects_enabled":true}"#).unwrap();
        let partial = ConfigStore::load_from(&tmp_file);
        assert!(!partial.confirm_delete);
        assert!(partial.sound_effects_enabled);
        assert_eq!(partial.push_to_talk, Some(ShortcutBinding::default_push_to_talk()));
        assert_eq!(partial.hands_free, Some(ShortcutBinding::default_hands_free()));
        assert!(partial.mute_media_while_dictating);
        assert!(partial.smart_context_formatting);
        assert!(!partial.has_completed_onboarding);

        // Corrupted JSON falls back cleanly to default.
        fs::write(&tmp_file, b"{not valid json").unwrap();
        assert_eq!(ConfigStore::load_from(&tmp_file), AppConfig::default());
    }
}
