//! `cxx-qt` QObjects exposed to QML under `io.github.mohiwalla.yap`:
//! - `History`: transcription list, fuzzy search, copy, play/stop, show in folder, save audio, delete
//! - `Settings`: shortcuts, microphone picker, audio and paste toggles, autostart
//! - `About`: app version, live GitHub Releases update checker and installer, external links
//!
//! `Models` and `Onboarding` are in files of their own.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::pin::Pin;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::SystemTime;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QUrl};
use serde::Serialize;
use yap_core::fuzzy_search::{self, FuzzyCandidate, FuzzyQuery};
use yap_core::history::{DayNameCache, HistoryEntry, HistoryStore};

use crate::backend::{DesktopEnv, atspi, audio, desktop, shortcut};
use crate::config::{self, ShortcutMode, VERSION};
use crate::control;
use crate::updater::{self, InstallMode, Release, UpdateCheckResult};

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
        // Marks search matches. Set from the theme.
        #[qproperty(QString, highlight_color, cxx_name = "highlightColor")]
        type History = super::HistoryRust;

        #[qinvokable]
        fn refresh(self: Pin<&mut History>);

        // Limits `entries` to those matching `query`, or shows all of them if it is empty.
        #[qinvokable]
        fn search(self: Pin<&mut History>, query: &QString);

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
        #[qproperty(bool, smart_context, cxx_name = "smartContext")]
        // Whether apps let Yap read the text around the caret.
        #[qproperty(bool, context_available, cxx_name = "contextAvailable")]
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
        #[cxx_name = "saveSmartContext"]
        fn save_smart_context(self: Pin<&mut Settings>, enabled: bool);

        // Binds a Qt key press to an action. Returns what is wrong with it, or nothing.
        #[qinvokable]
        #[cxx_name = "bindShortcut"]
        fn bind_shortcut(
            self: Pin<&mut Settings>,
            action: &QString,
            key: i32,
            modifiers: i32,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "refreshShortcuts"]
        fn refresh_shortcuts(self: Pin<&mut Settings>);

        #[qinvokable]
        #[cxx_name = "resetShortcut"]
        fn reset_shortcut(self: Pin<&mut Settings>, action: &QString) -> QString;

        // Lets go of Yap's shortcuts, so that the window receives those keys. Returns what went
        // wrong, or nothing.
        #[qinvokable]
        #[cxx_name = "pauseShortcuts"]
        fn pause_shortcuts(self: &Settings, paused: bool) -> QString;

        #[qinvokable]
        #[cxx_name = "copyText"]
        fn copy_text(self: &Settings, text: &QString) -> bool;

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
        #[qproperty(QString, release_url, cxx_name = "releaseUrl")]
        // "user", "system" or "package", see `InstallMode`.
        #[qproperty(QString, install_mode, cxx_name = "installMode", READ, CONSTANT)]
        #[qproperty(bool, can_install, cxx_name = "canInstall", READ, CONSTANT)]
        type About = super::AboutRust;

        #[qinvokable]
        #[cxx_name = "checkForUpdates"]
        fn check_for_updates(self: Pin<&mut About>);

        #[qinvokable]
        #[cxx_name = "installUpdate"]
        fn install_update(self: Pin<&mut About>);

        #[qinvokable]
        #[cxx_name = "openUrl"]
        fn open_url(self: &About, url: &QString);
    }

    impl cxx_qt::Threading for Settings {}
    impl cxx_qt::Threading for About {}
}

// ---------------------------------------------------------------------------
// History implementation
// ---------------------------------------------------------------------------

pub struct HistoryRust {
    entries: QString,
    playing: QString,
    confirm_delete: bool,
    highlight_color: QString,
    player: Option<Child>,
    /// Everything that `entries` can show, newest first.
    entries_cache: Vec<CachedEntry>,
    query: String,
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
            highlight_color: QString::default(),
            player: None,
            entries_cache: Vec::new(),
            query: String::new(),
            read: None,
            config_read: None,
        }
    }
}

struct CachedEntry {
    entry: HistoryEntry,
    /// The text prepared for searching, made by the first search. Most windows never search.
    candidate: Option<FuzzyCandidate>,
}

