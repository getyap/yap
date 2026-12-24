//! `cxx-qt` QObjects exposed to QML under `io.github.mohiwalla.yap`:
//! - `History`: transcription list, copy, play/stop, show in folder, save audio, delete
//! - `Settings`: shortcut mode, live KGlobalAccel labels, microphone picker, audio toggles, autostart
//! - `About`: app version, live GitHub Releases update checker, external links

use std::borrow::Cow;
use std::pin::Pin;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use cxx_qt::CxxQtType;
use cxx_qt_lib::{QString, QUrl};
use serde::Serialize;
use yap_core::history::{DayNameCache, HistoryEntry, HistoryStore};

use crate::backend::{DesktopEnv, audio, desktop};
use crate::config::{self, ShortcutMode, VERSION};
use crate::control;
use crate::updater::{self, UpdateCheckResult};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qurl.h");
        type QUrl = cxx_qt_lib::QUrl;
    }

    extern "RustQt" {
        // -------------------------------------------------------------------
        // History QObject
        // -------------------------------------------------------------------
        #[qobject]
        #[qml_element]
        #[qproperty(QString, entries)]
        #[qproperty(QString, playing)]
        #[qproperty(bool, confirm_delete, cxx_name = "confirmDelete")]
        type History = super::HistoryRust;

        #[qinvokable]
        fn refresh(self: Pin<&mut History>);

        #[qinvokable]
        fn copy(self: &History, id: &QString) -> bool;

        #[qinvokable]
        fn play(self: Pin<&mut History>, id: &QString);

        #[qinvokable]
        #[cxx_name = "showInFolder"]
        fn show_in_folder(self: &History, id: &QString);

        #[qinvokable]
        #[cxx_name = "saveAudio"]
        fn save_audio(self: &History, id: &QString, to: &QUrl) -> bool;

        #[qinvokable]
        fn remove(self: Pin<&mut History>, id: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "setConfirmDeletePref"]
        fn set_confirm_delete_pref(self: Pin<&mut History>, value: bool);

        // -------------------------------------------------------------------
        // Settings QObject
        // -------------------------------------------------------------------
        #[qobject]
        #[qml_element]
        #[qproperty(QString, shortcut_mode, cxx_name = "shortcutMode")]
        #[qproperty(QString, selected_mic_id, cxx_name = "selectedMicId")]
        #[qproperty(QString, microphones)]
        #[qproperty(bool, mute_media, cxx_name = "muteMedia")]
        #[qproperty(bool, cleanup_enabled, cxx_name = "cleanupEnabled")]
        #[qproperty(QString, cleanup_status, cxx_name = "cleanupStatus")]
        #[qproperty(bool, sound_effects, cxx_name = "soundEffects")]
        #[qproperty(bool, confirm_delete, cxx_name = "confirmDelete")]
        #[qproperty(bool, launch_at_login, cxx_name = "launchAtLogin")]
        #[qproperty(QString, desktop_env, cxx_name = "desktopEnv")]
        #[qproperty(bool, is_kde, cxx_name = "isKde")]
        #[qproperty(QString, push_to_talk_label, cxx_name = "pushToTalkLabel")]
        #[qproperty(QString, hands_free_label, cxx_name = "handsFreeLabel")]
        #[qproperty(QString, paste_last_label, cxx_name = "pasteLastLabel")]
        type Settings = super::SettingsRust;

        #[qinvokable]
        fn load(self: Pin<&mut Settings>);

        #[qinvokable]
        #[cxx_name = "refreshMicrophones"]
        fn refresh_microphones(self: Pin<&mut Settings>);

        #[qinvokable]
        #[cxx_name = "saveShortcutMode"]
        fn save_shortcut_mode(self: Pin<&mut Settings>, mode: &QString);

        #[qinvokable]
        #[cxx_name = "saveSelectedMic"]
        fn save_selected_mic(self: Pin<&mut Settings>, mic_id: &QString);

        #[qinvokable]
        #[cxx_name = "saveMuteMedia"]
        fn save_mute_media(self: Pin<&mut Settings>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "saveCleanup"]
        fn save_cleanup(self: Pin<&mut Settings>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "pollCleanup"]
        fn poll_cleanup(self: Pin<&mut Settings>);

        #[qinvokable]
        #[cxx_name = "saveSoundEffects"]
        fn save_sound_effects(self: Pin<&mut Settings>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "saveConfirmDelete"]
        fn save_confirm_delete(self: Pin<&mut Settings>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "saveLaunchAtLogin"]
        fn save_launch_at_login(self: Pin<&mut Settings>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "openSystemShortcuts"]
        fn open_system_shortcuts(self: &Settings) -> bool;

        // -------------------------------------------------------------------
        // About QObject
        // -------------------------------------------------------------------
        #[qobject]
        #[qml_element]
        #[qproperty(QString, version)]
        #[qproperty(QString, update_status, cxx_name = "updateStatus")]
        #[qproperty(QString, update_message, cxx_name = "updateMessage")]
        #[qproperty(QString, latest_version, cxx_name = "latestVersion")]
        #[qproperty(QString, download_url, cxx_name = "downloadUrl")]
        #[qproperty(QString, release_url, cxx_name = "releaseUrl")]
        type About = super::AboutRust;

        #[qinvokable]
        #[cxx_name = "checkForUpdates"]
        fn check_for_updates(self: Pin<&mut About>);

        #[qinvokable]
        #[cxx_name = "pollUpdate"]
        fn poll_update(self: Pin<&mut About>);

        #[qinvokable]
        #[cxx_name = "openUrl"]
        fn open_url(self: &About, url: &QString);
    }
}

