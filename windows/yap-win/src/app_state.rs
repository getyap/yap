#![cfg(windows)]

use std::io;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Runtime;
use tokio::task::JoinHandle;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, PostQuitMessage, WM_APP};

use yap_core::audio_utils;
use yap_core::config::{AppConfig, ConfigStore};
use yap_core::google_speech::GoogleSpeechSession;
use yap_core::history::{HistoryEntry, HistoryStore};
use yap_core::hud_render::{HudFailure, NoticeIcon};
use yap_core::shortcut::YapEvent;

use crate::audio::{AudioDeviceManager, AudioRecorder, DeviceWatcher, MediaMuter, SoundEffects};
use crate::clipboard::ClipboardPaster;
use crate::hud::{HudCommand, HudWindow};
use crate::shortcuts::ShortcutManager;
use crate::tray::{autostart, TrayAction, TrayIcon};
use crate::ui_ipc::{UiIpcServer, UiTarget};
use crate::ui_window::{MainTab, UiAction, UiWindows};
use crate::updater::{self, UpdateState};

pub const WM_APP_WAKE: u32 = WM_APP + 100;
pub const WM_APP_TOGGLE: u32 = WM_APP + 200;
pub const WM_APP_OPEN_WINDOW: u32 = WM_APP + 201;

/// Plugging in one headset fires a burst of endpoint callbacks. Waiting this long after the
/// first lets Windows finish picking the new default, so we enumerate and notify once.
const DEVICE_SETTLE: Duration = Duration::from_millis(120);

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
    CleanupInstalled(bool),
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
    session: GoogleSpeechSession,
}

pub struct AppController {
    rt: Arc<Runtime>,
    dispatcher: AppDispatcher,
    config: AppConfig,
    cleanup_status: &'static str,
    state: DictationState,
    generation: u64,

    audio_devices: AudioDeviceManager,
    device_watcher: Option<DeviceWatcher>,
    media_muter: MediaMuter,
    sounds: SoundEffects,

    hud: HudWindow,
    tray: TrayIcon,
    ui: UiWindows,
    ui_ipc: UiIpcServer,
    shortcuts: Option<ShortcutManager>,

    active_recording: Option<ActiveRecording>,
    active_transcription: Option<JoinHandle<()>>,
    failed_samples: Option<Arc<Vec<i16>>>,
    last_transcript: Option<String>,
    /// Empty unless `history_loaded`: only an open window needs more than the last transcript.
    history_entries: Vec<HistoryEntry>,
    history_loaded: bool,
    /// Set once the companion got its first snapshot, so nothing pushes one without the history.
    ui_ready: bool,
    playing_id: Option<String>,
    update_state: UpdateState,
}

