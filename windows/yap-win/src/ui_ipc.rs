#![cfg(windows)]

//! Named-pipe JSON-lines IPC server between the lightweight always-on `yap.exe`
//! daemon and the on-demand WinUI 3 companion (`YapUI.exe`).
//!
//! When `YapUI.exe` is present alongside `yap.exe`, all Onboarding / History /
//! Settings / About windows render in genuine Windows 11 WinUI 3 (Mica + Fluent 2).
//! It starts when the user opens a window and exits when the last one closes, so nothing
//! but `yap.exe` stays resident.

use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::runtime::Runtime;
use tokio::sync::broadcast::{self, error::RecvError};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};

use yap_core::config::AppConfig;
use yap_core::history::{DayNameCache, HistoryEntry};
use yap_core::local_asr::TranscriptionModelId;

use crate::app_state::{AppDispatcher, AppMsg};
use crate::audio::AudioInputDevice;
use crate::downloads::{Download, ModelDownloads};
use crate::paths;
use crate::test_seams;
use crate::tray::autostart;
use crate::ui_link::{OpenAction, UiLink};
use crate::ui_proto::{
    legacy_cleanup_status, map_models, ClientMsg, IpcDevice, IpcHistoryEntry, IpcUpdateState,
    ServerMsg, StateSnapshot, UiTarget,
};
use crate::ui_window::UiAction;
use crate::updater::{UpdateState, CURRENT_VERSION};

impl<'a> From<&'a UpdateState> for IpcUpdateState<'a> {
    fn from(st: &'a UpdateState) -> Self {
        match st {
            UpdateState::Idle => Self::Idle,
            UpdateState::Checking => Self::Checking,
            UpdateState::UpToDate(version) => Self::UpToDate { version },
            UpdateState::Available(r) => Self::Available {
                version: &r.version,
                html_url: &r.html_url,
                notes: &r.notes,
            },
            UpdateState::Installing(message) => Self::Installing { message },
            UpdateState::Failed(message) => Self::Failed { message },
        }
    }
}

/// What the controller shares with the companion.
pub struct UiState<'a> {
    pub config: &'a AppConfig,
    pub models: &'a ModelDownloads,
    pub cleanup: &'a Download,
    pub devices: &'a [AudioInputDevice],
    pub history: &'a [HistoryEntry],
    pub playing_id: Option<&'a str>,
    pub update_state: &'a UpdateState,
}

#[derive(Default)]
struct Companion {
    link: UiLink<UiTarget>,
    /// The launched process until it connects, so a crashed launch is noticed.
    launched: Option<Child>,
}

type SharedCompanion = Arc<Mutex<Companion>>;

fn lock(companion: &Mutex<Companion>) -> MutexGuard<'_, Companion> {
    companion.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub struct UiIpcServer {
    outbound_tx: broadcast::Sender<Arc<String>>,
    companion: SharedCompanion,
    ui_exe_path: Option<PathBuf>,
}

impl UiIpcServer {
    pub fn start(rt: &Arc<Runtime>, dispatcher: AppDispatcher) -> Self {
        let (outbound_tx, _) = broadcast::channel(32);
        let companion = SharedCompanion::default();
        rt.spawn(run_pipe_loop(
            outbound_tx.clone(),
            Arc::clone(&companion),
            dispatcher,
        ));
        Self {
            outbound_tx,
            companion,
            ui_exe_path: find_winui_exe(),
        }
    }

    /// Pushes a full snapshot to the companion. Costs nothing while it isn't running: no copy
    /// is kept, because [`AppMsg::UiConnected`] makes the controller push a fresh one.
    pub fn update_state(&self, state: UiState<'_>) {
        if !lock(&self.companion).link.is_connected() {
            return;
        }
        let data_dir = paths::data_dir();
        self.send(&ServerMsg::State(StateSnapshot {
            config: state.config,
            cleanup_status: legacy_cleanup_status(state.cleanup),
            cleanup_state: state.cleanup.status(yap_core::cleanup::installed(&data_dir)),
            cleanup_progress: state.cleanup.progress(),
            cleanup_error: state.cleanup.error(),
            cleanup_folder_path: paths::models_dir().to_string_lossy().into_owned(),
            models: map_models(&data_dir, state.models),
            launch_at_login: autostart::is_enabled(),
            version: CURRENT_VERSION,
            devices: map_devices(state.devices),
            history: map_history(state.history),
            playing_id: state.playing_id,
            update_state: IpcUpdateState::from(state.update_state),
        }));
    }