// ---------------------------------------------------------------------------
// History implementation
// ---------------------------------------------------------------------------

pub struct HistoryRust {
    entries: QString,
    playing: QString,
    confirm_delete: bool,
    player: Option<Child>,
    /// What `entries` was built from, newest first.
    entries_cache: Vec<HistoryEntry>,
    /// Modification time of the history directory that `entries_cache` reflects.
    read: Option<SystemTime>,
    config_read: Option<SystemTime>,
}

impl Default for HistoryRust {
    fn default() -> Self {
        let cfg = config::load();
        Self {
            entries: QString::from("[]"),
            playing: QString::default(),
            confirm_delete: cfg.confirm_delete,
            player: None,
            entries_cache: Vec::new(),
            read: None,
            config_read: None,
        }
    }
}

impl HistoryRust {
    /// Looks in memory first. An entry saved since the last refresh is read from disk.
    fn find(&self, id: &QString) -> Option<Cow<'_, HistoryEntry>> {
        let id = id.to_string();
        if let Some(entry) = self.entries_cache.iter().find(|e| e.id == id) {
            return Some(Cow::Borrowed(entry));
        }
        HistoryStore::get_in(&id, &config::history_dir().ok()?).map(Cow::Owned)
    }
}

/// One row of the JSON list parsed by `HistoryPage.qml`.
#[derive(Serialize)]
struct HistoryJsonRow<'a> {
    id: &'a str,
    date: &'a str,
    day: &'a str,
    time: String,
    text: &'a str,
}

