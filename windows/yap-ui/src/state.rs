//! Pure-Rust UI state, fuzzy history filtering, and shortcut capture state machine.
//! Free of Win32 calls so every contract and interaction is tested directly on Linux.

use std::collections::HashSet;
use std::ops::Range;

use crate::fuzzy_search::{match_prepared, FuzzyCandidate, FuzzyQuery};
use crate::proto::{
    is_modifier_vk, modifier_flag_for_vk, IpcHistoryEntry, ShortcutBinding, StateSnapshot,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    History,
    Models,
    Settings,
    About,
}

impl Tab {
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "models" => Self::Models,
            "settings" => Self::Settings,
            "about" => Self::About,
            _ => Self::History,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Models => "models",
            Self::Settings => "settings",
            Self::About => "about",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::History => "Yap — History",
            Self::Models => "Yap — Models",
            Self::Settings => "Yap — Settings",
            Self::About => "Yap — About",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutSlot {
    PushToTalk,
    HandsFree,
    PasteLast,
}

impl ShortcutSlot {
    pub fn allows_modifier_only(self) -> bool {
        matches!(self, Self::PushToTalk | Self::HandsFree)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfirmAction {
    DeleteHistory { id: String },
    DeleteModel { id: String, name: String, size_label: String },
    DeleteCleanup,
}

impl ConfirmAction {
    pub fn title(&self) -> String {
        match self {
            Self::DeleteHistory { .. } => "Delete this transcription?".into(),
            Self::DeleteModel { name, .. } => format!("Delete {name}?"),
            Self::DeleteCleanup => "Delete the cleanup model?".into(),
        }
    }

    pub fn body(&self) -> String {
        match self {
            Self::DeleteHistory { .. } => {
                "This removes the transcript and its recording from history.".into()
            }
            Self::DeleteModel { size_label, .. } => {
                format!("This frees {size_label}. You can download it again anytime.")
            }
            Self::DeleteCleanup => {
                "This turns off Clean up dictation. You can download the model again anytime.".into()
            }
        }
    }

    pub fn primary_label(&self) -> &'static str {
        "Delete"
    }

    pub fn show_dont_ask_again(&self) -> bool {
        matches!(self, Self::DeleteHistory { .. })
    }
}

#[derive(Debug, Clone)]
pub enum HistoryRow {
    Header {
        title: String,
        is_first: bool,
    },
    Entry {
        index: usize,
        entry_id: String,
        time_string: String,
        text: String,
        has_audio: bool,
        audio_path: String,
        byte_ranges: Vec<Range<usize>>,
        is_playing: bool,
        is_copied: bool,
    },
}

impl HistoryRow {
    /// UIA ListItem name. `WinUiaHarness` parses transcript rows as `"{HH:MM} {text}"`.
    pub fn uia_name(&self) -> String {
        match self {
            Self::Header { title, .. } => title.clone(),
            Self::Entry {
                time_string, text, ..
            } => format!("{time_string} {text}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub snapshot: StateSnapshot,
    pub history: Vec<IpcHistoryEntry>,
    pub has_state: bool,
    pub active_tab: Tab,
    pub search_query: String,
    pub rows: Vec<HistoryRow>,
    pub selected_history_id: Option<String>,
    pub copied_id: Option<String>,
    pub scroll_y: f32,
    pub max_scroll_y: f32,
    pub hovered_id: Option<String>,
    pub pressed_id: Option<String>,
    pub focused_id: Option<String>,
    pub confirm: Option<ConfirmAction>,
    pub confirm_dont_ask: bool,
    pub capturing_slot: Option<ShortcutSlot>,
    pub capture_preview: String,
    /// Cached per-entry fuzzy candidates rebuilt only when `history` changes.
    candidates: Vec<FuzzyCandidate>,
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            snapshot: StateSnapshot::default(),
            history: Vec::new(),
            has_state: false,
            active_tab: Tab::History,
            search_query: String::new(),
            rows: Vec::new(),
            selected_history_id: None,
            copied_id: None,
            scroll_y: 0.0,
            max_scroll_y: 0.0,
            hovered_id: None,
            pressed_id: None,
            focused_id: None,
            confirm: None,
            confirm_dont_ask: false,
            capturing_slot: None,
            capture_preview: String::new(),
            candidates: Vec::new(),
        }
    }
}

impl AppState {
    pub fn new(initial_tab: Tab) -> Self {
        Self {
            active_tab: initial_tab,
            ..Default::default()
        }
    }

