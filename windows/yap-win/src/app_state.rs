#![cfg(windows)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::json;
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, PostQuitMessage, WM_APP};

use yap_core::audio_utils;
use yap_core::cleanup;
use yap_core::config::{AppConfig, ConfigStore};
use yap_core::google_speech::{GoogleSpeechSession, SpeechServiceError};
use yap_core::history::{HistoryEntry, HistoryStore};
use yap_core::hud_render::{HudFailure, NoticeIcon};
use yap_core::local_asr::{self, AsrError, TranscriptionModelId, TranscriptionPlan};
use yap_core::shortcut::YapEvent;

use crate::audio::{AudioDeviceManager, AudioRecorder, DeviceWatcher, MediaMuter, SoundEffects};
use crate::clipboard::ClipboardPaster;
use crate::downloads::{
    model_for_recording, Download, ModelDownloads, Outcome, ProgressThrottle,
};
use crate::hud::{HudCommand, HudWindow};
use crate::paths;
use crate::recordings;
use crate::shortcuts::ShortcutManager;
use crate::test_control::TestRequest;
use crate::test_seams::{self, Fault};
use crate::tray::{autostart, TrayAction, TrayIcon};
use crate::ui_ipc::{UiIpcServer, UiState};
use crate::ui_proto::{MainTab, UiTarget};
use crate::ui_window::{UiAction, UiWindows};
use crate::updater::{self, UpdateState};

mod test_commands;

pub const WM_APP_WAKE: u32 = WM_APP + 100;
pub const WM_APP_TOGGLE: u32 = WM_APP + 200;
pub const WM_APP_OPEN_WINDOW: u32 = WM_APP + 201;
pub const WM_APP_PREPARE_TRAY: u32 = WM_APP + 202;

/// Plugging in one headset fires a burst of endpoint callbacks. Waiting this long after the
/// first lets Windows finish picking the new default, so we enumerate and notify once.
const DEVICE_SETTLE: Duration = Duration::from_millis(120);

/// Added to a clip's length before it counts as finished: `PlaySoundW` returns before the first
/// sample is audible, and stopping too early would cut off the end.
const PLAYBACK_TAIL: Duration = Duration::from_millis(300);

/// Cleanup that takes longer is skipped, and the raw transcript pasted.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(10);

/// Short enough for the HUD, which fits about 50 characters.
const MODEL_MISSING: &str = "Model isn\u{2019}t downloaded. Get it or switch in Models";

#[derive(Clone)]
pub struct AppDispatcher {
    tx: Sender<AppMsg>,
    hwnd_raw: isize,
}

impl AppDispatcher {
    pub fn new(tx: Sender<AppMsg>, hwnd: HWND) -> Self {
        Self {
            tx,
            hwnd_raw: hwnd.0 as isize,
        }
    }