fn history_json(entries: &[HistoryEntry], days: &mut DayNameCache) -> String {
    let mut json = String::from("[");
    for (i, entry) in entries.iter().enumerate() {
        if i > 0 {
            json.push(',');
        }
        let date = entry.date_key();
        let row = HistoryJsonRow {
            id: &entry.id,
            date,
            day: days.get(date),
            time: entry.time_string(),
            text: &entry.text,
        };
        json.push_str(&serde_json::to_string(&row).expect("strings always serialize"));
    }
    json.push(']');
    json
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl qobject::History {
    fn refresh(mut self: Pin<&mut Self>) {
        if let Some(player) = self.as_mut().rust_mut().player.as_mut() {
            if !matches!(player.try_wait(), Ok(None)) {
                self.as_mut().rust_mut().player = None;
                self.as_mut().set_playing(QString::default());
            }
        }
        if let Ok(cfg_path) = config::config_path() {
            let cfg_mtime = modified(&cfg_path);
            if self.config_read.is_none() || cfg_mtime != self.config_read {
                self.as_mut().rust_mut().config_read = cfg_mtime;
                let cfg = config::load();
                if self.confirm_delete != cfg.confirm_delete {
                    self.as_mut().set_confirm_delete(cfg.confirm_delete);
                }
            }
        }

        let hist_dir = match config::history_dir() {
            Ok(d) => d,
            Err(_) => return,
        };
        let changed = modified(&hist_dir);
        if self.read.is_some() && changed == self.read {
            return;
        }
        self.as_mut().rust_mut().read = changed;
        self.as_mut().rust_mut().entries_cache = HistoryStore::list_in(&hist_dir);
        self.publish_entries();
    }

    fn publish_entries(self: Pin<&mut Self>) {
        let json = history_json(&self.entries_cache, &mut DayNameCache::new());
        self.set_entries(QString::from(&json));
    }

    fn copy(&self, id: &QString) -> bool {
        let Some(entry) = self.find(id) else {
            return false;
        };
        desktop::copy_to_clipboard_sync(&entry.text)
    }

    fn play(mut self: Pin<&mut Self>, id: &QString) {
        let again = self.playing == *id;
        if let Some(mut player) = self.as_mut().rust_mut().player.take() {
            let _ = player.kill();
            let _ = player.wait();
        }
        if again {
            self.as_mut().set_playing(QString::default());
            return;
        }
        let Some(audio_path) = self.find(id).map(|e| e.audio_path.clone()) else {
            return;
        };
        if !audio_path.exists() {
            return;
        }
        match Command::new("pw-play")
            .arg(&audio_path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(player) => {
                self.as_mut().rust_mut().player = Some(player);
                self.as_mut().set_playing(id.clone());
            }
            Err(e) => config::log_line(&format!("couldn't play recording: {e}")),
        }
    }

    fn show_in_folder(&self, id: &QString) {
        let Some(entry) = self.find(id) else {
            return;
        };
        let url = format!("file://{}", entry.audio_path.display());
        super::runtime().spawn(async move {
            let shown = async {
                let conn = zbus::Connection::session().await?;
                conn.call_method(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    Some("org.freedesktop.FileManager1"),
                    "ShowItems",
                    &(vec![url], ""),
                )
                .await?;
                zbus::Result::Ok(())
            };
            if shown.await.is_err() {
                if let Ok(dir) = config::history_dir() {
                    let _ = Command::new("xdg-open")
                        .arg(dir)
                        .spawn()
                        .map(|mut c| std::thread::spawn(move || c.wait()));
                }
            }
        });
    }

    fn save_audio(&self, id: &QString, to: &QUrl) -> bool {
        let Some(entry) = self.find(id) else {
            return false;
        };
        let dest = to.to_local_file_or_default().to_string();
        !dest.is_empty() && std::fs::copy(&entry.audio_path, dest).is_ok()
    }

    fn remove(mut self: Pin<&mut Self>, id: &QString) -> bool {
        if self.playing == *id {
            self.as_mut().play(&id.clone());
        }
        let Ok(hist_dir) = config::history_dir() else {
            return false;
        };
        let id = id.to_string();
        // Something else, such as a new dictation, may have changed the directory already.
        let current = self.read.is_some() && modified(&hist_dir) == self.read;
        let removed = HistoryStore::delete_in(&id, &hist_dir).is_ok();
        if current && removed {
            self.as_mut().rust_mut().read = modified(&hist_dir);
            self.as_mut().rust_mut().entries_cache.retain(|e| e.id != id);
            self.publish_entries();
        } else {
            self.as_mut().rust_mut().read = None;
            self.refresh();
        }
        removed
    }

    fn set_confirm_delete_pref(mut self: Pin<&mut Self>, value: bool) {
        let mut cfg = config::load();
        cfg.confirm_delete = value;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_confirm_delete(value);
            notify_daemon_reload();
        }
    }
}