    /// Applies an incoming state snapshot, preserving the existing history when `history` is `None`.
    pub fn apply_snapshot(&mut self, mut snap: StateSnapshot) {
        let history_changed = if let Some(new_history) = snap.history.take() {
            let changed = new_history != self.history;
            self.history = new_history;
            changed
        } else {
            false
        };
        let playing_changed = snap.playing_id != self.snapshot.playing_id;
        self.snapshot = snap;
        self.has_state = true;
        if history_changed {
            self.candidates = self
                .history
                .iter()
                .map(|entry| FuzzyCandidate::new(&entry.text))
                .collect();
            self.rebuild_rows();
        } else if playing_changed {
            self.sync_row_flags();
        }
    }

    pub fn set_search_query(&mut self, query: String) {
        if self.search_query == query {
            return;
        }
        self.search_query = query;
        self.scroll_y = 0.0;
        self.rebuild_rows();
    }

    pub fn set_copied_id(&mut self, id: Option<String>) {
        if self.copied_id == id {
            return;
        }
        self.copied_id = id;
        self.sync_row_flags();
    }

    pub fn set_tab(&mut self, tab: Tab) {
        if self.active_tab == tab {
            return;
        }
        self.active_tab = tab;
        self.scroll_y = 0.0;
        self.max_scroll_y = 0.0;
        self.hovered_id = None;
        self.pressed_id = None;
    }

    pub fn empty_title(&self) -> &'static str {
        if self.search_query.trim().is_empty() {
            "No transcriptions yet"
        } else {
            "No matching transcriptions"
        }
    }

    pub fn empty_hint(&self) -> String {
        if self.search_query.trim().is_empty() {
            let key = self
                .snapshot
                .config
                .push_to_talk
                .as_ref()
                .or(self.snapshot.config.hands_free.as_ref())
                .map(ShortcutBinding::display_string)
                .unwrap_or_else(|| "Right Ctrl".into());
            format!("Hold {key} and speak — your dictations will appear here.")
        } else {
            "Try a different search term.".into()
        }
    }

    pub fn selected_entry(&self) -> Option<&IpcHistoryEntry> {
        let id = self.selected_history_id.as_deref()?;
        self.history.iter().find(|e| e.id == id)
    }

    pub fn move_selection(&mut self, delta: isize) -> Option<String> {
        let entry_ids: Vec<&str> = self
            .rows
            .iter()
            .filter_map(|r| match r {
                HistoryRow::Entry { entry_id, .. } => Some(entry_id.as_str()),
                HistoryRow::Header { .. } => None,
            })
            .collect();
        if entry_ids.is_empty() {
            self.selected_history_id = None;
            return None;
        }
        let next_idx = match self
            .selected_history_id
            .as_deref()
            .and_then(|sel| entry_ids.iter().position(|&id| id == sel))
        {
            Some(cur) => (cur as isize + delta).clamp(0, entry_ids.len() as isize - 1) as usize,
            None => 0,
        };
        let id = entry_ids[next_idx].to_string();
        self.selected_history_id = Some(id.clone());
        Some(id)
    }

    pub fn request_delete_history(&mut self, id: String) -> bool {
        if self.snapshot.config.confirm_delete {
            self.confirm_dont_ask = false;
            self.confirm = Some(ConfirmAction::DeleteHistory { id });
            true
        } else {
            false
        }
    }

    fn sync_row_flags(&mut self) {
        let playing = self.snapshot.playing_id.as_deref();
        let copied = self.copied_id.as_deref();
        for row in &mut self.rows {
            if let HistoryRow::Entry {
                entry_id,
                is_playing,
                is_copied,
                ..
            } = row
            {
                *is_playing = playing == Some(entry_id.as_str());
                *is_copied = copied == Some(entry_id.as_str());
            }
        }
    }

