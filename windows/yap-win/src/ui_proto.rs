//! JSON messages between `yap.exe` and `YapUI.exe`. `windows/YapUI/Models.cs` mirrors them.
//!
//! Free of Win32 calls, so the format can be tested on any platform.

#![cfg_attr(not(windows), allow(dead_code))]

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use yap_core::config::AppConfig;
use yap_core::local_asr::{self, ModelDescriptor};

use crate::downloads::{Download, ModelDownloads};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MainTab {
    History,
    Models,
    Settings,
    About,
}

/// A companion window that can be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTarget {
    Onboarding,
    Main(MainTab),
}

impl UiTarget {
    pub fn name(self) -> &'static str {
        match self {
            UiTarget::Onboarding => "onboarding",
            UiTarget::Main(MainTab::History) => "history",
            UiTarget::Main(MainTab::Models) => "models",
            UiTarget::Main(MainTab::Settings) => "settings",
            UiTarget::Main(MainTab::About) => "about",
        }
    }
}

// The outgoing messages borrow from the controller, so a snapshot of a long history is
// serialized without first copying every transcript.

#[derive(Debug, Serialize)]
pub struct IpcDevice<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub is_default: bool,
}

#[derive(Debug, Serialize)]
pub struct IpcHistoryEntry<'a> {
    pub id: &'a str,
    pub text: &'a str,
    pub audio_path: Cow<'a, str>,
    pub has_audio: bool,
    pub date_key: &'a str,
    pub time_string: String,
    pub day_name: String,
}

#[derive(Debug, Serialize)]
pub struct IpcModel<'a> {
    id: &'static str,
    name: &'static str,
    tagline: &'static str,
    description: &'static str,
    size_label: String,
    languages: String,
    license: &'static str,
    repo_url: &'static str,
    recommended: bool,
    status: &'static str,
    progress: f32,
    error: Option<&'a str>,
    installed_bytes: u64,
    folder_path: String,
}

impl<'a> IpcModel<'a> {
    fn new(data_dir: &Path, model: &'static ModelDescriptor, download: Option<&'a Download>) -> Self {
        let installed = local_asr::is_downloaded(data_dir, model.id);
        Self {
            id: model.id.as_str(),
            name: model.name,
            tagline: model.tagline,
            description: model.description,
            size_label: format!("~{}", model.size_label),
            languages: model.languages.join(", "),
            license: model.license,
            repo_url: model.repo_url,
            recommended: model.recommended,
            status: download.map_or_else(
                || Download::default().status(installed),
                |download| download.status(installed),
            ),
            progress: download.map_or(0.0, Download::progress),
            error: download.and_then(Download::error),
            installed_bytes: local_asr::installed_bytes(data_dir, model.id),
            folder_path: local_asr::model_dir(data_dir, model.id)
                .to_string_lossy()
                .into_owned(),
        }
    }
}

/// Every on-device model, in display order.
pub fn map_models<'a>(data_dir: &Path, downloads: &'a ModelDownloads) -> Vec<IpcModel<'a>> {
    local_asr::MODELS
        .iter()
        .map(|model| IpcModel::new(data_dir, model, downloads.get(model.id)))
        .collect()
}

