//! Wire protocol between `yap.exe` and `YapUI.exe`.
//!
//! Kept dependency-free (only `serde` + `serde_json`) so `YapUI.exe` stays tiny and compiles in
//! seconds without pulling in `yap-core`'s inference/network stack. Golden JSON tests in `state.rs`
//! lock this format to `yap-win`'s `ui_proto.rs`.

use serde::{Deserialize, Serialize};

pub const DEFAULT_PIPE_NAME: &str = "io.github.mohiwalla.yap.ui";
pub const CLOUD_MODEL_ID: &str = "cloud";

pub const MOD_CTRL: u32 = 1 << 0;
pub const MOD_ALT: u32 = 1 << 1;
pub const MOD_SHIFT: u32 = 1 << 2;
pub const MOD_WIN: u32 = 1 << 3;

pub fn resolve_pipe_name(configured: Option<&str>) -> String {
    const PREFIX: &str = r"\\.\pipe\";
    let trimmed = configured.unwrap_or("").trim();
    let stripped = trimmed.strip_prefix(PREFIX).unwrap_or(trimmed);
    if stripped.is_empty() {
        DEFAULT_PIPE_NAME.to_string()
    } else {
        stripped.to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutBinding {
    pub vk_code: u16,
    pub modifiers: u32,
    pub is_modifier_only: bool,
}

impl ShortcutBinding {
    pub fn default_push_to_talk() -> Self {
        Self {
            vk_code: 0xA3,
            modifiers: 0,
            is_modifier_only: true,
        }
    }

    pub fn default_hands_free() -> Self {
        Self {
            vk_code: 0x20,
            modifiers: MOD_CTRL,
            is_modifier_only: false,
        }
    }

    pub fn default_paste_last() -> Self {
        Self {
            vk_code: 0x56,
            modifiers: MOD_CTRL | MOD_ALT,
            is_modifier_only: false,
        }
    }

    pub fn display_string(&self) -> String {
        if self.is_modifier_only {
            if self.modifiers != 0 {
                return modifier_mask_display(self.modifiers);
            }
            return modifier_only_name(self.vk_code)
                .map(str::to_string)
                .unwrap_or_else(|| format!("Key 0x{:02X}", self.vk_code));
        }
        let mut parts: Vec<String> = Vec::with_capacity(5);
        if (self.modifiers & MOD_CTRL) != 0 {
            parts.push("Ctrl".into());
        }
        if (self.modifiers & MOD_ALT) != 0 {
            parts.push("Alt".into());
        }
        if (self.modifiers & MOD_SHIFT) != 0 {
            parts.push("Shift".into());
        }
        if (self.modifiers & MOD_WIN) != 0 {
            parts.push("Win".into());
        }
        parts.push(key_name(self.vk_code));
        parts.join("+")
    }
}

pub fn modifier_mask_display(mask: u32) -> String {
    let mut parts = Vec::with_capacity(4);
    if (mask & MOD_CTRL) != 0 {
        parts.push("Ctrl");
    }
    if (mask & MOD_ALT) != 0 {
        parts.push("Alt");
    }
    if (mask & MOD_SHIFT) != 0 {
        parts.push("Shift");
    }
    if (mask & MOD_WIN) != 0 {
        parts.push("Win");
    }
    parts.join("+")
}

pub fn modifier_flag_for_vk(vk: u16) -> u32 {
    match vk {
        0x11 | 0xA2 | 0xA3 => MOD_CTRL,
        0x12 | 0xA4 | 0xA5 => MOD_ALT,
        0x10 | 0xA0 | 0xA1 => MOD_SHIFT,
        0x5B | 0x5C => MOD_WIN,
        _ => 0,
    }
}

pub fn is_modifier_vk(vk: u16) -> bool {
    modifier_flag_for_vk(vk) != 0
}

pub fn modifier_only_name(vk: u16) -> Option<&'static str> {
    match vk {
        0xA2 => Some("Left Ctrl"),
        0xA3 => Some("Right Ctrl"),
        0x11 => Some("Ctrl"),
        0xA4 => Some("Left Alt"),
        0xA5 => Some("Right Alt"),
        0x12 => Some("Alt"),
        0xA0 => Some("Left Shift"),
        0xA1 => Some("Right Shift"),
        0x10 => Some("Shift"),
        0x5B => Some("Left Win"),
        0x5C => Some("Right Win"),
        _ => None,
    }
}

pub fn key_name(vk: u16) -> String {
    if (0x41..=0x5A).contains(&vk) || (0x30..=0x39).contains(&vk) {
        return (vk as u8 as char).to_string();
    }
    if (0x70..=0x87).contains(&vk) {
        return format!("F{}", vk - 0x70 + 1);
    }
    match vk {
        0x20 => "Space".into(),
        0x0D => "Enter".into(),
        0x1B => "Esc".into(),
        0x09 => "Tab".into(),
        0x08 => "Backspace".into(),
        0x2E => "Delete".into(),
        0x2D => "Insert".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x21 => "PgUp".into(),
        0x22 => "PgDn".into(),
        0x25 => "Left".into(),
        0x26 => "Up".into(),
        0x27 => "Right".into(),
        0x28 => "Down".into(),
        0xC0 => "`".into(),
        0xBD => "-".into(),
        0xBB => "=".into(),
        0xDB => "[".into(),
        0xDD => "]".into(),
        0xDC => "\\".into(),
        0xBA => ";".into(),
        0xDE => "'".into(),
        0xBC => ",".into(),
        0xBE => ".".into(),
        0xBF => "/".into(),
        0x14 => "CapsLock".into(),
        _ => modifier_only_name(vk)
            .map(str::to_string)
            .unwrap_or_else(|| format!("Key 0x{vk:02X}")),
    }
}

fn default_true() -> bool {
    true
}

fn default_cloud() -> String {
    CLOUD_MODEL_ID.to_string()
}

fn default_ptt() -> Option<ShortcutBinding> {
    Some(ShortcutBinding::default_push_to_talk())
}

fn default_hf() -> Option<ShortcutBinding> {
    Some(ShortcutBinding::default_hands_free())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default = "default_ptt")]
    pub push_to_talk: Option<ShortcutBinding>,
    #[serde(default = "default_hf")]
    pub hands_free: Option<ShortcutBinding>,
    #[serde(default = "ShortcutBinding::default_paste_last")]
    pub paste_last: ShortcutBinding,
    #[serde(default = "default_true")]
    pub confirm_delete: bool,
    #[serde(default)]
    pub selected_mic_id: Option<String>,
    #[serde(default)]
    pub sound_effects_enabled: bool,
    #[serde(default = "default_true")]
    pub mute_media_while_dictating: bool,
    #[serde(default)]
    pub cleanup_enabled: bool,
    #[serde(default = "default_true")]
    pub smart_context_formatting: bool,
    #[serde(default)]
    pub has_completed_onboarding: bool,
    #[serde(default = "default_cloud")]
    pub transcription_model: String,
    #[serde(default = "default_true")]
    pub offline_fallback_enabled: bool,
    #[serde(default)]
    pub fallback_model: Option<String>,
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
            mute_media_while_dictating: true,
            cleanup_enabled: false,
            smart_context_formatting: true,
            has_completed_onboarding: false,
            transcription_model: CLOUD_MODEL_ID.to_string(),
            offline_fallback_enabled: true,
            fallback_model: None,
        }
    }
}