impl AppController {
    pub fn new(rt: Arc<Runtime>, dispatcher: AppDispatcher) -> Result<Self, String> {
        let mut config = ConfigStore::load_default();
        config.cleanup_enabled &= yap_core::cleanup::installed(&yap_core::config::AppPaths::data_dir());
        let last_transcript = HistoryStore::latest().map(|e| e.text);

        // Before the first enumeration, so no change falls between the two.
        let d_dev = dispatcher.clone();
        let rt_dev = rt.handle().clone();
        let device_watcher = match DeviceWatcher::start(Box::new(move || {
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

        let audio_devices = AudioDeviceManager::new(config.selected_mic_id.clone());
        let devices = audio_devices.devices();
        let active_mic_name = audio_devices.active_device().map(|d| d.name);

        let d_hud_ev = dispatcher.clone();
        let d_hud_vis = dispatcher.clone();
        let hud = HudWindow::new(
            Box::new(move |ev| d_hud_ev.send(AppMsg::Event(ev))),
            Box::new(move |vis| d_hud_vis.send(AppMsg::HudVisibility(vis))),
        )?;

        let d_tray = dispatcher.clone();
        let mut tray = TrayIcon::new(Box::new(move |act| d_tray.send(AppMsg::Tray(act))))?;
        tray.update_state(
            false,
            false,
            last_transcript.is_some(),
            &config,
            &devices,
            active_mic_name.as_deref(),
        );

        let d_ui = dispatcher.clone();
        let mut ui = UiWindows::new(config.clone(), Box::new(move |act| d_ui.send(AppMsg::Ui(act))));
        ui.set_devices(devices);

        let ui_ipc = UiIpcServer::start(&rt, dispatcher.clone());

        let d_sc = dispatcher.clone();
        let shortcuts = match ShortcutManager::start(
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
            config,
            cleanup_status: "",
            state: DictationState::Idle,
            generation: 0,
            audio_devices,
            device_watcher,
            media_muter: MediaMuter::new(),
            sounds: SoundEffects::new(),
            hud,
            tray,
            ui,
            ui_ipc,
            shortcuts,
            active_recording: None,
            active_transcription: None,
            failed_samples: None,
            last_transcript,
            history_entries: Vec::new(),
            history_loaded: false,
            ui_ready: false,
            playing_id: None,
            update_state: UpdateState::Idle,
        };

        if !controller.config.has_completed_onboarding {
            controller.open_onboarding_window();
        }

        // Silent background update check ~6s after startup so users get notified
        // automatically whenever a newer GitHub Release is published.
        let d_upd = controller.dispatcher.clone();
        controller.rt.spawn(async move {
            tokio::time::sleep(Duration::from_secs(6)).await;
            let st = updater::check_for_updates().await;
            if matches!(st, UpdateState::Available(_)) {
                d_upd.send(AppMsg::UpdateStateChanged(st));
            }
        });

        Ok(controller)
    }

    pub fn handle_msg(&mut self, msg: AppMsg) {
        match msg {
            AppMsg::Event(ev) => self.handle_event(ev),
            AppMsg::AudioLevel(lvl) => {
                if matches!(self.state, DictationState::Recording { .. }) {
                    self.hud.apply(HudCommand::SetLevel(lvl));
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
                        self.sync_tray();

                        // Save to history on a background worker thread.
                        let text_for_hist = trimmed.clone();
                        let d_hist = self.dispatcher.clone();
                        self.rt.spawn_blocking(move || {
                            match HistoryStore::save(&text_for_hist, &samples) {
                                Ok(entry) => d_hist.send(AppMsg::HistorySaved(entry)),
                                Err(err) => crate::yap_log!("history: save failed: {err}"),
                            }
                        });

                        self.deliver(trimmed);
                    }
                    Err(TranscriptionFailure::NoSpeech) => {
                        crate::yap_log!("transcription: no speech detected");
                        self.failed_samples = Some(samples);
                        self.set_state(DictationState::Failed(HudFailure::NoSpeech));
                    }
                    Err(TranscriptionFailure::Error(err)) => {
                        crate::yap_log!("transcription: failed: {err}");
                        self.failed_samples = Some(samples);
                        self.set_state(DictationState::Failed(HudFailure::Error));
                    }
                }
            }
            AppMsg::CleanupInstalled(ok) => {
                self.cleanup_status = if ok { "" } else { "Download failed. Try again." };
                self.config.cleanup_enabled = ok;
                let _ = ConfigStore::save_default(&self.config);
                self.sync_ui_ipc();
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
                    self.hud.apply(HudCommand::Offer(text));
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
                            self.hud.apply(HudCommand::Notice {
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
                self.ensure_history_loaded();
                self.sync_ui_ipc();
            }
            AppMsg::UiDisconnected => {
                self.ui_ready = false;
                // The stop button went away with the window. This also frees a decoded clip.
                if self.playing_id.take().is_some() {
                    self.sounds.stop_playback();
                    self.ui.set_playing_id(None);
                }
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
                let prev_devices = self.audio_devices.devices();
                let (devices, switched) = self.audio_devices.refresh();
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
                        self.hud.apply(HudCommand::Notice {
                            text: format!("Using {}", active.name),
                            icon: NoticeIcon::Mic,
                        });
                    }
                }
            }
        }
    }

    pub fn shutdown(&mut self) {
        self.device_watcher = None;
        self.media_muter.restore();
        self.sounds.stop_playback();
        if let Some(mut sc) = self.shortcuts.take() {
            sc.stop();
        }
        if let Some(active) = self.active_recording.take() {
            let _ = active.recorder.stop();
            active.session.cancel();
        }
        if let Some(handle) = self.active_transcription.take() {
            handle.abort();
        }
        self.ui_ipc.close_ui();
        self.ui.close_all();
        self.hud.destroy();
        self.tray.destroy();
    }

    fn open_main_window(&mut self, tab: Option<MainTab>) {
        let target = UiTarget::Main(tab.unwrap_or(MainTab::History));
        if !self.ui_ipc.open(target) {
            self.ensure_history_loaded();
            self.ui.set_history(self.history_entries.clone());
            self.ui.open_main(tab);
        }
    }

    fn open_onboarding_window(&mut self) {
        if !self.ui_ipc.open(UiTarget::Onboarding) {
            self.ui.open_onboarding();
        }
    }

    fn ensure_history_loaded(&mut self) {
        if !self.history_loaded {
            self.history_entries = HistoryStore::list();
            self.history_loaded = true;
        }
    }

    /// Shows an edited `history_entries` in whichever window is open.
    fn history_changed(&mut self) {
        if self.ui.is_main_open() {
            self.ui.set_history(self.history_entries.clone());
        }
        self.sync_ui_ipc();
    }

    fn sync_ui_ipc(&self) {
        if !self.ui_ready {
            return;
        }
        let devices = self.audio_devices.devices();
        self.ui_ipc.update_state(
            &self.config,
            self.cleanup_status,
            &devices,
            &self.history_entries,
            self.playing_id.as_deref(),
            &self.update_state,
        );
    }

    fn set_state(&mut self, new_state: DictationState) {
        self.state = new_state;
        match new_state {
            DictationState::Idle => self.hud.apply(HudCommand::Hide),
            DictationState::Recording { hands_free } => {
                self.hud.apply(HudCommand::ShowRecording { hands_free })
            }
            DictationState::Transcribing => self.hud.apply(HudCommand::Busy),
            DictationState::Failed(why) => self.hud.apply(HudCommand::Fail(why)),
        }
        self.sync_tray();
    }

    fn sync_tray(&mut self) {
        let is_recording = matches!(self.state, DictationState::Recording { .. });
        let is_busy = matches!(self.state, DictationState::Transcribing);
        let devices = self.audio_devices.devices();
        let active_name = self.audio_devices.active_device().map(|d| d.name);
        self.tray.update_state(
            is_recording,
            is_busy,
            self.last_transcript.is_some(),
            &self.config,
            &devices,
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
                        let _guard = self.rt.enter();
                        let session = GoogleSpeechSession::replay(&samples);
                        self.run_transcription(session, samples, false);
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

    fn begin_capture(&mut self, hands_free: bool) {
        if self.active_recording.is_some() {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;
        self.failed_samples = None;

        let _guard = self.rt.enter();
        let session = GoogleSpeechSession::new();
        let session_tx = session.audio_sender();
        let target_device_id = self.audio_devices.active_device().map(|d| d.id);
        let d_lvl = self.dispatcher.clone();

        match AudioRecorder::start(
            target_device_id.as_deref(),
            Box::new(move |chunk| {
                session_tx.send(chunk);
            }),
            Box::new(move |lvl| {
                d_lvl.send(AppMsg::AudioLevel(lvl));
            }),
        ) {
            Ok(recorder) => {
                self.active_recording = Some(ActiveRecording { recorder, session });
                self.set_state(DictationState::Recording { hands_free });

                if self.config.sound_effects_enabled {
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
                session.cancel();
                self.media_muter.restore();
                crate::yap_log!("audio: couldn't start recording: {err}");
                self.set_state(DictationState::Failed(HudFailure::Error));
            }
        }
    }

    fn stop_and_transcribe(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        self.media_muter.restore();
        if self.config.sound_effects_enabled {
            self.sounds.play_stop();
        }
        self.set_state(DictationState::Transcribing);

        let samples = active.recorder.stop();
        active.session.finish_audio();
        self.run_transcription(active.session, Arc::new(samples), true);
    }

    fn cancel_recording(&mut self) {
        let Some(active) = self.active_recording.take() else {
            return;
        };
        self.generation = self.generation.wrapping_add(1);
        self.media_muter.restore();
        active.session.cancel();
        let samples = active.recorder.stop();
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
        if self.failed_samples.is_some() {
            self.set_state(DictationState::Failed(HudFailure::Cancelled));
        } else {
            self.set_state(DictationState::Idle);
        }
    }

    fn run_transcription(
        &mut self,
        session: GoogleSpeechSession,
        samples: Arc<Vec<i16>>,
        check_speech: bool,
    ) {
        self.generation = self.generation.wrapping_add(1);
        let gen = self.generation;
        self.set_state(DictationState::Transcribing);
        self.failed_samples = Some(Arc::clone(&samples));

        if let Some(prev) = self.active_transcription.take() {
            prev.abort();
        }

        let d = self.dispatcher.clone();
        let cleanup = self.config.cleanup_enabled;
        let handle = self.rt.spawn(async move {
            if check_speech && !audio_utils::has_speech(&samples, 16_000) {
                session.cancel();
                d.send(AppMsg::TranscriptionFinished {
                    generation: gen,
                    result: Err(TranscriptionFailure::NoSpeech),
                    samples,
                });
                return;
            }

            let res = match session.finish().await {
                Ok(text) if cleanup => Ok(yap_core::cleanup::clean(
                    yap_core::config::AppPaths::data_dir(), text.trim().to_owned(),
                ).await),
                Ok(text) => Ok(text),
                Err(err) => Err(TranscriptionFailure::Error(err.to_string())),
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
            d.send(AppMsg::PasteFinished { text, pasted });
        });
    }

    fn handle_tray(&mut self, action: TrayAction) {
        match action {
            TrayAction::ToggleRecording => self.handle_event(YapEvent::Toggle),
            TrayAction::PasteLast => self.handle_event(YapEvent::PasteLast),
            TrayAction::SelectMic(mic_id) => {
                self.config.selected_mic_id = mic_id.clone();
                let _ = ConfigStore::save_default(&self.config);
                let switched = self.audio_devices.set_selected_id(mic_id);
                self.ui.set_config(self.config.clone());
                self.sync_ui_ipc();
                self.sync_tray();
                if let Some(dev) = switched {
                    if matches!(self.state, DictationState::Idle) {
                        self.hud.apply(HudCommand::Notice {
                            text: format!("Using {}", dev.name),
                            icon: NoticeIcon::Mic,
                        });
                    }
                }
            }
            TrayAction::OpenSettings => self.open_main_window(Some(MainTab::Settings)),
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
                let dir = yap_core::config::AppPaths::data_dir();
                if new_cfg.cleanup_enabled && !yap_core::cleanup::installed(&dir) {
                    new_cfg.cleanup_enabled = false;
                    if self.cleanup_status != "downloading" {
                        self.cleanup_status = "downloading";
                        let dispatcher = self.dispatcher.clone();
                        self.rt.spawn(async move {
                            let ok = yap_core::cleanup::install(dir).await.is_ok();
                            dispatcher.send(AppMsg::CleanupInstalled(ok));
                        });
                    }
                } else if !new_cfg.cleanup_enabled {
                    yap_core::cleanup::unload();
                }
                let mic_changed = self.config.selected_mic_id != new_cfg.selected_mic_id;
                self.config = new_cfg;
                let _ = ConfigStore::save_default(&self.config);
                if let Some(sc) = &self.shortcuts {
                    sc.update_config(&self.config);
                }
                if mic_changed {
                    let switched = self
                        .audio_devices
                        .set_selected_id(self.config.selected_mic_id.clone());
                    if let Some(dev) = switched {
                        if matches!(self.state, DictationState::Idle) {
                            self.hud.apply(HudCommand::Notice {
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
                let (devices, _) = self.audio_devices.refresh();
                self.ui.set_devices(devices);
                self.sync_ui_ipc();
                self.sync_tray();
            }
            UiAction::PlayAudio(path) => {
                let id = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(|s| s.to_string());
                self.sounds.play_wav_file(&path);
                self.playing_id = id.clone();
                self.ui.set_playing_id(id);
                self.sync_ui_ipc();
            }
            UiAction::StopAudio => {
                self.sounds.stop_playback();
                self.playing_id = None;
                self.ui.set_playing_id(None);
                self.sync_ui_ipc();
            }
            UiAction::CopyText(text) => {
                let _ = ClipboardPaster::copy_to_clipboard(&text);
            }
            UiAction::DeleteHistory(id) => {
                match HistoryStore::delete(&id) {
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
                    HistoryStore::latest().map(|e| e.text)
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
                let _ = ConfigStore::save_default(&self.config);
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
                    self.hud.apply(HudCommand::Notice {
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