impl Drop for HistoryRust {
    fn drop(&mut self) {
        if let Some(player) = &mut self.player {
            let _ = player.kill();
        }
    }
}

// ---------------------------------------------------------------------------
// Settings implementation
// ---------------------------------------------------------------------------

pub struct SettingsRust {
    shortcut_mode: QString,
    selected_mic_id: QString,
    microphones: QString,
    mute_media: bool,
    cleanup_enabled: bool,
    cleanup_status: QString,
    cleanup_result: Arc<Mutex<Option<bool>>>,
    sound_effects: bool,
    confirm_delete: bool,
    launch_at_login: bool,
    desktop_env: QString,
    is_kde: bool,
    push_to_talk_label: QString,
    hands_free_label: QString,
    paste_last_label: QString,
}

impl Default for SettingsRust {
    fn default() -> Self {
        let env = DesktopEnv::detect();
        let cfg = config::load();
        Self {
            shortcut_mode: QString::from(cfg.shortcut_mode.as_str()),
            selected_mic_id: QString::from(cfg.selected_mic_id.as_deref().unwrap_or("")),
            microphones: QString::from("[]"),
            mute_media: cfg.mute_media_while_dictating,
            cleanup_enabled: cfg.cleanup_enabled && cleanup_installed(),
            cleanup_status: QString::default(),
            cleanup_result: Arc::new(Mutex::new(None)),
            sound_effects: cfg.sound_effects_enabled,
            confirm_delete: cfg.confirm_delete,
            launch_at_login: config::is_autostart_enabled(),
            desktop_env: QString::from(env.display_name()),
            is_kde: env == DesktopEnv::KdePlasma,
            push_to_talk_label: QString::from("Ctrl+Space"),
            hands_free_label: QString::from("Ctrl+Shift+Space"),
            paste_last_label: QString::from("Ctrl+Alt+V"),
        }
    }
}

fn cleanup_installed() -> bool {
    config::data_dir().is_ok_and(|dir| yap_core::cleanup::installed(&dir))
}