impl HistoryRust {
    /// Looks in memory first. An entry saved since the last refresh is read from disk.
    fn find(&self, id: &QString) -> Option<Cow<'_, HistoryEntry>> {
        let id = id.to_string();
        if let Some(entry) = self.entries_cache.iter().find(|e| e.entry.id == id) {
            return Some(Cow::Borrowed(&entry.entry));
        }
        HistoryStore::get_in(&id, &config::history_dir().ok()?).map(Cow::Owned)
    }

    /// Replaces the entries, keeping what was prepared for searching. Transcripts never change.
    fn set_entries_cache(&mut self, entries: Vec<HistoryEntry>) {
        let mut prepared: HashMap<_, _> = self
            .entries_cache
            .drain(..)
            .filter_map(|cached| Some((cached.entry.id, cached.candidate?)))
            .collect();
        self.entries_cache = entries
            .into_iter()
            .map(|entry| CachedEntry {
                candidate: prepared.remove(&entry.id),
                entry,
            })
            .collect();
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
    /// `text` with search matches marked up. Left out without any.
    #[serde(skip_serializing_if = "Option::is_none")]
    html: Option<String>,
}

type Match<'a> = (&'a HistoryEntry, Vec<Range<usize>>);

/// Entries that match `query`, in their original order, with the byte ranges to highlight.
fn search<'a>(entries: &'a mut [CachedEntry], query: &str) -> Vec<Match<'a>> {
    if query.is_empty() {
        return entries.iter().map(|e| (&e.entry, Vec::new())).collect();
    }
    let prepared = FuzzyQuery::new(query);
    let may_match_time = fuzzy_search::is_time_query(query);
    entries
        .iter_mut()
        .filter_map(|CachedEntry { entry, candidate }| {
            let candidate = candidate.get_or_insert_with(|| FuzzyCandidate::new(&entry.text));
            match fuzzy_search::match_prepared(&prepared, candidate) {
                Some(found) => Some((&*entry, found.byte_ranges)),
                None if may_match_time && entry.time_string().contains(query) => {
                    Some((&*entry, Vec::new()))
                }
                None => None,
            }
        })
        .collect()
}

/// Escapes `text` for `Text.StyledText` and marks `ranges`. That format has no background colors.
fn highlighted_html(text: &str, ranges: &[Range<usize>], color: &str) -> String {
    fn escape(html: &mut String, text: &str) {
        for c in text.chars() {
            match c {
                '&' => html.push_str("&amp;"),
                '<' => html.push_str("&lt;"),
                '>' => html.push_str("&gt;"),
                '"' => html.push_str("&quot;"),
                '\n' => html.push_str("<br>"),
                c => html.push(c),
            }
        }
    }
    let mut html = String::with_capacity(text.len() + ranges.len() * 40);
    let mut end = 0;
    for range in ranges {
        escape(&mut html, &text[end..range.start]);
        html.push_str("<font color=\"");
        escape(&mut html, color);
        html.push_str("\"><b>");
        escape(&mut html, &text[range.clone()]);
        html.push_str("</b></font>");
        end = range.end;
    }
    escape(&mut html, &text[end..]);
    html
}