    pub fn rebuild_rows(&mut self) {
        let trimmed = self.search_query.trim();
        let has_query = !trimmed.is_empty();
        let query = has_query.then(|| FuzzyQuery::new(trimmed));

        let mut matched: Vec<(usize, i32, Vec<Range<usize>>)> = Vec::with_capacity(self.history.len());
        if let Some(q) = &query {
            for (idx, candidate) in self.candidates.iter().enumerate() {
                if let Some(found) = match_prepared(q, candidate) {
                    matched.push((idx, found.score, found.byte_ranges));
                }
            }
            matched.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        } else {
            for idx in 0..self.history.len() {
                matched.push((idx, 0, Vec::new()));
            }
        }

        let playing = self.snapshot.playing_id.as_deref();
        let copied = self.copied_id.as_deref();
        self.rows.clear();

        if has_query {
            for (idx, _, ranges) in matched {
                let entry = &self.history[idx];
                self.rows.push(HistoryRow::Entry {
                    index: idx,
                    entry_id: entry.id.clone(),
                    time_string: entry.time_string.clone(),
                    text: entry.text.clone(),
                    has_audio: entry.has_audio,
                    audio_path: entry.audio_path.clone(),
                    byte_ranges: ranges,
                    is_playing: playing == Some(entry.id.as_str()),
                    is_copied: copied == Some(entry.id.as_str()),
                });
            }
        } else {
            let mut last_date = String::new();
            let mut first = true;
            for (idx, _, ranges) in matched {
                let entry = &self.history[idx];
                if entry.date_key != last_date {
                    let title = if entry.day_name.is_empty() {
                        entry.date_key.clone()
                    } else {
                        entry.day_name.clone()
                    };
                    self.rows.push(HistoryRow::Header {
                        title,
                        is_first: first,
                    });
                    last_date = entry.date_key.clone();
                    first = false;
                }
                self.rows.push(HistoryRow::Entry {
                    index: idx,
                    entry_id: entry.id.clone(),
                    time_string: entry.time_string.clone(),
                    text: entry.text.clone(),
                    has_audio: entry.has_audio,
                    audio_path: entry.audio_path.clone(),
                    byte_ranges: ranges,
                    is_playing: playing == Some(entry.id.as_str()),
                    is_copied: copied == Some(entry.id.as_str()),
                });
            }
        }

        if let Some(sel) = self.selected_history_id.as_deref() {
            let still_visible = self
                .rows
                .iter()
                .any(|r| matches!(r, HistoryRow::Entry { entry_id, .. } if entry_id == sel));
            if !still_visible {
                self.selected_history_id = None;
            }
        }
    }
}

/// Platform-free state machine mirroring `ShortcutCapture.cs`.
#[derive(Debug, Default)]
pub struct ShortcutCaptureCore {
    allow_modifier_only: bool,
    pressed: HashSet<u16>,
    seen_modifiers: HashSet<u16>,
    candidate: Option<ShortcutBinding>,
    peak_modifiers: u32,
    cancelled: bool,
    finished: bool,
}

impl ShortcutCaptureCore {
    pub fn new(allow_modifier_only: bool) -> Self {
        Self {
            allow_modifier_only,
            ..Default::default()
        }
    }