impl qobject::Settings {
    fn load(mut self: Pin<&mut Self>) {
        let cfg = config::load();
        self.as_mut()
            .set_shortcut_mode(QString::from(cfg.shortcut_mode.as_str()));
        self.as_mut()
            .set_selected_mic_id(QString::from(cfg.selected_mic_id.as_deref().unwrap_or("")));
        self.as_mut()
            .set_mute_media(cfg.mute_media_while_dictating);
        self.as_mut().set_sound_effects(cfg.sound_effects_enabled);
        self.as_mut().set_cleanup_enabled(cfg.cleanup_enabled && cleanup_installed());
        self.as_mut().set_confirm_delete(cfg.confirm_delete);
        self.as_mut()
            .set_launch_at_login(config::is_autostart_enabled());

        self.as_mut().refresh_microphones();

        // Read live KGlobalAccel shortcut bindings from running daemon if available.
        if let Some(json) = super::runtime().block_on(control::get_shortcut_bindings()) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&json) {
                if let Some(s) = val.get("push_to_talk").and_then(|v| v.as_str()) {
                    if !s.is_empty() {
                        self.as_mut().set_push_to_talk_label(QString::from(s));
                    }
                }
                if let Some(s) = val.get("hands_free").and_then(|v| v.as_str()) {
                    if !s.is_empty() {
                        self.as_mut().set_hands_free_label(QString::from(s));
                    }
                }
                if let Some(s) = val.get("paste_last").and_then(|v| v.as_str()) {
                    if !s.is_empty() {
                        self.as_mut().set_paste_last_label(QString::from(s));
                    }
                }
            }
        }
    }

    fn refresh_microphones(mut self: Pin<&mut Self>) {
        let mut items = vec![serde_json::json!({
            "id": "",
            "name": "System Default (Auto)",
            "is_default": false,
        })];
        for dev in audio::list_input_devices() {
            let display = if dev.is_default {
                format!("{} (Default)", dev.name)
            } else {
                dev.name
            };
            items.push(serde_json::json!({
                "id": dev.id,
                "name": display,
                "is_default": dev.is_default,
            }));
        }
        self.as_mut()
            .set_microphones(QString::from(&serde_json::Value::from(items).to_string()));
    }

    fn save_shortcut_mode(mut self: Pin<&mut Self>, mode: &QString) {
        let parsed = ShortcutMode::from_str_lossy(&mode.to_string());
        let mut cfg = config::load();
        cfg.shortcut_mode = parsed;
        if config::save(&cfg).is_ok() {
            self.as_mut()
                .set_shortcut_mode(QString::from(parsed.as_str()));
            notify_daemon_reload();
        }
    }

    fn save_selected_mic(mut self: Pin<&mut Self>, mic_id: &QString) {
        let raw = mic_id.to_string();
        let opt = (!raw.trim().is_empty()).then_some(raw.clone());
        let mut cfg = config::load();
        cfg.selected_mic_id = opt;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_selected_mic_id(QString::from(&raw));
            notify_daemon_reload();
        }
    }

    fn save_mute_media(mut self: Pin<&mut Self>, enabled: bool) {
        let mut cfg = config::load();
        cfg.mute_media_while_dictating = enabled;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_mute_media(enabled);
            notify_daemon_reload();
        }
    }

    fn save_cleanup(mut self: Pin<&mut Self>, enabled: bool) {
        if enabled && !cleanup_installed() {
            self.as_mut().set_cleanup_status(QString::from("downloading"));
            let slot = Arc::clone(&self.cleanup_result);
            super::runtime().spawn(async move {
                let ok = match config::data_dir() {
                    Ok(dir) => yap_core::cleanup::install(dir).await.is_ok(),
                    Err(_) => false,
                };
                if let Ok(mut result) = slot.lock() {
                    *result = Some(ok);
                }
            });
            return;
        }
        let mut cfg = config::load();
        cfg.cleanup_enabled = enabled;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_cleanup_enabled(enabled);
            self.as_mut().set_cleanup_status(QString::default());
            notify_daemon_reload();
        } else {
            self.as_mut().set_cleanup_status(QString::from("Could not save settings."));
        }
    }

    fn poll_cleanup(mut self: Pin<&mut Self>) {
        let result = self.cleanup_result.lock().ok().and_then(|mut g| g.take());
        match result {
            Some(true) => self.save_cleanup(true),
            Some(false) => self.as_mut().set_cleanup_status(QString::from("Download failed. Try again.")),
            None => {}
        }
    }

    fn save_sound_effects(mut self: Pin<&mut Self>, enabled: bool) {
        let mut cfg = config::load();
        cfg.sound_effects_enabled = enabled;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_sound_effects(enabled);
            notify_daemon_reload();
        }
    }

    fn save_confirm_delete(mut self: Pin<&mut Self>, enabled: bool) {
        let mut cfg = config::load();
        cfg.confirm_delete = enabled;
        if config::save(&cfg).is_ok() {
            self.as_mut().set_confirm_delete(enabled);
            notify_daemon_reload();
        }
    }

    fn save_launch_at_login(mut self: Pin<&mut Self>, enabled: bool) {
        if config::set_autostart_enabled(enabled).is_ok() {
            self.as_mut()
                .set_launch_at_login(config::is_autostart_enabled());
        }
    }

    fn open_system_shortcuts(&self) -> bool {
        desktop::open_kde_shortcuts()
    }
}

fn notify_daemon_reload() {
    super::runtime().spawn(async {
        control::reload_config().await;
    });
}