/// `cleanup_status` as companions before `cleanup_state` read it.
pub fn legacy_cleanup_status(download: &Download) -> &str {
    if download.is_active() {
        "downloading"
    } else {
        download.error().unwrap_or("")
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcUpdateState<'a> {
    Idle,
    Checking,
    UpToDate { version: &'a str },
    Available { version: &'a str, html_url: &'a str, notes: &'a str },
    Installing { message: &'a str },
    Failed { message: &'a str },
}

#[derive(Debug, Serialize)]
pub struct StateSnapshot<'a> {
    pub config: &'a AppConfig,
    pub cleanup_status: &'a str,
    pub cleanup_state: &'a str,
    pub cleanup_progress: f32,
    pub cleanup_error: Option<&'a str>,
    pub cleanup_folder_path: String,
    pub models: Vec<IpcModel<'a>>,
    pub launch_at_login: bool,
    pub version: &'a str,
    pub devices: Vec<IpcDevice<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<IpcHistoryEntry<'a>>>,
    pub playing_id: Option<&'a str>,
    pub update_state: IpcUpdateState<'a>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg<'a> {
    State(StateSnapshot<'a>),
    Navigate { target: &'a str },
    Close,
}

impl ServerMsg<'_> {
    /// One newline-terminated JSON line.
    pub fn to_line(&self) -> Option<Arc<String>> {
        let mut line = serde_json::to_string(self).ok()?;
        line.push('\n');
        Some(Arc::new(line))
    }
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    GetState,
    SetConfig { config: AppConfig },
    ShortcutCapture { capturing: bool },
    RefreshDevices,
    PlayAudio { path: String },
    StopAudio,
    CopyText { text: String },
    DeleteHistory { id: String },
    ExportAudio { id: String, dest_path: String },
    DownloadModel { id: String, select_when_ready: bool },
    CancelModelDownload { id: String },
    DeleteModel { id: String },
    CancelCleanupDownload,
    DeleteCleanupModel,
    CheckUpdates,
    InstallUpdate,
    SetLaunchAtLogin { enabled: bool },
    CompleteOnboarding { open_settings: bool },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloads::Outcome;
    use serde_json::{json, Value};
    use yap_core::local_asr::TranscriptionModelId;

    #[test]
    fn target_names() {
        assert_eq!(UiTarget::Main(MainTab::Models).name(), "models");
        assert_eq!(UiTarget::Main(MainTab::History).name(), "history");
        assert_eq!(UiTarget::Onboarding.name(), "onboarding");
    }

    #[test]
    fn state_has_every_field_the_companion_reads() {
        let dir = std::env::temp_dir().join("yap-win-no-models-here");
        let config = AppConfig::default();
        let mut downloads = ModelDownloads::default();
        let cohere = downloads.entry(TranscriptionModelId::CohereTranscribe2Nano);
        cohere.start(true);
        cohere.set_progress(0.5, false);
        let v3 = downloads.entry(TranscriptionModelId::ParakeetV3);
        v3.start(false);
        v3.finish(Outcome::Failed("No connection".into()));
        let v2 = downloads.entry(TranscriptionModelId::ParakeetV2);
        v2.start(false);
        v2.set_progress(0.95, true);

        let line = ServerMsg::State(StateSnapshot {
            config: &config,
            cleanup_status: "",
            cleanup_state: "not_downloaded",
            cleanup_progress: 0.0,
            cleanup_error: None,
            cleanup_folder_path: "models".into(),
            models: map_models(&dir, &downloads),
            launch_at_login: false,
            version: "1.0.0",
            devices: Vec::new(),
            history: Some(Vec::new()),
            playing_id: None,
            update_state: IpcUpdateState::Idle,
        })
        .to_line()
        .unwrap();
        assert!(line.ends_with('\n') && line.matches('\n').count() == 1);
        let state: Value = serde_json::from_str(&line).unwrap();

        assert_eq!(state["type"], "state");
        assert_eq!(state["config"]["transcription_model"], "cloud");
        assert_eq!(state["cleanup_status"], "");
        assert_eq!(state["cleanup_state"], "not_downloaded");
        assert_eq!(state["cleanup_progress"], 0.0);
        assert_eq!(state["cleanup_error"], Value::Null);
        assert_eq!(state["cleanup_folder_path"], "models");
        assert_eq!(state["update_state"]["kind"], "idle");

        let folder = dir.join("models").join("cohere-transcribe-2-nano");
        let descriptor = local_asr::descriptor(TranscriptionModelId::CohereTranscribe2Nano).unwrap();
        assert_eq!(
            state["models"][1],
            json!({
                "id": "cohere-transcribe-2-nano",
                "name": "Cohere Transcribe 2.0 Nano",
                "tagline": descriptor.tagline,
                "description": descriptor.description,
                "size_label": "~489 MB",
                "languages": descriptor.languages.join(", "),
                "license": "Apache 2.0",
                "repo_url": descriptor.repo_url,
                "recommended": false,
                "status": "downloading",
                "progress": 0.5,
                "error": null,
                "installed_bytes": 0,
                "folder_path": folder.to_str().unwrap(),
            })
        );
        let statuses: Vec<_> = state["models"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| (m["id"].as_str().unwrap(), m["status"].as_str().unwrap()))
            .collect();
        assert_eq!(
            statuses,
            [
                ("parakeet-ultra", "not_downloaded"),
                ("cohere-transcribe-2-nano", "downloading"),
                ("parakeet-v3", "failed"),
                ("parakeet-v2", "preparing"),
            ]
        );
        assert_eq!(state["models"][2]["error"], "No connection");
    }

    #[test]
    fn older_companions_still_understand_the_cleanup_status() {
        let mut cleanup = Download::default();
        assert_eq!(legacy_cleanup_status(&cleanup), "");
        cleanup.start(true);
        assert_eq!(legacy_cleanup_status(&cleanup), "downloading");
        cleanup.finish(Outcome::Failed("Download failed. Try again.".into()));
        assert_eq!(legacy_cleanup_status(&cleanup), "Download failed. Try again.");
    }

    #[test]
    fn client_messages_parse() {
        let parse = |json: &str| serde_json::from_str::<ClientMsg>(json).unwrap();
        let id = || "parakeet-v3".to_string();
        assert_eq!(
            parse(r#"{"type":"download_model","id":"parakeet-v3","select_when_ready":true}"#),
            ClientMsg::DownloadModel { id: id(), select_when_ready: true }
        );
        assert_eq!(
            parse(r#"{"type":"cancel_model_download","id":"parakeet-v3"}"#),
            ClientMsg::CancelModelDownload { id: id() }
        );
        assert_eq!(
            parse(r#"{"type":"delete_model","id":"parakeet-v3"}"#),
            ClientMsg::DeleteModel { id: id() }
        );
        assert_eq!(
            parse(r#"{"type":"cancel_cleanup_download"}"#),
            ClientMsg::CancelCleanupDownload
        );
        assert_eq!(
            parse(r#"{"type":"delete_cleanup_model"}"#),
            ClientMsg::DeleteCleanupModel
        );
        assert_eq!(
            parse(r#"{"type":"export_audio","id":"2026-10-06_14-03-22","dest_path":"C:\\a.wav"}"#),
            ClientMsg::ExportAudio {
                id: "2026-10-06_14-03-22".into(),
                dest_path: r"C:\a.wav".into(),
            }
        );
        // A config from before the Models tab keeps using the cloud.
        assert_eq!(
            parse(r#"{"type":"set_config","config":{}}"#),
            ClientMsg::SetConfig { config: AppConfig::default() }
        );
    }
}