impl AppConfig {
    pub fn uses_cloud(&self) -> bool {
        self.transcription_model == CLOUD_MODEL_ID
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IpcDevice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct IpcHistoryEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub audio_path: String,
    #[serde(default)]
    pub has_audio: bool,
    #[serde(default)]
    pub date_key: String,
    #[serde(default)]
    pub time_string: String,
    #[serde(default)]
    pub day_name: String,
}

pub mod model_status {
    pub const NOT_DOWNLOADED: &str = "not_downloaded";
    pub const DOWNLOADING: &str = "downloading";
    pub const PREPARING: &str = "preparing";
    pub const DOWNLOADED: &str = "downloaded";
    pub const FAILED: &str = "failed";
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct IpcModel {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tagline: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub size_label: String,
    #[serde(default)]
    pub languages: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub repo_url: String,
    #[serde(default)]
    pub recommended: bool,
    #[serde(default = "default_not_downloaded")]
    pub status: String,
    #[serde(default)]
    pub progress: f64,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub installed_bytes: u64,
    #[serde(default)]
    pub folder_path: String,
}

fn default_not_downloaded() -> String {
    model_status::NOT_DOWNLOADED.to_string()
}

impl IpcModel {
    pub fn is_downloaded(&self) -> bool {
        self.status == model_status::DOWNLOADED
    }

    pub fn is_busy(&self) -> bool {
        self.status == model_status::DOWNLOADING || self.status == model_status::PREPARING
    }

    pub fn installed_size_label(&self) -> String {
        match self.installed_bytes {
            0 => self.size_label.clone(),
            n if n >= 1_000_000_000 => format!("{:.1} GB", n as f64 / 1e9),
            n => format!("{:.0} MB", n as f64 / 1e6),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IpcUpdateState {
    #[serde(default = "default_idle")]
    pub kind: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

fn default_idle() -> String {
    "idle".to_string()
}

impl Default for IpcUpdateState {
    fn default() -> Self {
        Self {
            kind: default_idle(),
            version: None,
            html_url: None,
            notes: None,
            message: None,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct StateSnapshot {
    #[serde(default)]
    pub cleanup_status: String,
    #[serde(default = "default_not_downloaded")]
    pub cleanup_state: String,
    #[serde(default)]
    pub cleanup_progress: f64,
    #[serde(default)]
    pub cleanup_error: Option<String>,
    #[serde(default)]
    pub cleanup_folder_path: String,
    #[serde(default)]
    pub models: Vec<IpcModel>,
    #[serde(default)]
    pub config: AppConfig,
    #[serde(default)]
    pub launch_at_login: bool,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub devices: Vec<IpcDevice>,
    /// `None` means omitted on the wire: preserve the previous history list.
    /// `Some(vec![])` means explicitly cleared.
    #[serde(default)]
    pub history: Option<Vec<IpcHistoryEntry>>,
    #[serde(default)]
    pub playing_id: Option<String>,
    #[serde(default)]
    pub update_state: IpcUpdateState,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerMessage {
    #[serde(default, rename = "type")]
    pub msg_type: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(flatten)]
    pub state: StateSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg<'a> {
    GetState,
    SetConfig { config: &'a AppConfig },
    ShortcutCapture { capturing: bool },
    RefreshDevices,
    PlayAudio { path: &'a str },
    StopAudio,
    CopyText { text: &'a str },
    DeleteHistory { id: &'a str },
    ExportAudio { id: &'a str, dest_path: &'a str },
    DownloadModel { id: &'a str, select_when_ready: bool },
    CancelModelDownload { id: &'a str },
    DeleteModel { id: &'a str },
    CancelCleanupDownload,
    DeleteCleanupModel,
    CheckUpdates,
    InstallUpdate,
    SetLaunchAtLogin { enabled: bool },
    CompleteOnboarding { open_settings: bool },
}

impl ClientMsg<'_> {
    pub fn to_json_line(&self) -> String {
        let mut s = serde_json::to_string(self).unwrap_or_default();
        s.push('\n');
        s
    }
}