    /// Returns `false` if no companion is listening.
    fn send(&self, msg: &ServerMsg<'_>) -> bool {
        msg.to_line()
            .is_some_and(|line| self.outbound_tx.send(line).is_ok())
    }

    /// Opens or focuses a WinUI 3 companion window. Returns `true` if handled by WinUI 3,
    /// `false` to fall back to the Win32 UI.
    pub fn open(&self, target: UiTarget) -> bool {
        let Some(exe) = &self.ui_exe_path else {
            return false;
        };
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
        }

        // Held throughout, so the pipe task can't report a disconnect halfway through.
        let mut companion = lock(&self.companion);
        let alive = companion
            .launched
            .as_mut()
            .is_some_and(|child| matches!(child.try_wait(), Ok(None)));
        let action = companion.link.open(target, Instant::now(), alive, || {
            self.send(&ServerMsg::Navigate {
                target: target.name(),
            })
        });
        if action != OpenAction::Launch {
            return true;
        }

        if let Some(mut stuck) = companion.launched.take().filter(|_| alive) {
            crate::yap_log!("ui_ipc: YapUI.exe started but never connected, replacing it");
            let _ = stuck.kill();
        }
        let mut cmd = Command::new(exe);
        match target {
            UiTarget::Onboarding => cmd.arg("--onboarding"),
            UiTarget::Main(_) => cmd.arg("--tab").arg(target.name()),
        };
        if let Some(pipe) = paths::instance().custom_pipe_name() {
            cmd.env("YAP_PIPE_NAME", pipe);
        }
        match cmd.spawn() {
            Ok(child) => {
                companion.launched = Some(child);
                true
            }
            Err(err) => {
                crate::yap_log!("ui_ipc: couldn't start YapUI.exe: {err}");
                companion.link.launch_failed();
                false
            }
        }
    }

    pub fn close_ui(&self) {
        self.send(&ServerMsg::Close);
    }
}

fn map_devices(devices: &[AudioInputDevice]) -> Vec<IpcDevice<'_>> {
    devices
        .iter()
        .map(|d| IpcDevice {
            id: &d.id,
            name: &d.name,
            is_default: d.is_default,
        })
        .collect()
}

