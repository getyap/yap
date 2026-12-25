//! Carries out the commands of `yap.exe --test-cmd`. See `test_control.rs`.
//!
//! Each command goes through the same code as the shortcut, tray item or window control it stands
//! for, so the tests exercise the real app.

use std::path::PathBuf;

use serde_json::{json, Value};
use yap_core::config::AppConfig;
use yap_core::fuzzy_search::{match_prepared, FuzzyCandidate, FuzzyQuery};
use yap_core::history::HistoryStore;
use yap_core::hud_render::HudFailure;
use yap_core::local_asr::{self, TranscriptionModelId};
use yap_core::shortcut::YapEvent;

use super::{AppController, DictationState};
use crate::paths;
use crate::test_control::{self, failure, TestRequest};
use crate::test_seams;
use crate::ui_ipc::handle_client_msg;
use crate::ui_proto::{ClientMsg, MainTab};
use crate::ui_window::UiAction;
use crate::updater::CURRENT_VERSION;

impl AppController {
    pub(super) fn handle_test_request(&mut self, request: TestRequest) {
        let reply = self
            .run_test_command(&request.command)
            .unwrap_or_else(failure);
        let _ = request.reply.send(reply);
    }

    fn run_test_command(&mut self, command: &Value) -> Result<Value, String> {
        let text = |key: &str| command[key].as_str();
        match text("cmd").ok_or("missing \"cmd\"")? {
            "start_recording" => {
                self.handle_event(if command["hands_free"] == true {
                    YapEvent::ToggleHandsFree
                } else {
                    YapEvent::StartHold
                });
            }
            "stop_recording" => self.handle_event(YapEvent::Stop),
            "cancel" => self.handle_event(YapEvent::Dismiss),
            "retry" => self.handle_event(YapEvent::Retry),
            "paste_last" => self.handle_event(YapEvent::PasteLast),
            "copy_last" => self.handle_event(YapEvent::CopyLast),
            "set_wav" => test_seams::set_audio(text("path").map(PathBuf::from)),
            "set_fault" => test_seams::set_faults(text("fault").unwrap_or_default())?,
            "set_config" => {
                let config = merged_config(&self.config, &command["config"])?;
                self.handle_ui(UiAction::ConfigChanged(config.clone()));
                self.ui.set_config(config);
                self.sync_ui_ipc();
            }
            "open_window" => {
                match text("tab") {
                    Some("onboarding") => self.open_onboarding_window(),
                    tab => self.open_main_window(tab.map(parse_tab).transpose()?),
                }
                let native = self.ui.is_main_open();
                return Ok(json!({ "ok": true, "ui": if native { "win32" } else { "winui3" } }));
            }
            "close_window" => {
                self.ui_ipc.close_ui();
                self.ui.hide_all();
            }
            // Any message that `YapUI.exe` can send, such as `delete_history` or `export_audio`.
            "ui" => {
                let msg: ClientMsg = serde_json::from_value(command["msg"].clone())
                    .map_err(|err| format!("bad \"msg\": {err}"))?;
                handle_client_msg(msg, &self.dispatcher);
            }
            "model_files" => {
                let id = text("id").and_then(TranscriptionModelId::from_id);
                let model = id.and_then(local_asr::descriptor).ok_or("unknown model")?;
                let dir = local_asr::model_dir(&self.data_dir, model.id);
                let files: Vec<_> = model.files.iter().map(|f| dir.join(f.filename)).collect();
                return Ok(json!({
                    "ok": true,
                    "downloaded": local_asr::is_downloaded(&self.data_dir, model.id),
                    "files": files,
                }));
            }
            "search_history" => return Ok(search_history(text("query").unwrap_or_default())),
            "get_config" => return Ok(json!({ "ok": true, "config": self.config })),
            "status" => return Ok(self.test_status()),
            "quit" => self.handle_event(YapEvent::Quit),
            other => return Err(format!("unknown command \"{other}\"")),
        }
        Ok(json!({ "ok": true, "state": self.state_name() }))
    }

    fn state_name(&self) -> &'static str {
        match self.state {
            DictationState::Idle => "idle",
            DictationState::Recording { hands_free: false } => "recording",
            DictationState::Recording { hands_free: true } => "recording_hands_free",
            DictationState::Transcribing => "transcribing",
            DictationState::Failed(HudFailure::NoSpeech) => "failed_no_speech",
            DictationState::Failed(HudFailure::Cancelled) => "failed_cancelled",
            DictationState::Failed(HudFailure::Error) => "failed_error",
        }
    }

    fn test_status(&self) -> Value {
        json!({
            "ok": true,
            "version": CURRENT_VERSION,
            "pid": std::process::id(),
            "state": self.state_name(),
            "can_retry": self.failed_samples.is_some(),
            "last_transcript": self.last_transcript,
            // Counted on disk: the app itself only loads the history for an open window.
            "history_count": HistoryStore::list_in(&paths::history_dir()).len(),
            "window_open": self.ui_ready || self.ui.is_main_open(),
            "winui_connected": self.ui_ready,
            "shortcuts_installed": self.shortcuts.is_some(),
            "microphones": self.audio_devices.as_ref().map_or(0, |m| m.devices().len()),
            "audio_source": test_seams::audio_source(),
            "faults": test_seams::active_faults(),
            "data_dir": self.data_dir,
            "rss_kb": test_control::rss_kb(),
            "handles": test_control::handle_count(),
            "threads": test_control::thread_count(),
        })
    }
}

fn parse_tab(name: &str) -> Result<MainTab, String> {
    [MainTab::History, MainTab::Models, MainTab::Settings, MainTab::About]
        .into_iter()
        .find(|tab| crate::ui_proto::UiTarget::Main(*tab).name() == name)
        .ok_or_else(|| format!("unknown tab \"{name}\""))
}

/// `config` with the fields of `changes` replaced.
fn merged_config(config: &AppConfig, changes: &Value) -> Result<AppConfig, String> {
    let mut merged = serde_json::to_value(config).map_err(|err| err.to_string())?;
    let changes = changes.as_object().ok_or("\"config\" must be an object")?;
    for (key, value) in changes {
        let field = merged
            .get_mut(key)
            .ok_or_else(|| format!("unknown setting \"{key}\""))?;
        *field = value.clone();
    }
    serde_json::from_value(merged).map_err(|err| err.to_string())
}

/// Saved transcripts that match, newest first, with the UTF-16 ranges to highlight.
fn search_history(query: &str) -> Value {
    let query = FuzzyQuery::new(query);
    let matches: Vec<_> = HistoryStore::list_in(&paths::history_dir())
        .into_iter()
        .filter_map(|entry| {
            let found = match_prepared(&query, &FuzzyCandidate::new(&entry.text))?;
            Some(json!({
                "id": entry.id,
                "text": entry.text,
                "score": found.score,
                "ranges": found.utf16_ranges.iter().map(|r| [r.start, r.end]).collect::<Vec<_>>(),
                "matched": found
                    .byte_ranges
                    .iter()
                    .map(|r| &entry.text[r.clone()])
                    .collect::<Vec<_>>(),
            }))
        })
        .collect();
    json!({ "ok": true, "matches": matches })
}
