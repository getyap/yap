#![cfg(windows)]

//! Named-pipe JSON-lines IPC server between the lightweight always-on `yap.exe`
//! daemon and the on-demand WinUI 3 companion (`YapUI.exe`).
//!
//! When `YapUI.exe` is present alongside `yap.exe`, all Onboarding / History /
//! Settings / About windows render in genuine Windows 11 WinUI 3 (Mica + Fluent 2).
//! It starts when the user opens a window and exits when the last one closes, so nothing
//! but `yap.exe` stays resident.

use std::cell::RefCell;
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

#[derive(Clone)]
enum Outbound {
    Line(Arc<String>),
    State {
        line: Arc<String>,
        history: Arc<String>,
    },
}

pub struct UiIpcServer {
    outbound_tx: broadcast::Sender<Outbound>,
    companion: SharedCompanion,
    ui_exe_path: Option<PathBuf>,
    history_json: RefCell<Option<Arc<String>>>,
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
            history_json: RefCell::default(),
        }
    }

    pub fn invalidate_history(&self) {
        self.history_json.borrow_mut().take();
    }

    /// Pushes the current state to the companion. Costs nothing while it isn't running: no copy
    /// is kept, because [`AppMsg::UiConnected`] makes the controller push a fresh one.
    pub fn update_state(&self, state: UiState<'_>) {
        if !lock(&self.companion).link.is_connected() {
            return;
        }
        let data_dir = paths::data_dir();
        let message = ServerMsg::State(StateSnapshot {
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
            history: None,
            playing_id: state.playing_id,
            update_state: IpcUpdateState::from(state.update_state),
        });
        if let Some(line) = message.to_line() {
            let mut cached = self.history_json.borrow_mut();
            if cached.is_none() {
                let Ok(history) = serde_json::to_string(&map_history(state.history)) else {
                    return;
                };
                *cached = Some(Arc::new(history));
            }
            if let Some(history) = &*cached {
                let _ = self.outbound_tx.send(Outbound::State {
                    line,
                    history: Arc::clone(history),
                });
            }
        }
    }

    /// Returns `false` if no companion is listening.
    fn send(&self, msg: &ServerMsg<'_>) -> bool {
        msg.to_line()
            .is_some_and(|line| self.outbound_tx.send(Outbound::Line(line)).is_ok())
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
    outbound_tx: broadcast::Sender<Outbound>,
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
    mut rx: broadcast::Receiver<Outbound>,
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
    let mut sent_history = None;
    loop {
        match rx.recv().await {
            Ok(Outbound::State { line, history })
                if !sent_history
                    .as_ref()
                    .is_some_and(|last| Arc::ptr_eq(last, &history)) =>
            {
                // Both fragments are serialized JSON. Attach the history to the state object
                // when the connection starts or the history changes.
                let body = &line.as_bytes()[..line.len() - 2]; // omit the final } and newline
                if write_state_with_history(&mut pipe, body, history.as_bytes())
                    .await
                    .is_err()
                {
                    return;
                }
                sent_history = Some(history);
            }
            Ok(Outbound::Line(line) | Outbound::State { line, .. }) => {
                if pipe.write_all(line.as_bytes()).await.is_err() {
                    return;
                }
            }
            // Every queued state carries its history, including after a skipped update.
            Err(RecvError::Lagged(_)) => sent_history = None,
            Err(RecvError::Closed) => return,
        }
    }
}

async fn write_state_with_history(
    pipe: &mut (impl AsyncWrite + Unpin),
    state_body: &[u8],
    history: &[u8],
) -> std::io::Result<()> {
    pipe.write_all(state_body).await?;
    pipe.write_all(b",\"history\":").await?;
    pipe.write_all(history).await?;
    pipe.write_all(b"}\n").await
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    #[tokio::test]
    async fn state_sends_history_on_connect_change_and_channel_lag() {
        let (tx, rx) = broadcast::channel(2);
        let line = Arc::new("{\"type\":\"state\"}\n".into());
        let history = Arc::new("[{\"id\":\"1\"}]".into());
        let (reader, writer) = tokio::io::duplex(4096);
        let task = tokio::spawn(write_messages(writer, rx, None));
        let mut reader = BufReader::new(reader);

        let send = |history: &Arc<String>| {
            assert!(tx
                .send(Outbound::State {
                    line: Arc::clone(&line),
                    history: Arc::clone(history),
                })
                .is_ok());
        };

        send(&history);
        let mut frame = String::new();
        reader.read_line(&mut frame).await.unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&frame).unwrap()["history"][0]["id"],
            "1"
        );
        frame.clear();

        send(&history);
        reader.read_line(&mut frame).await.unwrap();
        assert_eq!(frame, *line);

        let cleared = Arc::new("[]".to_string());
        send(&cleared);
        send(&cleared);
        send(&cleared); // The writer hasn't been polled since these sends.
        drop(tx);

        let mut tail = String::new();
        reader.read_to_string(&mut tail).await.unwrap();
        task.await.unwrap();
        assert_eq!(
            tail,
            "{\"type\":\"state\",\"history\":[]}\n{\"type\":\"state\"}\n"
        );
    }
}