    pub fn physical_vk(vk: u16, scan: u32, extended: bool) -> Option<u16> {
        match vk {
            // AltGr emits a synthetic Left Ctrl with scan code 0x21D.
            0x11 | 0xA2 if scan == 0x21D => None,
            0x11 => Some(if extended { 0xA3 } else { 0xA2 }),
            0x12 => Some(if extended { 0xA5 } else { 0xA4 }),
            0x10 => Some(if scan == 0x36 { 0xA1 } else { 0xA0 }),
            _ => Some(vk),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn modifiers(&self) -> u32 {
        self.peak_modifiers
    }

    pub fn binding(&self) -> Option<&ShortcutBinding> {
        if self.cancelled {
            None
        } else {
            self.candidate.as_ref()
        }
    }

    pub fn contains_pressed(&self, vk: u16) -> bool {
        self.pressed.contains(&vk)
    }

    pub fn handle_key(&mut self, vk: u16, down: bool) -> bool {
        if self.finished {
            return false;
        }
        let changed = if down {
            self.pressed.insert(vk)
        } else {
            self.pressed.remove(&vk)
        };
        if !changed {
            return false;
        }

        let prev_preview = self.peak_modifiers;
        let current_mods = self
            .pressed
            .iter()
            .fold(0u32, |acc, &k| acc | modifier_flag_for_vk(k));

        if down {
            if vk == 0x1B && current_mods == 0 {
                self.cancelled = true;
            } else if self
                .candidate
                .as_ref()
                .is_none_or(|c| c.is_modifier_only)
            {
                if !is_modifier_vk(vk) {
                    self.candidate = Some(ShortcutBinding {
                        vk_code: vk,
                        modifiers: current_mods,
                        is_modifier_only: false,
                    });
                    self.peak_modifiers = current_mods;
                } else {
                    self.seen_modifiers.insert(vk);
                    self.peak_modifiers |= current_mods | modifier_flag_for_vk(vk);
                    if self.allow_modifier_only {
                        if self.peak_modifiers.count_ones() >= 2 {
                            self.candidate = Some(ShortcutBinding {
                                vk_code: 0,
                                modifiers: self.peak_modifiers,
                                is_modifier_only: true,
                            });
                        } else if self.seen_modifiers.len() == 1 {
                            self.candidate = Some(ShortcutBinding {
                                vk_code: vk,
                                modifiers: 0,
                                is_modifier_only: true,
                            });
                        } else {
                            self.candidate = None;
                        }
                    }
                }
            }
        }

        if self.pressed.is_empty() {
            if self.candidate.is_some() || self.cancelled {
                self.finished = true;
            } else {
                self.peak_modifiers = 0;
                self.seen_modifiers.clear();
            }
        }

        self.finished || prev_preview != self.peak_modifiers
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{
        resolve_pipe_name, AppConfig, ClientMsg, ServerMessage, MOD_ALT, MOD_CTRL, MOD_SHIFT,
    };
    use serde_json::Value;

    fn golden(name: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(name);
        std::fs::read_to_string(&path)
            .or_else(|_| {
                std::fs::read_to_string(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../YapUI.Tests/Golden")
                        .join(name),
                )
            })
            .unwrap()
    }

    #[test]
    fn pipe_name_resolves_default_and_strips_prefix() {
        assert_eq!(resolve_pipe_name(None), "io.github.mohiwalla.yap.ui");
        assert_eq!(resolve_pipe_name(Some("   ")), "io.github.mohiwalla.yap.ui");
        assert_eq!(resolve_pipe_name(Some(r"\\.\pipe\custom")), "custom");
        assert_eq!(resolve_pipe_name(Some("custom")), "custom");
    }

    #[test]
    fn state_golden_deserializes_and_preserves_or_clears_history() {
        let msg: ServerMessage = serde_json::from_str(&golden("state.json")).unwrap();
        assert_eq!(msg.msg_type.as_deref(), Some("state"));
        let mut ui = AppState::new(Tab::History);
        ui.apply_snapshot(msg.state.clone());
        assert_eq!(ui.history.len(), 1);
        assert_eq!(ui.history[0].text, "naïve 日本語 😀");
        assert_eq!(ui.snapshot.models.len(), 4);
        assert_eq!(ui.snapshot.devices.len(), 1);
        assert_eq!(ui.snapshot.version, "1.2.3");
        assert_eq!(ui.snapshot.update_state.kind, "available");

        // Omitted history preserves list.
        let mut omitted = msg.state.clone();
        omitted.history = None;
        omitted.playing_id = None;
        ui.apply_snapshot(omitted);
        assert_eq!(ui.history.len(), 1);
        assert_eq!(ui.snapshot.playing_id, None);

        // Empty array explicitly clears history.
        let mut cleared = msg.state;
        cleared.history = Some(Vec::new());
        ui.apply_snapshot(cleared);
        assert!(ui.history.is_empty());
        assert!(ui.rows.is_empty());
    }

    #[test]
    fn client_messages_match_golden_contract() {
        let config = AppConfig {
            hands_free: None,
            fallback_model: Some("parakeet-v2".into()),
            ..Default::default()
        };
        let actual: Vec<Value> = [
            ClientMsg::GetState,
            ClientMsg::SetConfig { config: &config },
            ClientMsg::ShortcutCapture { capturing: true },
            ClientMsg::RefreshDevices,
            ClientMsg::PlayAudio { path: r"C:\clip.wav" },
            ClientMsg::StopAudio,
            ClientMsg::CopyText { text: "naïve \"日本語\"\n😀" },
            ClientMsg::DeleteHistory { id: "2026-10-06_14-03-22" },
            ClientMsg::ExportAudio {
                id: "2026-10-06_14-03-22",
                dest_path: r"C:\out.wav",
            },
            ClientMsg::DownloadModel {
                id: "parakeet-v3",
                select_when_ready: true,
            },
            ClientMsg::CancelModelDownload { id: "parakeet-v3" },
            ClientMsg::DeleteModel { id: "parakeet-v3" },
            ClientMsg::CancelCleanupDownload,
            ClientMsg::DeleteCleanupModel,
            ClientMsg::CheckUpdates,
            ClientMsg::InstallUpdate,
            ClientMsg::SetLaunchAtLogin { enabled: true },
            ClientMsg::CompleteOnboarding { open_settings: false },
        ]
        .into_iter()
        .map(|m| serde_json::from_str(&m.to_json_line()).unwrap())
        .collect();
        let expected: Vec<Value> = serde_json::from_str(&golden("client_messages.json")).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn fuzzy_search_matches_golden_cases() {
        let cases: Vec<Value> = serde_json::from_str(&golden("fuzzy_search.json")).unwrap();
        for case in cases {
            let query = case["query"].as_str().unwrap();
            let text = case["text"].as_str().unwrap();
            let found = crate::fuzzy_search::fuzzy_match(query, text);
            assert_eq!(
                found.as_ref().map(|m| m.score),
                case["score"].as_i64().map(|v| v as i32),
                "score mismatch for {query:?} / {text:?}"
            );
            let actual_ranges: Option<Vec<[usize; 2]>> = found
                .map(|m| m.utf16_ranges.iter().map(|r| [r.start, r.end]).collect());
            let expected_ranges: Option<Vec<[usize; 2]>> = case["ranges"].as_array().map(|arr| {
                arr.iter()
                    .map(|pair| [pair[0].as_u64().unwrap() as usize, pair[1].as_u64().unwrap() as usize])
                    .collect()
            });
            assert_eq!(actual_ranges, expected_ranges, "range mismatch for {query:?} / {text:?}");
        }
    }

    #[test]
    fn history_rows_use_uia_name_contract_and_filter() {
        let mut ui = AppState::new(Tab::History);
        let mut snap = StateSnapshot::default();
        snap.history = Some(vec![
            IpcHistoryEntry {
                id: "1".into(),
                text: "Do not run --force without 3 backups at 10.30.".into(),
                date_key: "2026-10-06".into(),
                time_string: "10:00".into(),
                day_name: "Today".into(),
                has_audio: true,
                ..Default::default()
            },
            IpcHistoryEntry {
                id: "2".into(),
                text: "And then deploy it.".into(),
                date_key: "2026-10-06".into(),
                time_string: "10:01".into(),
                day_name: "Today".into(),
                has_audio: true,
                ..Default::default()
            },
        ]);
        ui.apply_snapshot(snap);
        assert_eq!(ui.rows.len(), 3); // header + 2 entries
        assert_eq!(ui.rows[0].uia_name(), "Today");
        assert_eq!(ui.rows[2].uia_name(), "10:01 And then deploy it.");

        ui.set_search_query("dply".into());
        assert_eq!(ui.rows.len(), 1);
        assert_eq!(ui.rows[0].uia_name(), "10:01 And then deploy it.");

        ui.set_search_query("zzzz".into());
        assert!(ui.rows.is_empty());
        assert_eq!(ui.empty_title(), "No matching transcriptions");

        ui.set_search_query(String::new());
        assert_eq!(ui.rows.len(), 3);
    }

    #[test]
    fn shortcut_capture_handles_modifiers_chords_altgr_and_escape() {
        assert_eq!(ShortcutCaptureCore::physical_vk(0x11, 0x21D, false), None);
        assert_eq!(ShortcutCaptureCore::physical_vk(0x11, 0x1D, true), Some(0xA3));
        assert_eq!(ShortcutCaptureCore::physical_vk(0x10, 0x36, false), Some(0xA1));

        let mut cap = ShortcutCaptureCore::new(true);
        assert!(cap.handle_key(0xA3, true));
        assert!(cap.handle_key(0xA3, false));
        assert!(cap.is_finished());
        assert_eq!(
            cap.binding(),
            Some(&ShortcutBinding {
                vk_code: 0xA3,
                modifiers: 0,
                is_modifier_only: true
            })
        );

        let mut chord = ShortcutCaptureCore::new(true);
        chord.handle_key(0xA2, true);
        chord.handle_key(0xA0, true);
        chord.handle_key(0xA2, false);
        chord.handle_key(0xA0, false);
        assert_eq!(chord.binding().unwrap().modifiers, MOD_CTRL | MOD_SHIFT);
        assert!(chord.binding().unwrap().is_modifier_only);

        let mut combo = ShortcutCaptureCore::new(false);
        combo.handle_key(0xA2, true);
        combo.handle_key(0xA4, true);
        combo.handle_key(0x56, true);
        combo.handle_key(0x56, false);
        combo.handle_key(0xA4, false);
        combo.handle_key(0xA2, false);
        assert_eq!(
            combo.binding(),
            Some(&ShortcutBinding {
                vk_code: 0x56,
                modifiers: MOD_CTRL | MOD_ALT,
                is_modifier_only: false
            })
        );

        let mut esc = ShortcutCaptureCore::new(true);
        esc.handle_key(0x1B, true);
        esc.handle_key(0x1B, false);
        assert!(esc.is_finished());
        assert_eq!(esc.binding(), None);
    }
}