fn map_history(entries: &[HistoryEntry]) -> Vec<IpcHistoryEntry<'_>> {
    let mut day_cache = DayNameCache::new();
    entries
        .iter()
        .map(|e| {
            let date_key = e.date_key();
            IpcHistoryEntry {
                id: &e.id,
                text: &e.text,
                audio_path: e.audio_path.to_string_lossy(),
                has_audio: e.has_audio,
                date_key,
                time_string: e.time_string(),
                day_name: day_cache.get(date_key).to_string(),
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
    outbound_tx: broadcast::Sender<Arc<String>>,
    companion: SharedCompanion,
    dispatcher: AppDispatcher,
) {
    let mut first = true;
    loop {
        let mut opts = ServerOptions::new();
        opts.first_pipe_instance(first);
        first = false;

        let server = match opts.create(&paths::instance().pipe_name) {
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

        // Subscribe before `connected` becomes visible, so nothing sent from then on is lost.
        let rx = outbound_tx.subscribe();
        let queued = {
            let mut companion = lock(&companion);
            companion.launched = None;
            companion.link.on_connect()
        };
        // The controller answers by loading the history and pushing the first full snapshot.
        dispatcher.send(AppMsg::UiConnected);
        test_seams::emit("window_opened", || json!({ "ui": "winui3" }));

        let (read_half, write_half) = tokio::io::split(server);
        // Either side ending means the companion is gone. Dropping both futures drops `rx` too,
        // so a click from here on fails to send and starts a new process.
        tokio::select! {
            _ = write_messages(write_half, rx, queued) => {}
            _ = read_messages(read_half, &dispatcher) => {}
        }

        test_seams::emit("window_closed", || json!({ "ui": "winui3" }));
        let lost = lock(&companion).link.on_disconnect(Instant::now());
        // Ensure global shortcuts are never left paused if YapUI exits mid-capture.
        dispatcher.send(AppMsg::Ui(UiAction::ShortcutCaptureChanged(false)));
        dispatcher.send(AppMsg::UiDisconnected);
        if let Some(target) = lost {
            dispatcher.send(AppMsg::ReopenUi(target));
        }
    }
}

async fn write_messages(
    mut pipe: impl AsyncWrite + Unpin,
    mut rx: broadcast::Receiver<Arc<String>>,
    queued: Option<UiTarget>,
) {
    // A target clicked while the companion was still starting.
    if let Some(line) = queued.and_then(|target| {
        ServerMsg::Navigate {
            target: target.name(),
        }
        .to_line()
    }) {
        if pipe.write_all(line.as_bytes()).await.is_err() {
            return;
        }
    }
    loop {
        match rx.recv().await {
            Ok(line) => {
                if pipe.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
            // Snapshots are complete, so the ones still buffered supersede those skipped.
            Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return,
        }
    }
}

async fn read_messages(pipe: impl AsyncRead + Unpin, dispatcher: &AppDispatcher) {
    let mut reader = BufReader::new(pipe);
    let mut buf = String::new();
    // YapUI asks for the state right after connecting. The push for `UiConnected` already
    // answers that, so only later requests need another one.
    let mut state_pushed_on_connect = true;
    while matches!(reader.read_line(&mut buf).await, Ok(n) if n > 0) {
        match serde_json::from_str::<ClientMsg>(buf.trim()) {
            Ok(ClientMsg::GetState) if std::mem::take(&mut state_pushed_on_connect) => {}
            Ok(msg) => handle_client_msg(msg, dispatcher),
            Err(_) => {}
        }
        buf.clear();
    }
}

fn on_device_model(id: &str) -> Option<TranscriptionModelId> {
    TranscriptionModelId::from_id(id).filter(|id| id.is_on_device())
}

pub fn handle_client_msg(msg: ClientMsg, dispatcher: &AppDispatcher) {
    match msg {
        ClientMsg::GetState => {
            dispatcher.send(AppMsg::UiConnected);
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
            dispatcher.send(AppMsg::Ui(UiAction::PlayAudio(PathBuf::from(path))));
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
        ClientMsg::ExportAudio { id, dest_path } => {
            dispatcher.send(AppMsg::Ui(UiAction::ExportAudio {
                id,
                dest: PathBuf::from(dest_path),
            }));
        }
        ClientMsg::DownloadModel {
            id,
            select_when_ready,
        } => {
            if let Some(id) = on_device_model(&id) {
                dispatcher.send(AppMsg::Ui(UiAction::DownloadModel {
                    id,
                    select_when_ready,
                }));
            }
        }
        ClientMsg::CancelModelDownload { id } => {
            if let Some(id) = on_device_model(&id) {
                dispatcher.send(AppMsg::Ui(UiAction::CancelModelDownload(id)));
            }
        }
        ClientMsg::DeleteModel { id } => {
            if let Some(id) = on_device_model(&id) {
                dispatcher.send(AppMsg::Ui(UiAction::DeleteModel(id)));
            }
        }
        ClientMsg::CancelCleanupDownload => {
            dispatcher.send(AppMsg::Ui(UiAction::CancelCleanupDownload));
        }
        ClientMsg::DeleteCleanupModel => {
            dispatcher.send(AppMsg::Ui(UiAction::DeleteCleanupModel));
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