fn history_json(matches: &[Match], color: &str, days: &mut DayNameCache) -> String {
    let mut json = String::from("[");
    for (i, (entry, ranges)) in matches.iter().enumerate() {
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
            html: (!ranges.is_empty()).then(|| highlighted_html(&entry.text, ranges, color)),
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
        let entries = HistoryStore::list_in(&hist_dir);
        self.as_mut().rust_mut().set_entries_cache(entries);
        self.publish_entries();
    }

    fn publish_entries(mut self: Pin<&mut Self>) {
        let json = {
            let mut this = self.as_mut().rust_mut();
            let this = &mut *this;
            let color = this.highlight_color.to_string();
            let matches = search(&mut this.entries_cache, &this.query);
            history_json(&matches, &color, &mut DayNameCache::new())
        };
        self.set_entries(QString::from(&json));
    }

    fn search(mut self: Pin<&mut Self>, query: &QString) {
        let query = query.to_string().trim().to_owned();
        if query != self.query {
            self.as_mut().rust_mut().query = query;
            self.publish_entries();
        }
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
        if dest.is_empty() {
            return false;
        }
        let Ok(raw) = std::fs::read(&entry.audio_path) else {
            return false;
        };
        let Some(pcm) = yap_core::audio_utils::decode_wav_to_pcm_wav(&raw) else {
            return false;
        };
        let dest_path = std::path::Path::new(&dest);
        let parent = dest_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."));
        let tmp = parent.join(format!(
            ".yap-export-{}-{}.tmp",
            std::process::id(),
            entry.id
        ));
        if std::fs::write(&tmp, pcm).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        if std::fs::rename(&tmp, dest_path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        true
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
            self.as_mut().rust_mut().entries_cache.retain(|e| e.entry.id != id);
            self.publish_entries();
        } else {
            self.as_mut().rust_mut().read = None;
            self.refresh();
        }
        removed
    }

    fn set_confirm_delete_pref(mut self: Pin<&mut Self>, value: bool) {
        if config::update(|cfg| cfg.confirm_delete = value).is_ok() {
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
    smart_context: bool,
    context_available: bool,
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
            smart_context: cfg.smart_context_formatting,
            context_available: true,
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
        self.as_mut().set_smart_context(cfg.smart_context_formatting);
        self.as_mut().set_confirm_delete(cfg.confirm_delete);
        self.as_mut()
            .set_launch_at_login(config::is_autostart_enabled());

        self.as_mut().refresh_microphones();

        self.as_mut().refresh_shortcuts();

        let thread = self.qt_thread();
        super::runtime().spawn(async move {
            let available = atspi::is_enabled().await;
            let _ = thread.queue(move |settings| settings.set_context_available(available));
        });
    }

    /// Reads live KGlobalAccel shortcut bindings from the running daemon, if there is one.
    fn refresh_shortcuts(mut self: Pin<&mut Self>) {
        let Some(bindings) = super::runtime()
            .block_on(control::get_shortcut_bindings())
            .and_then(|json| serde_json::from_str::<serde_json::Value>(&json).ok())
        else {
            return;
        };
        let label = |action: &str| QString::from(bindings[action].as_str().unwrap_or_default());
        self.as_mut().set_push_to_talk_label(label("push_to_talk"));
        self.as_mut().set_hands_free_label(label("hands_free"));
        self.as_mut().set_paste_last_label(label("paste_last"));
    }

    fn bind_shortcut(self: Pin<&mut Self>, action: &QString, key: i32, modifiers: i32) -> QString {
        match shortcut::key_code(key, modifiers) {
            Ok(key) => self.change_shortcut(action, Some(key)),
            Err(problem) => QString::from(problem),
        }
    }

    fn reset_shortcut(self: Pin<&mut Self>, action: &QString) -> QString {
        self.change_shortcut(action, None)
    }

    fn change_shortcut(self: Pin<&mut Self>, action: &QString, key: Option<i32>) -> QString {
        let action = action.to_string();
        let changed = super::runtime().block_on(control::bind_shortcut(&action, key));
        self.refresh_shortcuts();
        problem(changed.map(drop))
    }

    fn pause_shortcuts(&self, paused: bool) -> QString {
        problem(super::runtime().block_on(control::pause_shortcuts(paused)))
    }

    fn copy_text(&self, text: &QString) -> bool {
        desktop::copy_to_clipboard_sync(&text.to_string())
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
        if config::update(|cfg| cfg.shortcut_mode = parsed).is_ok() {
            self.as_mut()
                .set_shortcut_mode(QString::from(parsed.as_str()));
            notify_daemon_reload();
        }
    }

    fn save_selected_mic(mut self: Pin<&mut Self>, mic_id: &QString) {
        let raw = mic_id.to_string();
        let opt = (!raw.trim().is_empty()).then_some(raw.clone());
        if config::update(|cfg| cfg.selected_mic_id = opt).is_ok() {
            self.as_mut().set_selected_mic_id(QString::from(&raw));
            notify_daemon_reload();
        }
    }

    fn save_mute_media(mut self: Pin<&mut Self>, enabled: bool) {
        if config::update(|cfg| cfg.mute_media_while_dictating = enabled).is_ok() {
            self.as_mut().set_mute_media(enabled);
            notify_daemon_reload();
        }
    }

    fn save_smart_context(mut self: Pin<&mut Self>, enabled: bool) {
        if config::update(|cfg| cfg.smart_context_formatting = enabled).is_ok() {
            self.as_mut().set_smart_context(enabled);
            notify_daemon_reload();
        }
    }

    fn save_sound_effects(mut self: Pin<&mut Self>, enabled: bool) {
        if config::update(|cfg| cfg.sound_effects_enabled = enabled).is_ok() {
            self.as_mut().set_sound_effects(enabled);
            notify_daemon_reload();
        }
    }

    fn save_confirm_delete(mut self: Pin<&mut Self>, enabled: bool) {
        if config::update(|cfg| cfg.confirm_delete = enabled).is_ok() {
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

/// What QML shows for a result: the error, or nothing.
fn problem(result: anyhow::Result<()>) -> QString {
    result.map_or_else(|e| QString::from(&format!("{e:#}")), |()| QString::default())
}

pub(super) fn notify_daemon_reload() {
    super::runtime().spawn(async {
        control::reload_config().await;
    });
}

// ---------------------------------------------------------------------------
// About implementation
// ---------------------------------------------------------------------------

pub struct AboutRust {
    version: QString,
    /// "idle", "checking", "up_to_date", "available", "installing", "failed" (to install),
    /// "restarting" or "error" (while checking).
    update_status: QString,
    update_message: QString,
    latest_version: QString,
    release_url: QString,
    install_mode: QString,
    can_install: bool,
    release: Option<Release>,
}

impl Default for AboutRust {
    fn default() -> Self {
        let mode: InstallMode = updater::install_mode();
        Self {
            version: QString::from(VERSION),
            update_status: QString::from("idle"),
            update_message: QString::default(),
            latest_version: QString::default(),
            release_url: QString::from(updater::RELEASES_PAGE_URL),
            install_mode: QString::from(mode.as_str()),
            can_install: updater::can_install(&mode),
            release: None,
        }
    }
}

impl qobject::About {
    fn show(mut self: Pin<&mut Self>, status: &str, message: &str) {
        self.as_mut().set_update_message(QString::from(message));
        self.set_update_status(QString::from(status));
    }

    fn is_busy(&self) -> bool {
        ["checking", "installing", "restarting"]
            .into_iter()
            .any(|status| self.update_status == QString::from(status))
    }

    fn check_for_updates(mut self: Pin<&mut Self>) {
        if self.is_busy() {
            return;
        }
        self.as_mut().show("checking", "Checking for updates…");
        let thread = self.qt_thread();
        super::runtime().spawn(async move {
            let result = updater::check_for_updates().await;
            let _ = thread.queue(move |about| about.finish_check(result));
        });
    }

    fn finish_check(mut self: Pin<&mut Self>, result: anyhow::Result<UpdateCheckResult>) {
        match result {
            Ok(UpdateCheckResult::UpToDate { .. }) => self.show("up_to_date", "You're up to date"),
            Ok(UpdateCheckResult::Available(release)) => {
                self.as_mut()
                    .set_latest_version(QString::from(&release.version));
                self.as_mut()
                    .set_release_url(QString::from(&release.release_url));
                let message = format!("Version {} is available", release.version);
                self.as_mut().rust_mut().release = Some(release);
                self.show("available", &message);
            }
            Err(e) => self.show("error", &format!("Update check failed: {e:#}")),
        }
    }

    fn install_update(mut self: Pin<&mut Self>) {
        let Some(release) = self.release.clone().filter(|_| !self.is_busy()) else {
            return;
        };
        self.as_mut().show("installing", "Starting…");
        let thread = self.qt_thread();
        super::runtime().spawn(async move {
            let on_status = {
                let thread = thread.clone();
                move |status: String| {
                    let _ = thread.queue(move |about| about.show("installing", &status));
                }
            };
            let result = match updater::install(release, on_status).await {
                Ok(()) => updater::relaunch().await,
                Err(e) => Err(e),
            };
            let _ = thread.queue(move |about| match result {
                // `Main.qml` closes the window, and the new version opens another.
                Ok(()) => about.show("restarting", "Restarting…"),
                Err(e) => {
                    config::log_line(&format!("update failed: {e:#}"));
                    about.show("failed", &format!("Update failed: {e:#}"));
                }
            });
        });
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

    fn cached(entries: impl IntoIterator<Item = HistoryEntry>) -> Vec<CachedEntry> {
        let cached = |entry| CachedEntry {
            entry,
            candidate: None,
        };
        entries.into_iter().map(cached).collect()
    }

    fn found(entries: &mut [CachedEntry], query: &str) -> Vec<String> {
        let matches = search(entries, query);
        matches.iter().map(|(entry, _)| entry.id.clone()).collect()
    }

    #[test]
    fn history_rows_serialize_for_qml() {
        let mut days = DayNameCache::new();
        assert_eq!(history_json(&[], "", &mut days), "[]");

        let text = "He said \"hi\"\n\\ नमस्ते 👋";
        let mut entries = cached([
            entry("2020-10-06_14-03-22-2", text),
            entry("2020-10-05_09-00-00", ""),
        ]);
        let json = history_json(&search(&mut entries, ""), "", &mut days);
        let rows: serde_json::Value = serde_json::from_str(&json).unwrap();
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
        // Nothing is prepared for searching until someone does.
        assert!(entries.iter().all(|e| e.candidate.is_none()));
    }

    #[test]
    fn search_is_fuzzy_and_keeps_the_newest_first() {
        let mut entries = cached([
            entry("2020-10-07_14-30-00", "Open the pull request"),
            entry("2020-10-06_09-15-00", "Review the GitHub PR, it matters"),
            entry("2020-10-05_18-14-00", "GitHub PR"),
        ]);
        // The best match is the oldest, but dates still come first.
        assert_eq!(
            found(&mut entries, "gh pr"),
            ["2020-10-06_09-15-00", "2020-10-05_18-14-00"]
        );
        assert_eq!(found(&mut entries, "14:30"), ["2020-10-07_14-30-00"]);
        assert_eq!(
            found(&mut entries, "14"),
            ["2020-10-07_14-30-00", "2020-10-05_18-14-00"]
        );
        assert!(found(&mut entries, "zebra").is_empty());
        assert_eq!(found(&mut entries, "").len(), 3);
    }

    #[test]
    fn matches_are_marked_and_the_rest_is_escaped() {
        let html = |text: &str, query: &str| {
            let mut entries = cached([entry("2020-10-07_14-30-00", text)]);
            let matches = search(&mut entries, query);
            highlighted_html(text, &matches[0].1, "#3daee9")
        };
        assert_eq!(
            html("a <b>needle</b> & \"more\"\nनमस्ते", "needle"),
            "a &lt;b&gt;<font color=\"#3daee9\"><b>needle</b></font>&lt;/b&gt; &amp; \
             &quot;more&quot;<br>नमस्ते"
        );
        // Offsets are right after characters of several bytes.
        assert_eq!(
            html("👋 नमस्ते needle", "needle"),
            "👋 नमस्ते <font color=\"#3daee9\"><b>needle</b></font>"
        );
        assert_eq!(highlighted_html("1 < 2", &[], ""), "1 &lt; 2");
    }

    #[test]
    fn refreshing_keeps_prepared_searches() {
        let (old, new) = ("2020-10-05_09-00-00", "2020-10-06_09-00-00");
        let mut history = HistoryRust::default();
        history.entries_cache = cached([entry(old, "needle")]);
        assert_eq!(found(&mut history.entries_cache, "needle"), [old]);
        history.set_entries_cache(vec![entry(new, "needles"), entry(old, "needle")]);
        let prepared = history.entries_cache.iter().map(|e| e.candidate.is_some());
        assert_eq!(prepared.collect::<Vec<_>>(), [false, true]);
        assert_eq!(found(&mut history.entries_cache, "needle"), [new, old]);
    }
}