// ---------------------------------------------------------------------------
// About implementation
// ---------------------------------------------------------------------------

enum PendingUpdate {
    Done(Result<UpdateCheckResult, String>),
}

pub struct AboutRust {
    version: QString,
    update_status: QString,
    update_message: QString,
    latest_version: QString,
    download_url: QString,
    release_url: QString,
    pending: Arc<Mutex<Option<PendingUpdate>>>,
}

impl Default for AboutRust {
    fn default() -> Self {
        Self {
            version: QString::from(VERSION),
            update_status: QString::from("idle"),
            update_message: QString::default(),
            latest_version: QString::default(),
            download_url: QString::default(),
            release_url: QString::from(updater::RELEASES_PAGE_URL),
            pending: Arc::new(Mutex::new(None)),
        }
    }
}

impl qobject::About {
    fn check_for_updates(mut self: Pin<&mut Self>) {
        if self.update_status == QString::from("checking") {
            return;
        }
        self.as_mut().set_update_status(QString::from("checking"));
        self.as_mut()
            .set_update_message(QString::from("Checking for updates…"));

        let slot = Arc::clone(&self.pending);
        if let Ok(mut guard) = slot.lock() {
            *guard = None;
        }
        super::runtime().spawn(async move {
            let res = updater::check_for_updates().await.map_err(|e| format!("{e:#}"));
            if let Ok(mut guard) = slot.lock() {
                *guard = Some(PendingUpdate::Done(res));
            }
        });
    }

    fn poll_update(mut self: Pin<&mut Self>) {
        let taken = self.pending.lock().ok().and_then(|mut g| g.take());
        let Some(PendingUpdate::Done(result)) = taken else {
            return;
        };
        match result {
            Ok(UpdateCheckResult::UpToDate { .. }) => {
                self.as_mut().set_update_status(QString::from("up_to_date"));
                self.as_mut()
                    .set_update_message(QString::from("You're up to date"));
            }
            Ok(UpdateCheckResult::Available {
                version,
                download_url,
                release_url,
            }) => {
                self.as_mut().set_latest_version(QString::from(&version));
                self.as_mut()
                    .set_download_url(QString::from(&download_url));
                self.as_mut().set_release_url(QString::from(&release_url));
                self.as_mut().set_update_status(QString::from("available"));
                self.as_mut()
                    .set_update_message(QString::from(&format!("Version {version} is available")));
            }
            Err(err) => {
                self.as_mut().set_update_status(QString::from("error"));
                self.as_mut()
                    .set_update_message(QString::from(&format!("Update check failed: {err}")));
            }
        }
    }

    fn open_url(&self, url: &QString) {
        let u = url.to_string();
        if !u.is_empty() {
            desktop::open_url(&u);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, text: &str) -> HistoryEntry {
        HistoryEntry {
            id: id.into(),
            text: text.into(),
            audio_path: format!("/nowhere/{id}.wav").into(),
            has_audio: true,
        }
    }

    #[test]
    fn history_rows_serialize_for_qml() {
        let mut days = DayNameCache::new();
        assert_eq!(history_json(&[], &mut days), "[]");

        let text = "He said \"hi\"\n\\ नमस्ते 👋";
        let entries = [
            entry("2020-10-06_14-03-22-2", text),
            entry("2020-10-05_09-00-00", ""),
        ];
        let rows: serde_json::Value =
            serde_json::from_str(&history_json(&entries, &mut days)).unwrap();
        assert_eq!(
            rows,
            serde_json::json!([
                {
                    "id": "2020-10-06_14-03-22-2",
                    "date": "2020-10-06",
                    "day": "Tuesday, 6 October 2020",
                    "time": "14:03",
                    "text": text,
                },
                {
                    "id": "2020-10-05_09-00-00",
                    "date": "2020-10-05",
                    "day": "Monday, 5 October 2020",
                    "time": "09:00",
                    "text": "",
                },
            ])
        );
    }
}