    pub fn send(&self, msg: AppMsg) {
        if self.tx.send(msg).is_ok() {
            unsafe {
                let _ = PostMessageW(
                    HWND(self.hwnd_raw as *mut _),
                    WM_APP_WAKE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

pub enum AppMsg {
    Event(YapEvent),
    AudioLevel(f32),
    TranscriptionFinished {
        generation: u64,
        result: Result<String, TranscriptionFailure>,
        samples: Arc<Vec<i16>>,
    },
    HistorySaved(HistoryEntry),
    ModelProgress {
        id: TranscriptionModelId,
        progress: f32,
        preparing: bool,
    },
    ModelDownloadFinished {
        id: TranscriptionModelId,
        outcome: Outcome,
    },
    ModelDeleted {
        id: TranscriptionModelId,
        error: Option<String>,
    },
    CleanupProgress(f32),
    CleanupDownloadFinished(Outcome),
    CleanupDeleted {
        error: Option<String>,
    },
    /// A history clip played to its end. Stale if the generation is no longer current.
    AudioPlaybackFinished(u64),
    ExportFailed,
    PasteFinished {
        text: String,
        pasted: bool,
    },
    DelayedMute {
        generation: u64,
    },
    Tray(TrayAction),
    Ui(UiAction),
    HudVisibility(bool),
    UpdateStateChanged(UpdateState),
    OpenWindow(Option<MainTab>),
    /// The companion connected, or asked for the state again.
    UiConnected,
    UiDisconnected,
    /// The companion exited before it could act on this request.
    ReopenUi(UiTarget),
    DevicesChanged,
    /// A command from `yap.exe --test-cmd`. Only sent if a test control pipe is configured.
    Test(TestRequest),
}

pub enum TranscriptionFailure {
    NoSpeech,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DictationState {
    Idle,
    Recording { hands_free: bool },
    Transcribing,
    Failed(HudFailure),
}

struct ActiveRecording {
    recorder: AudioRecorder,
    /// `None` for an on-device model: that audio never leaves this computer.
    session: Option<GoogleSpeechSession>,
}

pub struct AppController {
    rt: Handle,
    dispatcher: AppDispatcher,
    data_dir: PathBuf,
    config: AppConfig,
    models: ModelDownloads,
    cleanup: Download,
    state: DictationState,
    generation: u64,

    audio_devices: Option<AudioDeviceManager>,
    device_watcher: Option<DeviceWatcher>,
    media_muter: MediaMuter,
    sounds: SoundEffects,

    hud: Option<HudWindow>,
    tray: TrayIcon,
    ui: UiWindows,
    ui_ipc: UiIpcServer,
    shortcuts: Option<ShortcutManager>,

    active_recording: Option<ActiveRecording>,
    active_transcription: Option<JoinHandle<()>>,
    failed_samples: Option<Arc<Vec<i16>>>,
    /// Model the latest recording began with. See [`model_for_recording`].
    recorded_for: TranscriptionModelId,
    last_transcript: Option<String>,
    /// Empty unless `history_loaded`: only an open window needs more than the last transcript.
    history_entries: Vec<HistoryEntry>,
    history_loaded: bool,
    /// Set once the companion got its first snapshot, so nothing pushes one without the history.
    ui_ready: bool,
    playing_id: Option<String>,
    /// Bumped whenever playback starts or stops, so a late timer can't end the next clip.
    playback_generation: u64,
    playback_timer: Option<JoinHandle<()>>,
    update_state: UpdateState,
}

impl AppController {
    pub fn new(rt: Handle, dispatcher: AppDispatcher, coord_hwnd: HWND) -> Result<Self, String> {
        let mut config = ConfigStore::load_from(&paths::config_file());
        let data_dir = paths::data_dir();
        config.cleanup_enabled &= cleanup::installed(&data_dir);
        let last_transcript = HistoryStore::latest_in(&paths::history_dir()).map(|e| e.text);

        // Defer audio COM enumeration, DeviceWatcher, and HUD window creation until first use so
        // an idle background instance keeps minimal memory, DLLs, and threads.
        let d_tray = dispatcher.clone();
        let mut tray = TrayIcon::new(Box::new(move |act| d_tray.send(AppMsg::Tray(act))))?;
        tray.set_prepare_target(coord_hwnd, WM_APP_PREPARE_TRAY);
        tray.update_state(
            false,
            false,
            last_transcript.is_some(),
            &config,
            &[],
            None,
        );

        let d_ui = dispatcher.clone();
        let ui = UiWindows::new(config.clone(), Box::new(move |act| d_ui.send(AppMsg::Ui(act))));

        let ui_ipc = UiIpcServer::start(&rt, dispatcher.clone());

        let d_sc = dispatcher.clone();
        let shortcuts = match ShortcutManager::start(
            &rt,
            &config,
            Box::new(move |ev| d_sc.send(AppMsg::Event(ev))),
        ) {
            Ok(mgr) => Some(mgr),
            Err(err) => {
                crate::yap_log!("shortcuts: failed to install keyboard hook: {err}");
                None
            }
        };

        let mut controller = Self {
            rt,
            dispatcher,
            data_dir,
            config,
            models: ModelDownloads::default(),
            cleanup: Download::default(),
            state: DictationState::Idle,
            generation: 0,
            audio_devices: None,
            device_watcher: None,
            media_muter: MediaMuter::new(),
            sounds: SoundEffects::new(),
            hud: None,
            tray,
            ui,
            ui_ipc,
            shortcuts,
            active_recording: None,
            active_transcription: None,
            failed_samples: None,
            recorded_for: TranscriptionModelId::Cloud,
            last_transcript,
            history_entries: Vec::new(),
            history_loaded: false,
            ui_ready: false,
            playing_id: None,
            playback_generation: 0,
            playback_timer: None,
            update_state: UpdateState::Idle,
        };

        if !controller.config.has_completed_onboarding {
            controller.open_onboarding_window();
        }

        // Silent background update check 60s after startup so settled idle stays quiet without
        // loading TLS/DNS stacks immediately at launch.
        let d_upd = controller.dispatcher.clone();
        controller.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let st = updater::check_for_updates().await;
            if matches!(st, UpdateState::Available(_)) {
                d_upd.send(AppMsg::UpdateStateChanged(st));
            }
        });

        Ok(controller)
    }

    pub fn prepare_tray_menu(&mut self) {
        self.ensure_audio_devices();
        self.sync_tray();
    }

    fn ensure_audio_devices(&mut self) -> &mut AudioDeviceManager {
        if self.audio_devices.is_none() {
            // Start watcher before the first enumeration, so no change falls between the two.
            let d_dev = self.dispatcher.clone();
            let rt_dev = self.rt.clone();
            self.device_watcher = match DeviceWatcher::start(Box::new(move || {
                let d = d_dev.clone();
                rt_dev.spawn(async move {
                    tokio::time::sleep(DEVICE_SETTLE).await;
                    d.send(AppMsg::DevicesChanged);
                });
            })) {
                Ok(watcher) => Some(watcher),
                Err(err) => {
                    crate::yap_log!("audio: no hot-plug notifications, refresh manually: {err}");
                    None
                }
            };
            let mgr = AudioDeviceManager::new(self.config.selected_mic_id.clone());
            self.ui.set_devices(mgr.devices().to_vec());
            self.audio_devices = Some(mgr);
        }
        self.audio_devices.as_mut().expect("initialized above")
    }

    fn send_hud(&mut self, cmd: HudCommand) {
        if matches!(cmd, HudCommand::Hide) && self.hud.is_none() {
            return;
        }
        if self.hud.is_none() {
            let d_hud_ev = self.dispatcher.clone();
            let d_hud_vis = self.dispatcher.clone();
            match HudWindow::new(
                Box::new(move |ev| d_hud_ev.send(AppMsg::Event(ev))),
                Box::new(move |vis| d_hud_vis.send(AppMsg::HudVisibility(vis))),
            ) {
                Ok(hud) => self.hud = Some(hud),
                Err(err) => {
                    crate::yap_log!("hud: failed to create window: {err}");
                    return;
                }
            }
        }
        if let Some(hud) = &self.hud {
            hud.apply(cmd);
        }
    }

    pub fn handle_msg(&mut self, msg: AppMsg) {
        match msg {
            AppMsg::Event(ev) => self.handle_event(ev),
            AppMsg::AudioLevel(lvl) => {
                if matches!(self.state, DictationState::Recording { .. }) {
                    self.send_hud(HudCommand::SetLevel(lvl));
                }
            }
            AppMsg::TranscriptionFinished {
                generation,
                result,
                samples,
            } => {
                if generation != self.generation || !matches!(self.state, DictationState::Transcribing) {
                    return;
                }
                self.active_transcription = None;
                match result {
                    Ok(text) => {
                        let trimmed = text.trim().to_string();
                        if trimmed.is_empty() {
                            self.failed_samples = Some(samples);
                            self.set_state(DictationState::Failed(HudFailure::NoSpeech));
                            return;
                        }
                        self.failed_samples = None;
                        self.last_transcript = Some(trimmed.clone());
                        let text_for_hist = trimmed.clone();
                        self.deliver(trimmed);

                        // Save to history on a background worker thread.
                        let d_hist = self.dispatcher.clone();
                        self.rt.spawn_blocking(move || {
                            match HistoryStore::save_in(&text_for_hist, &samples, &paths::history_dir()) {
                                Ok(entry) => {
                                    test_seams::history_saved(&entry.id, &entry.text);
                                    d_hist.send(AppMsg::HistorySaved(entry));
                                }
                                Err(err) => crate::yap_log!("history: save failed: {err}"),
                            }
                        });
                    }
                    Err(TranscriptionFailure::NoSpeech) => {
                        crate::yap_log!("transcription: no speech detected");
                        test_seams::emit("transcribe_failed", || json!({ "reason": "no_speech" }));
                        self.failed_samples = Some(samples);
                        self.set_state(DictationState::Failed(HudFailure::NoSpeech));
                    }
                    Err(TranscriptionFailure::Error(err)) => {
                        crate::yap_log!("transcription: failed: {err}");
                        test_seams::emit("transcribe_failed", || {
                            json!({ "reason": "error", "error": err })
                        });
                        self.failed_samples = Some(samples);
                        self.set_state(DictationState::Failed(HudFailure::Error));
                    }
                }
            }
            AppMsg::ModelProgress {
                id,
                progress,
                preparing,
            } => {
                self.models.entry(id).set_progress(progress, preparing);
                self.sync_ui_ipc();
            }
            AppMsg::ModelDownloadFinished { id, outcome } => {
                test_seams::emit("model_download", || {
                    json!({ "model": id.as_str(), "outcome": format!("{outcome:?}") })
                });
                if self.models.entry(id).finish(outcome) {
                    self.select_model(id);
                    self.config_changed();
                } else {
                    self.sync_ui_ipc();
                }
            }
            AppMsg::ModelDeleted { id, error } => {
                self.models.entry(id).set_error(error);
                // A failed delete may still have removed some of the files.
                if !local_asr::is_downloaded(&self.data_dir, id) {
                    if self.config.transcription_model == id {
                        self.config.transcription_model = TranscriptionModelId::Cloud;
                    }
                    if self.config.fallback_model == Some(id) {
                        self.config.fallback_model = None;
                    }
                }
                self.config_changed();
            }
            AppMsg::CleanupProgress(progress) => {
                self.cleanup.set_progress(progress, false);
                self.sync_ui_ipc();
            }
            AppMsg::CleanupDownloadFinished(outcome) => {
                self.config.cleanup_enabled =
                    self.cleanup.finish(outcome) && cleanup::installed(&self.data_dir);
                self.config_changed();
            }
            AppMsg::CleanupDeleted { error } => {
                self.cleanup.set_error(error);
                self.sync_ui_ipc();
            }
            AppMsg::AudioPlaybackFinished(generation) => {
                if generation == self.playback_generation {
                    self.stop_history_playback();
                }
            }
            AppMsg::ExportFailed => {
                if matches!(self.state, DictationState::Idle) {
                    self.send_hud(HudCommand::Notice {
                        text: "Couldn\u{2019}t save the recording".to_string(),
                        icon: NoticeIcon::Mic,
                    });
                }
            }
            AppMsg::HistorySaved(entry) => {
                self.last_transcript = Some(entry.text.clone());
                if self.history_loaded {
                    // Normally index 0. Already listed if the history was read from disk
                    // between the save and this message.
                    let at = self.history_entries.partition_point(|e| e.id > entry.id);
                    if self.history_entries.get(at).map_or(true, |e| e.id != entry.id) {
                        self.history_entries.insert(at, entry);
                    }
                    self.history_changed();
                }
                self.sync_tray();
            }
            AppMsg::PasteFinished { text, pasted } => {
                if pasted {
                    self.set_state(DictationState::Idle);
                } else {
                    self.state = DictationState::Idle;
                    self.send_hud(HudCommand::Offer(text));
                    self.sync_tray();
                }
            }
            AppMsg::DelayedMute { generation } => {
                if generation == self.generation
                    && matches!(self.state, DictationState::Recording { .. })
                    && self.config.mute_media_while_dictating
                {
                    self.media_muter.mute_for_dictation();
                }
            }
            AppMsg::Tray(action) => self.handle_tray(action),
            AppMsg::Ui(action) => self.handle_ui(action),
            AppMsg::HudVisibility(visible) => {
                if let Some(sc) = &self.shortcuts {
                    sc.set_hud_visible(visible);
                }
            }
            AppMsg::UpdateStateChanged(st) => {
                let newly_available = matches!(&st, UpdateState::Available(_))
                    && !matches!(&self.update_state, UpdateState::Available(_));
                self.update_state = st.clone();
                self.ui.set_update_state(st);
                self.sync_ui_ipc();
                if newly_available {
                    if let UpdateState::Available(ref rel) = self.update_state {
                        if matches!(self.state, DictationState::Idle) {
                            self.send_hud(HudCommand::Notice {
                                text: format!("Update v{} available — open About to install", rel.version),
                                icon: NoticeIcon::Check,
                            });
                        }
                    }
                }
            }
            AppMsg::OpenWindow(tab) => {
                self.open_main_window(tab);
            }
            AppMsg::UiConnected => {
                self.ui_ready = true;
                self.ensure_audio_devices();
                self.ensure_history_loaded();
                self.sync_ui_ipc();
            }
            AppMsg::UiDisconnected => {
                self.ui_ready = false;
                self.ui_ipc.invalidate_history();
                // The stop button went away with the window. This also frees a decoded clip.
                self.stop_history_playback();
                if !self.ui.is_main_open() {
                    self.history_entries = Vec::new();
                    self.history_loaded = false;
                }
            }
            AppMsg::ReopenUi(target) => match target {
                UiTarget::Onboarding => self.open_onboarding_window(),
                UiTarget::Main(tab) => self.open_main_window(Some(tab)),
            },
            AppMsg::DevicesChanged => {
                // Before enumerating, so a change that lands meanwhile triggers another pass.
                if let Some(watcher) = &self.device_watcher {
                    watcher.rearm();
                }
                let (prev_devices, devices, switched) = {
                    let audio = self.ensure_audio_devices();
                    let prev = audio.devices().to_vec();
                    let (cur, sw) = audio.refresh();
                    (prev, cur, sw)
                };
                let devices_changed = prev_devices.len() != devices.len()
                    || prev_devices.iter().zip(devices.iter()).any(|(a, b)| {
                        a.id != b.id || a.name != b.name || a.is_default != b.is_default
                    });
                if devices_changed || switched.is_some() {
                    self.ui.set_devices(devices);
                    self.sync_ui_ipc();
                    self.sync_tray();
                }
                if let Some(active) = switched {
                    if matches!(self.state, DictationState::Idle) {
                        self.send_hud(HudCommand::Notice {
                            text: format!("Using {}", active.name),
                            icon: NoticeIcon::Mic,
                        });
                    }
                }
            }
            AppMsg::Test(request) => self.handle_test_request(request),
        }
    }

    pub fn shutdown(&mut self) {
        self.device_watcher = None;
        self.media_muter.restore();
        self.models.cancel_all();
        self.cleanup.cancel();
        if let Some(timer) = self.playback_timer.take() {
            timer.abort();
        }
        self.sounds.stop_playback();
        if let Some(mut sc) = self.shortcuts.take() {
            sc.stop();
        }
        if let Some(active) = self.active_recording.take() {
            let _ = active.recorder.stop();
            if let Some(session) = active.session {
                session.cancel();
            }
        }
        if let Some(handle) = self.active_transcription.take() {
            handle.abort();
        }
        self.ui_ipc.close_ui();
        self.ui.close_all();
        if let Some(hud) = &self.hud {
            hud.destroy();
        }
        self.tray.destroy();
    }

    fn open_main_window(&mut self, tab: Option<MainTab>) {
        let target = UiTarget::Main(tab.unwrap_or(MainTab::History));
        if !self.ui_ipc.open(target) {
            self.ensure_history_loaded();
            self.ui.set_history(self.history_entries.clone());
            self.ui.open_main(tab);
            test_seams::emit("window_opened", || json!({ "ui": "win32" }));
        }
    }

    fn open_onboarding_window(&mut self) {
        self.ensure_audio_devices();
        if !self.ui_ipc.open(UiTarget::Onboarding) {
            self.ui.open_onboarding();
            test_seams::emit("window_opened", || json!({ "ui": "win32" }));
        }
    }

    fn ensure_history_loaded(&mut self) {
        if !self.history_loaded {
            self.history_entries = HistoryStore::list_in(&paths::history_dir());
            self.history_loaded = true;
        }
    }

    /// Shows an edited `history_entries` in whichever window is open.
    fn history_changed(&mut self) {
        self.ui_ipc.invalidate_history();
        if self.ui.is_main_open() {
            self.ui.set_history(self.history_entries.clone());
        }
        self.sync_ui_ipc();
    }

    fn sync_ui_ipc(&self) {
        if !self.ui_ready {
            return;
        }
        let devices = self
            .audio_devices
            .as_ref()
            .map_or(&[][..], AudioDeviceManager::devices);
        self.ui_ipc.update_state(UiState {
            config: &self.config,
            models: &self.models,
            cleanup: &self.cleanup,
            devices,
            history: &self.history_entries,
            playing_id: self.playing_id.as_deref(),
            update_state: &self.update_state,
        });
    }

    /// Saves settings that changed outside the settings window and shows them there.
    fn config_changed(&mut self) {
        let _ = ConfigStore::save_to(&self.config, &paths::config_file());
        self.ui.set_config(self.config.clone());
        self.sync_ui_ipc();
    }

    /// Doesn't save. Frees the previous on-device model right away instead of once it is idle.
    fn select_model(&mut self, id: TranscriptionModelId) {
        let previous = std::mem::replace(&mut self.config.transcription_model, id);
        if previous != id && previous.is_on_device() {
            local_asr::unload();
        }
    }

    fn download_model(&mut self, id: TranscriptionModelId, select_when_ready: bool) {
        if let Some(cancel) = self.models.entry(id).start(select_when_ready) {
            let data_dir = self.data_dir.clone();
            let d = self.dispatcher.clone();
            self.rt.spawn_blocking(move || {
                let d_progress = d.clone();
                let throttle = Mutex::new(ProgressThrottle::default());
                let result =
                    local_asr::download_model(&data_dir, id, cancel, move |progress, status| {
                        let preparing = status != "Downloading";
                        if throttled(&throttle, progress, preparing) {
                            d_progress.send(AppMsg::ModelProgress {
                                id,
                                progress,
                                preparing,
                            });
                        }
                    });
                let outcome = match result {
                    Ok(()) => Outcome::Done,
                    Err(AsrError::Cancelled) => Outcome::Cancelled,
                    Err(err) => {
                        crate::yap_log!("models: couldn't download {id}: {err}");
                        Outcome::Failed(match err {
                            AsrError::Network(_) => {
                                "Download failed. Check your connection and try again.".to_string()
                            }
                            err => err.to_string(),
                        })
                    }
                };
                d.send(AppMsg::ModelDownloadFinished { id, outcome });
            });
        }
        self.sync_ui_ipc();
    }

    fn delete_model(&mut self, id: TranscriptionModelId) {
        // The files are in use, and cancelling removes them.
        if self.models.entry(id).cancel() {
            return;
        }
        let data_dir = self.data_dir.clone();
        let d = self.dispatcher.clone();
        self.rt.spawn_blocking(move || {
            let error = local_asr::delete_model(&data_dir, id).err().map(|err| {
                crate::yap_log!("models: couldn't delete {id}: {err}");
                "Couldn\u{2019}t delete the model. Try again.".to_string()
            });
            d.send(AppMsg::ModelDeleted { id, error });
        });
    }

    /// Downloads the cleanup model and then turns cleanup on.
    fn download_cleanup(&mut self) {
        let Some(cancel) = self.cleanup.start(true) else {
            return;
        };
        let data_dir = self.data_dir.clone();
        let d = self.dispatcher.clone();
        self.rt.spawn_blocking(move || {
            let d_progress = d.clone();
            let throttle = Mutex::new(ProgressThrottle::default());
            let result =
                cleanup::ensure_downloaded_with_progress(&data_dir, cancel, move |progress| {
                    if throttled(&throttle, progress, false) {
                        d_progress.send(AppMsg::CleanupProgress(progress));
                    }
                });
            let outcome = match result {
                Ok(_) => Outcome::Done,
                Err(err) => {
                    crate::yap_log!("cleanup: download stopped: {err:#}");
                    Outcome::Failed("Download failed. Try again.".to_string())
                }
            };
            d.send(AppMsg::CleanupDownloadFinished(outcome));
        });
    }

    fn delete_cleanup(&mut self) {
        self.config.cleanup_enabled = false;
        self.config_changed();
        // The download removes its own files when cancelled.
        if self.cleanup.cancel() {
            return;
        }
        let data_dir = self.data_dir.clone();
        let d = self.dispatcher.clone();
        self.rt.spawn_blocking(move || {
            let error = cleanup::delete(&data_dir).err().map(|err| {
                crate::yap_log!("cleanup: couldn't delete the model: {err}");
                "Couldn\u{2019}t delete the model. Try again.".to_string()
            });
            d.send(AppMsg::CleanupDeleted { error });
        });
    }

    fn play_history(&mut self, path: &Path) {
        self.end_playback_timer();
        self.playing_id = None;
        if let Some(duration) = self.sounds.play_history_file(path) {
            self.playing_id = path.file_stem().and_then(|s| s.to_str()).map(str::to_string);
            let generation = self.playback_generation;
            let d = self.dispatcher.clone();
            self.playback_timer = Some(self.rt.spawn(async move {
                tokio::time::sleep(duration + PLAYBACK_TAIL).await;
                d.send(AppMsg::AudioPlaybackFinished(generation));
            }));
        } else {
            crate::yap_log!("history: couldn't play {}", path.display());
        }
        self.ui.set_playing_id(self.playing_id.clone());
        self.sync_ui_ipc();
    }

    /// Also frees the decoded clip. Does nothing, and cuts off no chime, if no clip is playing.
    fn stop_history_playback(&mut self) {
        self.end_playback_timer();
        if self.playing_id.take().is_some() {
            self.sounds.stop_playback();
            self.ui.set_playing_id(None);
            self.sync_ui_ipc();
        }
    }

    fn end_playback_timer(&mut self) {
        self.playback_generation = self.playback_generation.wrapping_add(1);
        if let Some(timer) = self.playback_timer.take() {
            timer.abort();
        }
    }

    fn export_audio(&mut self, id: String, dest: PathBuf) {
        // The ID becomes a file name, so it must not contain a path.
        if !HistoryStore::is_valid_id(&id) || !dest.is_absolute() {
            crate::yap_log!("history: rejected an export request");
            return;
        }
        let d = self.dispatcher.clone();
        self.rt.spawn_blocking(move || {
            let source = paths::recording(&paths::history_dir(), &id);
            if let Err(err) = recordings::export(&source, &dest) {
                crate::yap_log!("history: couldn't export {id}: {err}");
                d.send(AppMsg::ExportFailed);
            }
        });
    }

    fn set_state(&mut self, new_state: DictationState) {
        self.state = new_state;
        match new_state {
            DictationState::Idle => self.send_hud(HudCommand::Hide),
            DictationState::Recording { hands_free } => {
                self.send_hud(HudCommand::ShowRecording { hands_free })
            }
            DictationState::Transcribing => self.send_hud(HudCommand::Busy),
            DictationState::Failed(why) => self.send_hud(HudCommand::Fail(why)),
        }
        self.sync_tray();
    }

    fn sync_tray(&mut self) {
        let is_recording = matches!(self.state, DictationState::Recording { .. });
        let is_busy = matches!(self.state, DictationState::Transcribing);
        let (devices, active_name) = match &self.audio_devices {
            Some(audio) => (audio.devices(), audio.active_device().map(|d| d.name)),
            None => (&[][..], None),
        };
        self.tray.update_state(
            is_recording,
            is_busy,
            self.last_transcript.is_some(),
            &self.config,
            devices,
            active_name.as_deref(),
        );
    }

    fn handle_event(&mut self, event: YapEvent) {
        match event {
            YapEvent::Quit => unsafe {
                PostQuitMessage(0);
            },
            YapEvent::StartHold => match self.state {
                DictationState::Idle | DictationState::Failed(_) => self.begin_capture(false),
                DictationState::Recording { hands_free: true } => self.stop_and_transcribe(),
                DictationState::Recording { hands_free: false } | DictationState::Transcribing => {}
            },
            YapEvent::StopHold => {
                if matches!(self.state, DictationState::Recording { hands_free: false }) {
                    self.stop_and_transcribe();
                }
            }
            YapEvent::ToggleHandsFree => match self.state {
                DictationState::Recording { hands_free: true } => self.stop_and_transcribe(),
                DictationState::Recording { hands_free: false } => {
                    // Seamless hold -> hands-free lock-in without interrupting audio.
                    self.set_state(DictationState::Recording { hands_free: true });
                }
                DictationState::Idle | DictationState::Failed(_) => self.begin_capture(true),
                DictationState::Transcribing => {}
            },
            YapEvent::Toggle => match self.state {
                DictationState::Recording { .. } => self.stop_and_transcribe(),
                DictationState::Idle | DictationState::Failed(_) => self.begin_capture(true),
                DictationState::Transcribing => {}
            },
            YapEvent::Stop => {
                if matches!(self.state, DictationState::Recording { .. }) {
                    self.stop_and_transcribe();
                }
            }
            YapEvent::Dismiss => match self.state {
                DictationState::Recording { .. } => self.cancel_recording(),
                DictationState::Transcribing => self.cancel_transcription(),
                DictationState::Idle | DictationState::Failed(_) => {
                    self.failed_samples = None;
                    self.set_state(DictationState::Idle);
                }
            },
            YapEvent::Retry => {
                if matches!(self.state, DictationState::Failed(_)) {
                    if let Some(samples) = self.failed_samples.take() {
                        self.run_transcription(None, samples, false);
                    }
                }
            }
            YapEvent::PasteLast => {
                if matches!(self.state, DictationState::Idle) {
                    if let Some(text) = self.last_transcript.clone() {
                        self.deliver(text);
                    }
                }
            }
            YapEvent::CopyLast => {
                if let Some(text) = self.last_transcript.clone() {
                    let _ = ClipboardPaster::copy_to_clipboard(&text);
                }
            }
        }
    }

    fn plan_for(&self, model: TranscriptionModelId) -> TranscriptionPlan {
        TranscriptionPlan::resolve(
            model,
            self.config.offline_fallback_enabled,
            self.config.fallback_model,
            |id| local_asr::is_downloaded(&self.data_dir, id),
        )
    }

    /// The chosen on-device model is gone. Says so instead of using the cloud: the user picked it
    /// so that audio stays on this computer.
    fn report_missing_model(&mut self, model: TranscriptionModelId) {
        crate::yap_log!("transcription: {model} isn't downloaded");
        test_seams::emit("transcribe_failed", || {
            json!({ "reason": "model_missing", "model": model.as_str() })
        });
        self.failed_samples = None;
        self.state = DictationState::Idle;
        self.send_hud(HudCommand::Notice {
            text: MODEL_MISSING.to_string(),
            icon: NoticeIcon::Mic,
        });
        self.sync_tray();
    }

    fn begin_capture(&mut self, hands_free: bool) {
        if self.active_recording.is_some() {
            return;
        }
        let plan = self.plan_for(self.config.transcription_model);
        if let Some(model) = plan.missing_primary {
            self.report_missing_model(model);
            return;
        }
        self.recorded_for = plan.primary;
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;
        self.failed_samples = None;

        let _guard = self.rt.enter();
        let session = plan.uses_cloud().then(GoogleSpeechSession::new);
        let session_tx = session.as_ref().map(GoogleSpeechSession::audio_sender);
        let target_device_id = self
            .ensure_audio_devices()
            .active_device()
            .map(|d| d.id);
        let d_lvl = self.dispatcher.clone();

        match AudioRecorder::start(
            target_device_id.as_deref(),
            Box::new(move |chunk| {
                if let Some(tx) = &session_tx {
                    tx.send(audio_utils::to_little_endian_bytes(chunk));
                }
            }),
            Box::new(move |lvl| {
                d_lvl.send(AppMsg::AudioLevel(lvl));
            }),
        ) {
            Ok(recorder) => {
                test_seams::emit("record_start", || {
                    json!({
                        "audio_source": test_seams::audio_source(),
                        "hands_free": hands_free,
                        "model": plan.primary.as_str(),
                    })
                });
                self.active_recording = Some(ActiveRecording { recorder, session });
                self.set_state(DictationState::Recording { hands_free });
                // Loads in the background while the user speaks. Does nothing for the cloud.
                local_asr::prewarm(&self.data_dir, plan.primary);

                if self.config.sound_effects_enabled {
                    // The chime would cut the clip off anyway.
                    self.stop_history_playback();
                    self.sounds.play_start();
                }
                if self.config.mute_media_while_dictating {
                    if self.config.sound_effects_enabled {
                        let d_mute = self.dispatcher.clone();
                        self.rt.spawn(async move {
                            tokio::time::sleep(Duration::from_millis(80)).await;
                            d_mute.send(AppMsg::DelayedMute { generation: gen });
                        });
                    } else {
                        self.media_muter.mute_for_dictation();
                    }
                }
            }
            Err(err) => {
                if let Some(session) = session {
                    session.cancel();
                }
                self.media_muter.restore();
                crate::yap_log!("audio: couldn't start recording: {err}");
                test_seams::emit("record_failed", || json!({ "error": err }));
                self.set_state(DictationState::Failed(HudFailure::Error));
            }
        }
    }

    fn stop_and_transcribe(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        test_seams::mark_released();
        self.media_muter.restore();
        if self.config.sound_effects_enabled {
            self.stop_history_playback();
            self.sounds.play_stop();
        }
        self.set_state(DictationState::Transcribing);

        let samples = active.recorder.stop();
        test_seams::emit("record_stop", || json!({ "samples": samples.len() }));
        if let Some(session) = &active.session {
            session.finish_audio();
        }
        self.run_transcription(active.session, Arc::new(samples), true);
    }

    fn cancel_recording(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        self.media_muter.restore();
        if let Some(session) = active.session {
            session.cancel();
        }
        let samples = active.recorder.stop();
        test_seams::emit("cancelled", || {
            json!({ "phase": "recording", "samples_kept": samples.len() })
        });
        if samples.is_empty() {
            self.set_state(DictationState::Idle);
        } else {
            self.failed_samples = Some(Arc::new(samples));
            self.set_state(DictationState::Failed(HudFailure::Cancelled));
        }
    }

    fn cancel_transcription(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(handle) = self.active_transcription.take() {
            handle.abort();
        }
        test_seams::emit("cancelled", || {
            let kept = self.failed_samples.as_ref().map_or(0, |s| s.len());
            json!({ "phase": "transcribing", "samples_kept": kept })
        });
        if self.failed_samples.is_some() {
            self.set_state(DictationState::Failed(HudFailure::Cancelled));
        } else {
            self.set_state(DictationState::Idle);
        }
    }

    /// `session` is the one the recording was streamed to. Without it, the cloud gets a replay.
    fn run_transcription(
        &mut self,
        session: Option<GoogleSpeechSession>,
        samples: Arc<Vec<i16>>,
        check_speech: bool,
    ) {
        let plan = self.plan_for(model_for_recording(
            self.recorded_for,
            self.config.transcription_model,
        ));
        // The settings may have changed since the recording began.
        let session = session.filter(|session| {
            if !plan.uses_cloud() {
                session.cancel();
            }
            plan.uses_cloud()
        });
        if let Some(model) = plan.missing_primary {
            self.report_missing_model(model);
            return;
        }
        // A retry is held to the model this attempt used, too.
        self.recorded_for = plan.primary;
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;
        self.set_state(DictationState::Transcribing);
        self.failed_samples = Some(Arc::clone(&samples));

        if let Some(prev) = self.active_transcription.take() {
            prev.abort();
        }

        let d = self.dispatcher.clone();
        let data_dir = self.data_dir.clone();
        let cleanup = self.config.cleanup_enabled;
        let handle = self.rt.spawn(async move {
            if check_speech && !audio_utils::has_speech(&samples, 16_000) {
                if let Some(session) = session {
                    session.cancel();
                }
                d.send(AppMsg::TranscriptionFinished {
                    generation: gen,
                    result: Err(TranscriptionFailure::NoSpeech),
                    samples,
                });
                return;
            }

            let started = Instant::now();
            test_seams::emit("transcribe_start", || {
                json!({
                    "model": plan.primary.as_str(),
                    "samples": samples.len(),
                    "streamed": session.is_some(),
                })
            });
            let transcript = transcribe(&data_dir, plan, session, &samples).await;
            if let Ok((text, model)) = &transcript {
                test_seams::emit("transcribe_done", || {
                    json!({
                        "text": text,
                        "model": model.as_str(),
                        "fallback": *model != plan.primary,
                        "ms": test_seams::millis(started.elapsed()),
                    })
                });
            }
            let res = match transcript {
                Ok((text, model)) if cleanup => {
                    Ok(clean_transcript(data_dir, text.trim().to_owned(), model).await)
                }
                Ok((text, _)) => Ok(text),
                Err(err) => Err(TranscriptionFailure::Error(err)),
            };
            d.send(AppMsg::TranscriptionFinished {
                generation: gen,
                result: res,
                samples,
            });
        });
        self.active_transcription = Some(handle);
    }

    fn deliver(&mut self, text: String) {
        let smart = self.config.smart_context_formatting;
        let d = self.dispatcher.clone();
        self.rt.spawn_blocking(move || {
            let pasted = ClipboardPaster::paste(&text, smart);
            if !pasted {
                test_seams::emit("paste_failed", || json!({ "raw_text": text }));
            }
            d.send(AppMsg::PasteFinished { text, pasted });
        });
    }

    fn handle_tray(&mut self, action: TrayAction) {
        match action {
            TrayAction::ToggleRecording => self.handle_event(YapEvent::Toggle),
            TrayAction::PasteLast => self.handle_event(YapEvent::PasteLast),
            TrayAction::SelectMic(mic_id) => {
                self.config.selected_mic_id = mic_id.clone();
                let _ = ConfigStore::save_to(&self.config, &paths::config_file());
                let switched = self.ensure_audio_devices().set_selected_id(mic_id);
                self.ui.set_config(self.config.clone());
                self.sync_ui_ipc();
                self.sync_tray();
                if let Some(dev) = switched {
                    if matches!(self.state, DictationState::Idle) {
                        self.send_hud(HudCommand::Notice {
                            text: format!("Using {}", dev.name),
                            icon: NoticeIcon::Mic,
                        });
                    }
                }
            }
            TrayAction::OpenSettings => self.open_main_window(Some(MainTab::Settings)),
            TrayAction::OpenModels => self.open_main_window(Some(MainTab::Models)),
            TrayAction::OpenHistory => self.open_main_window(Some(MainTab::History)),
            TrayAction::CheckForUpdates => {
                self.open_main_window(Some(MainTab::About));
                self.trigger_update_check();
            }
            TrayAction::Quit => self.handle_event(YapEvent::Quit),
        }
    }

    fn handle_ui(&mut self, action: UiAction) {
        match action {
            UiAction::ConfigChanged(mut new_cfg) => {
                if new_cfg.cleanup_enabled && !cleanup::installed(&self.data_dir) {
                    new_cfg.cleanup_enabled = false;
                    self.download_cleanup();
                } else if !new_cfg.cleanup_enabled {
                    cleanup::unload();
                }
                self.select_model(new_cfg.transcription_model);
                let mic_changed = self.config.selected_mic_id != new_cfg.selected_mic_id;
                self.config = new_cfg;
                let _ = ConfigStore::save_to(&self.config, &paths::config_file());
                if let Some(sc) = &self.shortcuts {
                    sc.update_config(&self.config);
                }
                if mic_changed {
                    let mic_id = self.config.selected_mic_id.clone();
                    let switched = self.ensure_audio_devices().set_selected_id(mic_id);
                    if let Some(dev) = switched {
                        if matches!(self.state, DictationState::Idle) {
                            self.send_hud(HudCommand::Notice {
                                text: format!("Using {}", dev.name),
                                icon: NoticeIcon::Mic,
                            });
                        }
                    }
                }
                self.sync_ui_ipc();
                self.sync_tray();
            }
            UiAction::ShortcutCaptureChanged(capturing) => {
                if let Some(sc) = &self.shortcuts {
                    sc.set_paused(capturing);
                }
            }
            UiAction::RefreshDevices => {
                let (devices, _) = self.ensure_audio_devices().refresh();
                self.ui.set_devices(devices);
                self.sync_ui_ipc();
                self.sync_tray();
            }
            UiAction::PlayAudio(path) => self.play_history(&path),
            UiAction::StopAudio => self.stop_history_playback(),
            UiAction::ExportAudio { id, dest } => self.export_audio(id, dest),
            UiAction::DownloadModel {
                id,
                select_when_ready,
            } => self.download_model(id, select_when_ready),
            UiAction::CancelModelDownload(id) => {
                self.models.entry(id).cancel();
            }
            UiAction::DeleteModel(id) => self.delete_model(id),
            UiAction::CancelCleanupDownload => {
                self.cleanup.cancel();
                if !cleanup::installed(&self.data_dir) {
                    self.config.cleanup_enabled = false;
                    self.config_changed();
                }
            }
            UiAction::DeleteCleanupModel => self.delete_cleanup(),
            UiAction::CopyText(text) => {
                let _ = ClipboardPaster::copy_to_clipboard(&text);
            }
            UiAction::DeleteHistory(id) => {
                match HistoryStore::delete_in(&id, &paths::history_dir()) {
                    Ok(()) => {}
                    // Deleted outside the app: only the list is out of date.
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => {
                        crate::yap_log!("history: failed to delete {id}: {err}");
                        return;
                    }
                }
                self.last_transcript = if self.history_loaded {
                    self.history_entries.retain(|e| e.id != id);
                    self.history_entries.first().map(|e| e.text.clone())
                } else {
                    HistoryStore::latest_in(&paths::history_dir()).map(|e| e.text)
                };
                self.history_changed();
                self.sync_tray();
            }
            UiAction::CheckForUpdates => self.trigger_update_check(),
            UiAction::InstallUpdate => {
                if let UpdateState::Available(release) = self.update_state.clone() {
                    let ver = release.version.clone();
                    self.update_state = UpdateState::Installing(format!("Downloading v{ver}…"));
                    self.ui.set_update_state(self.update_state.clone());
                    self.sync_ui_ipc();
                    let d = self.dispatcher.clone();
                    self.rt.spawn(async move {
                        match updater::download_and_install(&release).await {
                            Ok(true) => {
                                // Cleanly close YapUI, remove tray icon, and exit so the installer
                                // can upgrade both yap.exe and ui\YapUI.exe without locked files.
                                d.send(AppMsg::Event(YapEvent::Quit));
                            }
                            Ok(false) => {
                                d.send(AppMsg::UpdateStateChanged(UpdateState::Available(release)));
                            }
                            Err(err) => {
                                d.send(AppMsg::UpdateStateChanged(UpdateState::Failed(err)));
                            }
                        }
                    });
                }
            }
            UiAction::LaunchAtLoginChanged(enabled) => {
                if let Err(err) = autostart::set_enabled(enabled) {
                    crate::yap_log!("startup: failed to update registry: {err}");
                }
                self.sync_ui_ipc();
            }
            UiAction::OnboardingCompleted { open_settings } => {
                self.config.has_completed_onboarding = true;
                let _ = ConfigStore::save_to(&self.config, &paths::config_file());
                self.ui.set_config(self.config.clone());
                self.sync_ui_ipc();
                if open_settings {
                    self.open_main_window(Some(MainTab::Settings));
                } else {
                    let shortcut = self
                        .config
                        .push_to_talk
                        .or(self.config.hands_free)
                        .map(|b| b.display_string())
                        .unwrap_or_else(|| "Right Ctrl".to_string());
                    self.send_hud(HudCommand::Notice {
                        text: format!("Ready — hold {shortcut} anywhere"),
                        icon: NoticeIcon::Check,
                    });
                }
            }
        }
    }

    fn trigger_update_check(&mut self) {
        if matches!(self.update_state, UpdateState::Checking) {
            return;
        }
        self.update_state = UpdateState::Checking;
        self.ui.set_update_state(UpdateState::Checking);
        self.sync_ui_ipc();
        let d = self.dispatcher.clone();
        self.rt.spawn(async move {
            let st = updater::check_for_updates().await;
            d.send(AppMsg::UpdateStateChanged(st));
        });
    }
}

/// Whether to report this progress.
fn throttled(throttle: &Mutex<ProgressThrottle>, progress: f32, preparing: bool) -> bool {
    throttle
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .allows(Instant::now(), progress, preparing)
}

/// Follows `plan` and returns the transcript with the model that made it.
async fn transcribe(
    data_dir: &Path,
    plan: TranscriptionPlan,
    session: Option<GoogleSpeechSession>,
    samples: &Arc<Vec<i16>>,
) -> Result<(String, TranscriptionModelId), String> {
    if !plan.uses_cloud() {
        return transcribe_on_device(data_dir, plan.primary, samples).await;
    }
    let session = session.unwrap_or_else(|| GoogleSpeechSession::replay(samples));
    let err = match session.finish().await {
        Ok(text) => return Ok((text, plan.primary)),
        Err(err) => err,
    };
    match plan.fallback {
        Some(fallback) if !matches!(err, SpeechServiceError::Cancelled) => {
            crate::yap_log!("transcription: Yap Cloud failed, using {fallback}: {err}");
            transcribe_on_device(data_dir, fallback, samples).await
        }
        _ => Err(err.to_string()),
    }
}

async fn transcribe_on_device(
    data_dir: &Path,
    model: TranscriptionModelId,
    samples: &Arc<Vec<i16>>,
) -> Result<(String, TranscriptionModelId), String> {
    if test_seams::fault(Fault::ModelCorrupt) {
        return Err(AsrError::Model("corrupt model file (injected)".into()).to_string());
    }
    let data_dir = data_dir.to_owned();
    let samples = Arc::clone(samples);
    let work = tokio::task::spawn_blocking(move || {
        local_asr::transcribe_samples(&data_dir, model, &samples)
    });
    match work.await {
        Ok(Ok(text)) => Ok((text, model)),
        Ok(Err(err)) => Err(err.to_string()),
        Err(err) => Err(err.to_string()),
    }
}

/// Returns the text unchanged if cleanup isn't installed, fails or takes too long.
async fn clean_transcript(data_dir: PathBuf, text: String, model: TranscriptionModelId) -> String {
    if !cleanup::installed(&data_dir) {
        return text;
    }
    let raw = text.clone();
    let started = Instant::now();
    let mut work = tokio::task::spawn_blocking(move || {
        cleanup::clean_for(&data_dir, &text, model.cleanup_asr())
    });
    let cleaned = match tokio::time::timeout(CLEANUP_TIMEOUT, &mut work).await {
        Ok(Ok(cleaned)) => Some(cleaned),
        Ok(Err(_)) => None,
        Err(_) => {
            // Drop queued work after the deadline. In-flight ONNX calls finish on their worker.
            work.abort();
            None
        }
    };
    test_seams::emit("cleanup_done", || {
        json!({
            "input": raw,
            "output": cleaned,
            "ms": test_seams::millis(started.elapsed()),
        })
    });
    cleaned.unwrap_or(raw)
}
