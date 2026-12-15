#![cfg(windows)]

//! Named-pipe JSON-lines IPC server between the lightweight always-on `yap.exe`
//! daemon and the on-demand WinUI 3 companion (`YapUI.exe`).
//!
//! When `YapUI.exe` is present alongside `yap.exe`, all Onboarding / History /
//! Settings / About windows render in genuine Windows 11 WinUI 3 (Mica + Fluent 2)
//! and exit cleanly when closed so idle RAM stays ~16 MB.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::runtime::Runtime;
use tokio::sync::broadcast;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use yap_core::config::AppConfig;
use yap_core::history::{DayNameCache, HistoryEntry};

use crate::app_state::{AppDispatcher, AppMsg};
use crate::audio::AudioInputDevice;
use crate::tray::autostart;
use crate::ui_window::{MainTab, UiAction};
use crate::updater::{UpdateState, CURRENT_VERSION};

pub const PIPE_NAME: &str = r"\\.\pipe\io.github.mohiwalla.yap.ui";

#[derive(Debug, Clone, Serialize)]
pub struct IpcDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct IpcHistoryEntry {
    pub id: String,
    pub text: String,
    pub audio_path: String,
    pub has_audio: bool,
    pub date_key: String,
    pub time_string: String,
    pub day_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum IpcUpdateState {
    Idle,
    Checking,
    UpToDate { version: String },
    Available { version: String, html_url: String, notes: String },
    Installing { message: String },
    Failed { message: String },
}

impl From<&UpdateState> for IpcUpdateState {
    fn from(st: &UpdateState) -> Self {
        match st {
            UpdateState::Idle => Self::Idle,
            UpdateState::Checking => Self::Checking,
            UpdateState::UpToDate(v) => Self::UpToDate { version: v.clone() },
            UpdateState::Available(r) => Self::Available {
                version: r.version.clone(),
                html_url: r.html_url.clone(),
                notes: r.notes.clone(),
            },
            UpdateState::Installing(m) => Self::Installing { message: m.clone() },
            UpdateState::Failed(m) => Self::Failed { message: m.clone() },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct StateSnapshot {
    pub config: AppConfig,
    pub cleanup_status: String,
    pub launch_at_login: bool,
    pub version: String,
    pub devices: Vec<IpcDevice>,
    pub history: Vec<IpcHistoryEntry>,
    pub playing_id: Option<String>,
    pub update_state: IpcUpdateState,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ServerMsg {
    State(StateSnapshot),
    Navigate { target: String },
    Close,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ClientMsg {
    GetState,
    SetConfig { config: AppConfig },
    ShortcutCapture { capturing: bool },
    RefreshDevices,
    PlayAudio { path: String },
    StopAudio,
    CopyText { text: String },
    DeleteHistory { id: String },
    CheckUpdates,
    InstallUpdate,
    SetLaunchAtLogin { enabled: bool },
    CompleteOnboarding { open_settings: bool },
}

pub struct UiIpcServer {
    latest_state: Arc<Mutex<StateSnapshot>>,
    outbound_tx: broadcast::Sender<String>,
    connected: Arc<AtomicBool>,
    spawning: Arc<AtomicBool>,
    pending_navigate: Arc<Mutex<Option<String>>>,
    ui_exe_path: Option<PathBuf>,
}

impl UiIpcServer {
    pub fn start(
        rt: &Arc<Runtime>,
        dispatcher: AppDispatcher,
        config: AppConfig,
        devices: &[AudioInputDevice],
        history: &[HistoryEntry],
        update_state: &UpdateState,
    ) -> Self {
        let initial = StateSnapshot {
            cleanup_status: String::new(),
            config,
            launch_at_login: autostart::is_enabled(),
            version: CURRENT_VERSION.to_string(),
            devices: map_devices(devices),
            history: map_history(history),
            playing_id: None,
            update_state: IpcUpdateState::from(update_state),
        };
        let latest_state = Arc::new(Mutex::new(initial));
        let (outbound_tx, _) = broadcast::channel::<String>(32);
        let connected = Arc::new(AtomicBool::new(false));
        let spawning = Arc::new(AtomicBool::new(false));
        let pending_navigate = Arc::new(Mutex::new(None));
        let ui_exe_path = find_winui_exe();

        let state_arc = Arc::clone(&latest_state);
        let tx_clone = outbound_tx.clone();
        let conn_arc = Arc::clone(&connected);
        let spawn_arc = Arc::clone(&spawning);
        let nav_arc = Arc::clone(&pending_navigate);

        rt.spawn(async move {
            run_pipe_loop(state_arc, tx_clone, conn_arc, spawn_arc, nav_arc, dispatcher).await;
        });

        Self {
            latest_state,
            outbound_tx,
            connected,
            spawning,
            pending_navigate,
            ui_exe_path,
        }
    }

    pub fn update_state(
        &self,
        config: &AppConfig,
        cleanup_status: &str,
        devices: &[AudioInputDevice],
        history: &[HistoryEntry],
        playing_id: Option<String>,
        update_state: &UpdateState,
    ) {
        let snap = StateSnapshot {
            cleanup_status: cleanup_status.to_owned(),
            config: config.clone(),
            launch_at_login: autostart::is_enabled(),
            version: CURRENT_VERSION.to_string(),
            devices: map_devices(devices),
            history: map_history(history),
            playing_id,
            update_state: IpcUpdateState::from(update_state),
        };
        if let Ok(mut guard) = self.latest_state.lock() {
            *guard = snap.clone();
        }
        if self.connected.load(Ordering::Acquire) {
            if let Ok(line) = serde_json::to_string(&ServerMsg::State(snap)) {
                let _ = self.outbound_tx.send(line);
            }
        }
    }

    /// Pre-warms `YapUI.exe --hidden` in the background so opening History/Settings/About
    /// from the tray or taskbar is near-instant (< 30 ms) with zero black flash.
    pub fn prewarm(&self) {
        let Some(exe) = &self.ui_exe_path else {
            return;
        };
        if self.connected.load(Ordering::Acquire)
            || self.spawning.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let mut cmd = Command::new(exe);
        cmd.arg("--hidden").creation_flags(CREATE_NO_WINDOW.0);
        if let Err(err) = cmd.spawn() {
            self.spawning.store(false, Ordering::Release);
            crate::yap_log!("ui_ipc: prewarm spawn failed: {err}");
        }
    }

    /// Opens or focuses the WinUI 3 companion window on the requested tab (`history`/`settings`/`about`)
    /// or `onboarding`. Returns `true` if handled by WinUI 3, `false` to fall back to Win32 UI.
    pub fn open_target(&self, target: &str) -> bool {
        let Some(exe) = &self.ui_exe_path else {
            return false;
        };
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }
        if self.connected.load(Ordering::Acquire) {
            if let Ok(line) = serde_json::to_string(&ServerMsg::Navigate {
                target: target.to_string(),
            }) {
                if self.outbound_tx.send(line).is_ok() {
                    return true;
                }
            }
        }
        if self.spawning.load(Ordering::Acquire) {
            // Prewarm process is already starting; queue this navigate so it opens as soon as pipe connects.
            if let Ok(mut pending) = self.pending_navigate.lock() {
                *pending = Some(target.to_string());
            }
            return true;
        }
        self.spawning.store(true, Ordering::Release);
        let mut cmd = Command::new(exe);
        if target == "onboarding" {
            cmd.arg("--onboarding");
        } else {
            cmd.arg("--tab").arg(target);
        }
        let ok = cmd.spawn().is_ok();
        if !ok {
            self.spawning.store(false, Ordering::Release);
        }
        ok
    }

    pub fn open_main(&self, tab: Option<MainTab>) -> bool {
        let target = match tab.unwrap_or(MainTab::History) {
            MainTab::History => "history",
            MainTab::Settings => "settings",
            MainTab::About => "about",
        };
        self.open_target(target)
    }

    pub fn open_onboarding(&self) -> bool {
        self.open_target("onboarding")
    }

    pub fn close_ui(&self) {
        if self.connected.load(Ordering::Acquire) {
            if let Ok(line) = serde_json::to_string(&ServerMsg::Close) {
                let _ = self.outbound_tx.send(line);
            }
        }
    }
}

fn map_devices(devices: &[AudioInputDevice]) -> Vec<IpcDevice> {
    devices
        .iter()
        .map(|d| IpcDevice {
            id: d.id.clone(),
            name: d.name.clone(),
            is_default: d.is_default,
        })
        .collect()
}

fn map_history(entries: &[HistoryEntry]) -> Vec<IpcHistoryEntry> {
    let mut day_cache = DayNameCache::new();
    entries
        .iter()
        .map(|e| {
            let date_key = e.date_key();
            let day_name = day_cache.get(date_key).to_string();
            IpcHistoryEntry {
                id: e.id.clone(),
                text: e.text.clone(),
                audio_path: e.audio_path.to_string_lossy().into_owned(),
                has_audio: e.has_audio,
                date_key: date_key.to_string(),
                time_string: e.time_string(),
                day_name,
            }
        })
        .collect()
}

fn find_winui_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidates = [
        dir.join("YapUI.exe"),
        dir.join("ui").join("YapUI.exe"),
        dir.join("YapUI").join("YapUI.exe"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

async fn run_pipe_loop(
    latest_state: Arc<Mutex<StateSnapshot>>,
    outbound_tx: broadcast::Sender<String>,
    connected: Arc<AtomicBool>,
    spawning: Arc<AtomicBool>,
    pending_navigate: Arc<Mutex<Option<String>>>,
    dispatcher: AppDispatcher,
) {
    let mut first = true;
    loop {
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first);
        first = false;

        let server = match opts.create(PIPE_NAME) {
            Ok(s) => s,
            Err(err) => {
                crate::yap_log!("ui_ipc: named pipe create failed: {err}");
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                continue;
            }
        };

        if let Err(err) = server.connect().await {
            crate::yap_log!("ui_ipc: named pipe connect failed: {err}");
            continue;
        }

        connected.store(true, Ordering::Release);
        spawning.store(false, Ordering::Release);
        let mut rx = outbound_tx.subscribe();
        let (read_half, mut write_half) = tokio::io::split(server);

        // Push fresh state immediately on connect.
        let initial_line = latest_state
            .lock()
            .ok()
            .and_then(|g| serde_json::to_string(&ServerMsg::State(g.clone())).ok());
        if let Some(mut line) = initial_line {
            line.push('\n');
            let _ = write_half.write_all(line.as_bytes()).await;
        }

        // Flush any queued navigate requested while the prewarm process was booting.
        let queued_target = pending_navigate.lock().ok().and_then(|mut g| g.take());
        if let Some(target) = queued_target {
            if let Ok(mut nav) = serde_json::to_string(&ServerMsg::Navigate { target }) {
                nav.push('\n');
                let _ = write_half.write_all(nav.as_bytes()).await;
            }
        }

        let writer = tokio::spawn(async move {
            while let Ok(mut line) = rx.recv().await {
                line.push('\n');
                if write_half.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let mut reader = BufReader::new(read_half);
        let mut buf = String::new();
        while let Ok(n) = reader.read_line(&mut buf).await {
            if n == 0 {
                break;
            }
            let trimmed = buf.trim();
            if !trimmed.is_empty() {
                if let Ok(msg) = serde_json::from_str::<ClientMsg>(trimmed) {
                    handle_client_msg(msg, &latest_state, &outbound_tx, &dispatcher);
                }
            }
            buf.clear();
        }

        writer.abort();
        connected.store(false, Ordering::Release);
        // Ensure global shortcuts are never left paused if YapUI exits mid-capture.
        dispatcher.send(AppMsg::Ui(UiAction::ShortcutCaptureChanged(false)));
    }
}

fn handle_client_msg(
    msg: ClientMsg,
    latest_state: &Arc<Mutex<StateSnapshot>>,
    outbound_tx: &broadcast::Sender<String>,
    dispatcher: &AppDispatcher,
) {
    match msg {
        ClientMsg::GetState => {
            if let Ok(g) = latest_state.lock() {
                if let Ok(line) = serde_json::to_string(&ServerMsg::State(g.clone())) {
                    let _ = outbound_tx.send(line);
                }
            }
        }
        ClientMsg::SetConfig { config } => {
            dispatcher.send(AppMsg::Ui(UiAction::ConfigChanged(config)));
        }
        ClientMsg::ShortcutCapture { capturing } => {
            dispatcher.send(AppMsg::Ui(UiAction::ShortcutCaptureChanged(capturing)));
        }
        ClientMsg::RefreshDevices => {
            dispatcher.send(AppMsg::Ui(UiAction::RefreshDevices));
        }
        ClientMsg::PlayAudio { path } => {
            dispatcher.send(AppMsg::Ui(UiAction::PlayAudio(Path::new(&path).to_path_buf())));
        }
        ClientMsg::StopAudio => {
            dispatcher.send(AppMsg::Ui(UiAction::StopAudio));
        }
        ClientMsg::CopyText { text } => {
            dispatcher.send(AppMsg::Ui(UiAction::CopyText(text)));
        }
        ClientMsg::DeleteHistory { id } => {
            dispatcher.send(AppMsg::Ui(UiAction::DeleteHistory(id)));
        }
        ClientMsg::CheckUpdates => {
            dispatcher.send(AppMsg::Ui(UiAction::CheckForUpdates));
        }
        ClientMsg::InstallUpdate => {
            dispatcher.send(AppMsg::Ui(UiAction::InstallUpdate));
        }
        ClientMsg::SetLaunchAtLogin { enabled } => {
            dispatcher.send(AppMsg::Ui(UiAction::LaunchAtLoginChanged(enabled)));
        }
        ClientMsg::CompleteOnboarding { open_settings } => {
            dispatcher.send(AppMsg::Ui(UiAction::OnboardingCompleted { open_settings }));
        }
    }
}
