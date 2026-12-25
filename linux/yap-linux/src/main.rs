mod backend;
mod bench;
mod config;
mod control;
mod telemetry;
mod updater;
mod window;

use std::collections::VecDeque;
use std::future::Future;
use std::path::Path;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ksni::TrayMethods;
use serde_json::json;
use tokio::sync::mpsc;
use yap_core::audio_utils;
use yap_core::google_speech::GoogleSpeechSession;
use yap_core::history::HistoryStore;
use yap_core::hud_render::{HudFailure, NoticeIcon};
use yap_core::local_asr::{self, TranscriptionModelId, TranscriptionPlan};

use backend::atspi::FocusWatcher;
use backend::audio::{self, AudioInputDevice, MediaMuter, Recording};
use backend::hud::Hud;
use backend::paste::Paster;
use backend::shortcut::{self, Bindings, Shortcut};
use backend::{DesktopEnv, desktop};
use config::{APP_ID, LinuxConfig, ShortcutMode, VERSION};

const USAGE: &str = "usage: yap [--toggle | --window [history|models|settings|about|onboarding] | --version]

With no options, starts the Yap background daemon (tray icon, HUD, global shortcuts).
  --toggle                      Start or stop recording in the running Yap daemon.
  --window [history|models|settings|about|onboarding]
                                Open or focus the Yap window on the chosen page.
  --start-recording [--hold]    Start recording unless Yap already does. With --hold, as if the
                                push-to-talk shortcut were held.
  --stop-recording              Stop recording and paste the transcript.
  --open-tab [PAGE]             Like --window, but the running daemon opens it.
  --close-window                Close the Yap window.
  --status                      Print what the running daemon is doing, as JSON.
  --version                     Print version information.

For Yap's test suites, see testing/README.md:
  --start-recording --wav FILE  Record from FILE from now on, or from the microphone if it is empty.
  --set-fault NAME              Make something fail in the running daemon. \"none\" stops that.
  --test-action NAME            Do what a shortcut or HUD button does: hold, release, hands-free,
                                dismiss, retry, paste-last or copy-last.
  --bench-components FILE       Time parts of Yap by themselves and write the results as JSON.";

const TRAY_ICON_SIZE: u32 = 64;
/// Lets the start chime finish before output is muted, as on macOS and Windows.
const CHIME_BEFORE_MUTE: Duration = Duration::from_millis(80);
/// Keeps the update check out of the way of login.
const UPDATE_CHECK_DELAY: Duration = Duration::from_secs(6);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Toggle,
    /// Starts hands-free recording. Unlike `Toggle`, never stops one.
    Start,
    StartHold,
    StopHold,
    StopHud,
    ToggleHandsFree,
    Retry,
    PasteLast,
    CopyLast,
    Dismiss,
    ReloadConfig,
    RefreshDevices,
    InitialDevices(Vec<AudioInputDevice>),
    /// A microphone was plugged in or out, or another one became the default.
    DevicesChanged,
    UpdateAvailable(String),
    FinishOnboarding {
        /// Show how to dictate, unless the user went on to Settings.
        announce: bool,
    },
    SelectMic(Option<String>),
    SetShortcutMode(ShortcutMode),
    Quit,
}

impl Event {
    /// Whether this only makes sense at the moment it happens, unlike a changed setting.
    fn is_command(&self) -> bool {
        matches!(
            self,
            Self::Toggle
                | Self::Start
                | Self::StartHold
                | Self::StopHold
                | Self::StopHud
                | Self::ToggleHandsFree
                | Self::Retry
                | Self::PasteLast
                | Self::CopyLast
                | Self::Dismiss
        )
    }
}

/// Events for the main loop. While it transcribes or pastes, commands are dropped and everything
/// else waits.
struct Inbox {
    events: mpsc::UnboundedReceiver<Event>,
    waiting: VecDeque<Event>,
}

impl Inbox {
    async fn next(&mut self) -> Option<Event> {
        match self.waiting.pop_front() {
            Some(event) => Some(event),
            None => self.events.recv().await,
        }
    }

    fn put_off(&mut self, event: Event) {
        if !event.is_command() {
            self.waiting.push_back(event);
        }
    }

    /// Drops the commands received so far. Returns whether Yap should quit.
    fn drain(&mut self) -> bool {
        let mut quit = false;
        while let Ok(event) = self.events.try_recv() {
            quit |= event == Event::Quit;
            self.put_off(event);
        }
        quit
    }
}

#[derive(Clone, Copy, Debug)]
enum State {
    Idle,
    Recording { hands_free: bool },
    Transcribing,
    Failed { why: HudFailure },
}

impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Recording { hands_free: false } => "recording",
            Self::Recording { hands_free: true } => "recording_hands_free",
            Self::Transcribing => "transcribing",
            Self::Failed { .. } => "failed",
        }
    }
}

/// The current state's name, for `yap --status`.
static STATE: Mutex<&str> = Mutex::new("starting");

fn set_state_name(name: &'static str) {
    *STATE.lock().unwrap_or_else(PoisonError::into_inner) = name;
}

/// What `yap --status` prints.
pub fn status() -> serde_json::Value {
    let usage = telemetry::usage();
    let history = config::history_dir().ok().and_then(|dir| std::fs::read_dir(dir).ok());
    let transcripts = history.map_or(0, |entries| {
        let ids = entries.flatten().filter_map(|entry| entry.file_name().into_string().ok());
        ids.filter(|name| name.strip_suffix(".txt").is_some_and(HistoryStore::is_valid_id))
            .count()
    });
    json!({
        "pid": std::process::id(),
        "version": VERSION,
        "state": *STATE.lock().unwrap_or_else(PoisonError::into_inner),
        "rss_kb": usage.rss_kb,
        "threads": usage.threads,
        "open_fds": usage.open_fds,
        "history_count": transcripts,
        "test_hooks": telemetry::is_active(),
        "fault": telemetry::fault_name(),
        "audio_source": telemetry::audio_source(),
    })
}

struct YapTray {
    state: State,
    icon: ksni::Icon,
    events: mpsc::UnboundedSender<Event>,
    bindings: Bindings,
    has_last: bool,
    toggle_mode: Arc<AtomicBool>,
    devices: Vec<AudioInputDevice>,
    selected_mic_id: Option<String>,
}

impl ksni::Tray for YapTray {
    fn id(&self) -> String {
        APP_ID.into()
    }

    fn title(&self) -> String {
        "Yap".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.events.send(Event::Toggle);
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let toggle = self.toggle_mode.load(Ordering::Relaxed);
        let ptt = shortcut::label(&self.bindings.push_to_talk);
        let description = match (self.state, ptt, toggle) {
            (State::Idle | State::Failed { .. }, Some(keys), true) => {
                format!("Press {keys} to start or stop dictating")
            }
            (State::Idle | State::Failed { .. }, Some(keys), false) => {
                format!("Click or hold {keys} to dictate")
            }
            (State::Idle | State::Failed { .. }, None, true) => {
                "Click to start or stop dictating".into()
            }
            (State::Idle | State::Failed { .. }, None, false) => "Click to dictate".into(),
            (State::Recording { hands_free: true }, _, _) => {
                "Dictating (hands-free)… click or press shortcut to stop".into()
            }
            (State::Recording { hands_free: false }, _, _) => {
                "Dictating… release shortcut to transcribe".into()
            }
            (State::Transcribing, _, _) => "Transcribing…".into(),
        };
        ksni::ToolTip {
            title: "Yap".into(),
            description,
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::{RadioGroup, RadioItem, StandardItem, SubMenu};
        let recording = matches!(self.state, State::Recording { .. });
        let transcribing = matches!(self.state, State::Transcribing);
        let toggle = self.toggle_mode.load(Ordering::Relaxed);

        let mut mic_options = vec![RadioItem {
            label: "System Default (Auto)".into(),
            ..Default::default()
        }];
        let mut selected_mic_idx = 0usize;
        for (i, dev) in self.devices.iter().enumerate() {
            let label = if dev.is_default {
                format!("{} (Default)", dev.name)
            } else {
                dev.name.clone()
            };
            mic_options.push(RadioItem {
                label,
                ..Default::default()
            });
            if self.selected_mic_id.as_deref() == Some(dev.id.as_str()) {
                selected_mic_idx = i + 1;
            }
        }
        let device_ids: Vec<String> = self.devices.iter().map(|d| d.id.clone()).collect();

        vec![
            StandardItem {
                label: if recording {
                    "Stop Dictating"
                } else {
                    "Start Dictating"
                }
                .into(),
                icon_name: if recording {
                    "media-playback-stop"
                } else {
                    "media-record"
                }
                .into(),
                enabled: !transcribing,
                shortcut: shortcut::menu_shortcut(&self.bindings.push_to_talk),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.events.send(Event::Toggle);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Paste Last Transcription".into(),
                icon_name: "edit-paste".into(),
                enabled: self.has_last && !recording && !transcribing,
                shortcut: shortcut::menu_shortcut(&self.bindings.paste_last),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.events.send(Event::PasteLast);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            SubMenu {
                label: "Shortcut Mode".into(),
                icon_name: "input-keyboard".into(),
                submenu: vec![
                    RadioGroup {
                        selected: usize::from(toggle),
                        select: Box::new(|t: &mut Self, selected| {
                            let mode = if selected == 1 {
                                ShortcutMode::Toggle
                            } else {
                                ShortcutMode::Hold
                            };
                            let _ = t.events.send(Event::SetShortcutMode(mode));
                        }),
                        options: vec![
                            RadioItem {
                                label: "Hold to Talk".into(),
                                ..Default::default()
                            },
                            RadioItem {
                                label: "Press to Toggle".into(),
                                ..Default::default()
                            },
                        ],
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Microphone".into(),
                icon_name: "audio-input-microphone".into(),
                submenu: vec![
                    RadioGroup {
                        selected: selected_mic_idx,
                        select: Box::new(move |t: &mut Self, selected| {
                            let chosen = if selected == 0 {
                                None
                            } else {
                                device_ids.get(selected - 1).cloned()
                            };
                            let _ = t.events.send(Event::SelectMic(chosen));
                        }),
                        options: mic_options,
                    }
                    .into(),
                    ksni::MenuItem::Separator,
                    StandardItem {
                        label: "Refresh Microphones".into(),
                        icon_name: "view-refresh".into(),
                        activate: Box::new(|t: &mut Self| {
                            let _ = t.events.send(Event::RefreshDevices);
                        }),
                        ..Default::default()
                    }
                    .into(),
                ],
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Open Yap".into(),
                icon_name: "view-history".into(),
                activate: Box::new(|_: &mut Self| window::open("history")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Settings…".into(),
                icon_name: "configure".into(),
                activate: Box::new(|_: &mut Self| window::open("settings")),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "About Yap".into(),
                icon_name: "help-about".into(),
                activate: Box::new(|_: &mut Self| window::open("about")),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "Quit Yap".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.events.send(Event::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// Decodes the embedded Liquid Glass Yap PNG icon and area-downsamples it cleanly to `TRAY_ICON_SIZE` ARGB.
fn tray_icon() -> ksni::Icon {
    let bytes = include_bytes!("../assets/icon.png");
    let mut decoder = png::Decoder::new(&bytes[..]);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().expect("valid embedded Yap PNG");
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).expect("decode Yap PNG");
    let src_w = info.width as usize;
    let src_h = info.height as usize;

    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
        png::ColorType::Rgb => buf[..info.buffer_size()]
            .chunks_exact(3)
            .flat_map(|c| [c[0], c[1], c[2], 255])
            .collect(),
        _ => vec![255u8; src_w * src_h * 4],
    };

    let dst = TRAY_ICON_SIZE as usize;
    let mut argb = vec![0u8; dst * dst * 4];
    for dy in 0..dst {
        let y0 = dy * src_h / dst;
        let y1 = ((dy + 1) * src_h / dst).max(y0 + 1).min(src_h);
        for dx in 0..dst {
            let x0 = dx * src_w / dst;
            let x1 = ((dx + 1) * src_w / dst).max(x0 + 1).min(src_w);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let off = (sy * src_w + sx) * 4;
                    r += rgba[off] as u64;
                    g += rgba[off + 1] as u64;
                    b += rgba[off + 2] as u64;
                    a += rgba[off + 3] as u64;
                    count += 1;
                }
            }
            let out_off = (dy * dst + dx) * 4;
            // ksni expects network byte order ARGB32 ([A, R, G, B]).
            argb[out_off] = (a / count) as u8;
            argb[out_off + 1] = (r / count) as u8;
            argb[out_off + 2] = (g / count) as u8;
            argb[out_off + 3] = (b / count) as u8;
        }
    }

    ksni::Icon {
        width: TRAY_ICON_SIZE as i32,
        height: TRAY_ICON_SIZE as i32,
        data: argb,
    }
}

struct Ui {
    tray: ksni::Handle<YapTray>,
    hud: Hud,
    hud_visible: tokio::sync::watch::Receiver<bool>,
    state: State,
    /// The last thing shown was a transcript to copy, which a notice must not replace.
    offering: bool,
}

impl Ui {
    async fn set(&mut self, state: State) {
        self.state = state;
        set_state_name(state.name());
        self.offering = false;
        self.tray.update(|t| t.state = state).await;
        match state {
            State::Recording { hands_free } => self.hud.show_recording(hands_free),
            State::Transcribing => self.hud.busy(),
            State::Failed { why } => self.hud.fail(why),
            State::Idle => self.hud.hide(),
        }
    }

    async fn offer(&mut self, text: &str) {
        self.state = State::Idle;
        set_state_name("offering");
        self.offering = true;
        self.tray.update(|t| t.state = State::Idle).await;
        if self.hud.is_available() {
            self.hud.offer(text);
        } else {
            self.hud.hide();
            let copied = desktop::copy_to_clipboard(text).await;
            let summary = if copied.is_ok() {
                "No text field focused — copied to clipboard"
            } else {
                "No text field focused"
            };
            desktop::notify(summary, text);
        }
    }

    /// Whether the HUD shows nothing at all.
    fn is_hidden(&self) -> bool {
        !*self.hud_visible.borrow()
    }

    /// Whether a notice would not get in the way of a dictation or its result.
    fn can_interrupt(&self) -> bool {
        matches!(self.state, State::Idle) && (self.is_hidden() || !self.offering)
    }

    fn notice(&self, text: impl Into<String>, icon: NoticeIcon) {
        let text = text.into();
        if self.hud.is_available() {
            self.hud.notice(text, icon);
        } else {
            desktop::notify("Yap", &text);
        }
    }
}

struct ActiveRecording {
    recording: Recording,
    /// Streams to Yap Cloud. `None` when an on-device model transcribes.
    session: Option<GoogleSpeechSession>,
    plan: TranscriptionPlan,
    hands_free: bool,
}

impl ActiveRecording {
    fn cancel_session(&self) {
        if let Some(session) = &self.session {
            session.cancel();
        }
    }
}

type Samples = Arc<Vec<i16>>;

struct FailedRecording {
    samples: Samples,
    /// Model chosen when recording started; on-device audio is never retried in the cloud.
    recorded_for: TranscriptionModelId,
}

fn transcription_plan(cfg: &LinuxConfig, data_dir: &Path) -> TranscriptionPlan {
    TranscriptionPlan::resolve(
        cfg.transcription_model,
        cfg.offline_fallback_enabled,
        cfg.fallback_model,
        |model| local_asr::is_downloaded(data_dir, model),
    )
}

/// Resolves a plan for retrying `recorded_for`. Audio captured under an on-device model stays
/// on-device even if the user later switches to Yap Cloud or deletes the model.
fn retry_plan(
    recorded_for: TranscriptionModelId,
    cfg: &LinuxConfig,
    data_dir: &Path,
) -> TranscriptionPlan {
    let primary = if recorded_for.is_on_device() {
        recorded_for
    } else {
        cfg.transcription_model
    };
    TranscriptionPlan::resolve(
        primary,
        cfg.offline_fallback_enabled,
        cfg.fallback_model,
        |model| local_asr::is_downloaded(data_dir, model),
    )
}

fn not_downloaded(model: TranscriptionModelId) -> String {
    format!(
        "{} isn't downloaded. Download it or choose another model in Yap → Models.",
        model.name()
    )
}

/// Stopping early leaves the model to finish in the background, as it can't be interrupted.
async fn transcribe_on_device(
    data_dir: &Path,
    model: TranscriptionModelId,
    samples: &Samples,
) -> Result<String> {
    let (dir, samples) = (data_dir.to_owned(), Arc::clone(samples));
    telemetry::check(telemetry::Fault::ModelCorrupt)?;
    Ok(tokio::task::spawn_blocking(move || {
        local_asr::transcribe_samples(&dir, model, &samples)
    })
    .await??)
}

async fn transcribe(
    data_dir: &Path,
    session: Option<GoogleSpeechSession>,
    plan: TranscriptionPlan,
    samples: &Samples,
    check_speech: bool,
    cleanup: bool,
) -> Result<Option<String>> {
    if check_speech && !audio_utils::has_speech(samples, HistoryStore::SAMPLE_RATE as usize) {
        return Ok(None);
    }
    let started = Instant::now();
    telemetry::event("transcribe_start", || {
        json!({ "engine": engine(plan.primary), "model": plan.primary.as_str(), "samples": samples.len() })
    });
    let (text, model) = match session {
        Some(session) => match (session.finish().await, plan.fallback) {
            (Ok(text), _) => (text, plan.primary),
            (Err(e), Some(fallback)) => {
                config::log_line(&format!("{} failed ({e}), using {fallback}", plan.primary));
                (transcribe_on_device(data_dir, fallback, samples).await?, fallback)
            }
            (Err(e), None) => return Err(e.into()),
        },
        // Never falls back to the cloud: the user chose to keep audio on this computer.
        None => (
            transcribe_on_device(data_dir, plan.primary, samples).await?,
            plan.primary,
        ),
    };
    let trimmed = text.trim().to_string();
    telemetry::event("transcribe_done", || {
        json!({
            "engine": engine(model),
            "model": model.as_str(),
            "text": trimmed,
            "fallback_used": model != plan.primary,
            "elapsed_ms": telemetry::millis(started.elapsed()),
        })
    });
    if trimmed.is_empty() {
        return Ok(None);
    }
    Ok(Some(if cleanup {
        clean_up(data_dir, trimmed, model).await
    } else {
        trimmed
    }))
}

fn engine(model: TranscriptionModelId) -> &'static str {
    if model.is_on_device() { "local" } else { "cloud" }
}

/// Returns `text` as it is if the cleanup model isn't installed, fails, or takes too long.
async fn clean_up(data_dir: &Path, text: String, model: TranscriptionModelId) -> String {
    if !yap_core::cleanup::installed(data_dir) {
        return text;
    }
    let started = Instant::now();
    let (dir, raw) = (data_dir.to_owned(), text.clone());
    let work = tokio::task::spawn_blocking(move || {
        yap_core::cleanup::clean_for(&dir, &raw, model.cleanup_asr())
    });
    let cleaned = match tokio::time::timeout(Duration::from_secs(10), work).await {
        Ok(Ok(cleaned)) => cleaned,
        _ => text.clone(),
    };
    telemetry::event("cleanup_done", || {
        json!({
            "raw_text": text,
            "text": cleaned,
            "elapsed_ms": telemetry::millis(started.elapsed()),
        })
    });
    cleaned
}

async fn settle(
    ui: &mut Ui,
    paster: &mut Paster,
    context: Option<&FocusWatcher>,
    last: &mut Option<String>,
    result: Result<Option<String>>,
    failed: FailedRecording,
) -> Option<FailedRecording> {
    let (why, problem) = match result {
        Ok(Some(text)) => {
            let saving = tokio::task::spawn_blocking({
                let text = text.clone();
                move || {
                    config::history_dir()
                        .and_then(|dir| {
                            HistoryStore::save_in(&text, &failed.samples, &dir).map_err(Into::into)
                        })
                        .inspect_err(|e| config::log_line(&format!("couldn't save history: {e}")))
                        .ok()
                        .map(|entry| entry.id)
                }
            });
            let pasted = deliver(ui, paster, context, &text).await;
            if last.is_none() {
                ui.tray.update(|t| t.has_last = true).await;
            }
            if telemetry::is_logging() {
                let saved = saving.await.ok().flatten();
                telemetry::paste_done(&text, pasted, saved);
            }
            *last = Some(text);
            return None;
        }
        Ok(None) => (HudFailure::NoSpeech, "no speech detected".to_string()),
        Err(e) => (HudFailure::Error, format!("{e:#}")),
    };
    telemetry::event("transcribe_failed", || {
        json!({
            "engine": engine(failed.recorded_for),
            "error": problem,
            "no_speech": why == HudFailure::NoSpeech,
            "retained_for_retry": !failed.samples.is_empty(),
        })
    });
    config::log_line(&problem);
    if !ui.hud.is_available() {
        desktop::notify("Transcription failed", &problem);
    }
    ui.set(State::Failed { why }).await;
    Some(failed)
}

async fn cancel(ui: &mut Ui, failed: FailedRecording) -> Option<FailedRecording> {
    config::log_line("dictation cancelled");
    telemetry::event("cancelled", || json!({ "retained_for_retry": !failed.samples.is_empty() }));
    ui.set(State::Failed {
        why: HudFailure::Cancelled,
    })
    .await;
    Some(failed)
}

async fn unless_dismissed<T>(
    work: impl Future<Output = T>,
    inbox: &mut Inbox,
    quit: &mut bool,
) -> Option<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return Some(done),
            event = inbox.events.recv() => match event {
                Some(Event::Dismiss) => return None,
                Some(Event::Quit) => *quit = true,
                Some(event) => inbox.put_off(event),
                None => return Some(work.await),
            },
        }
    }
}

/// `context` only affects what is pasted. History, Paste Last and the copy card keep `text` as it is.
/// Returns whether an app took the text.
async fn deliver(
    ui: &mut Ui,
    paster: &mut Paster,
    context: Option<&FocusWatcher>,
    text: &str,
) -> bool {
    match paster.paste(text, context).await {
        Ok(true) => {
            ui.set(State::Idle).await;
            return true;
        }
        Ok(false) => ui.offer(text).await,
        Err(e) => {
            config::log_line(&format!("paste failed: {e:#}"));
            ui.offer(text).await;
        }
    }
    false
}

/// Tells a test that the main loop listens to commands again.
fn log_ready_for_commands() {
    telemetry::event("idle", || json!({}));
}

/// Runs one request to the daemon.
fn ask(request: impl Future<Output = Result<()>>) -> Result<()> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(request)
}

fn start_recording(args: impl Iterator<Item = String>) -> Result<()> {
    let (mut hold, mut wav) = (false, None);
    let mut args = args;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--hold" => hold = true,
            "--wav" => wav = Some(args.next().context("--wav needs a file")?),
            _ => anyhow::bail!("unknown option {arg}"),
        }
    }
    // The daemon may run in another folder.
    let wav = match wav {
        Some(wav) if !wav.is_empty() => Some(std::path::absolute(wav)?.to_string_lossy().into_owned()),
        wav => wav,
    };
    ask(control::start_recording(hold, wav))
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => tokio::runtime::Builder::new_multi_thread()
            // The daemon loop runs on the calling thread. D-Bus and audio readers share one
            // async worker, with blocking I/O and the Wayland HUD on separate threads.
            .worker_threads(1)
            .enable_all()
            .build()?
            .block_on(run_daemon()),
        Some("--toggle") => ask(control::toggle()),
        Some("--start-recording") => start_recording(args),
        Some("--stop-recording") => ask(control::stop_recording()),
        Some("--open-tab") => ask(control::open_tab(args.next().unwrap_or_default())),
        Some("--close-window") => ask(window::close()),
        Some("--status") => ask(async {
            println!("{}", control::status().await?);
            Ok(())
        }),
        Some("--set-fault") => ask(control::set_fault(args.next().context("which fault?")?)),
        Some("--test-action") => ask(control::test_action(args.next().context("which action?")?)),
        Some("--bench-components") => bench::run(Path::new(&args.next().context("which file?")?)),
        Some("--window") => {
            let tab = args.next().unwrap_or_else(|| "history".to_string());
            window::run(&tab)
        }
        Some("-V" | "--version") => {
            println!("yap {VERSION}");
            Ok(())
        }
        Some("-h" | "--help") => {
            println!("{USAGE}");
            Ok(())
        }
        Some(arg) => {
            eprintln!("yap: unknown option {arg}\n\n{USAGE}");
            std::process::exit(2);
        }
    }
}

async fn run_daemon() -> Result<()> {
    let env = DesktopEnv::detect();
    config::log_line(&format!("starting Yap {VERSION} on {}", env.display_name()));

    let mut cfg = config::load();
    let data_dir = config::data_dir()?;
    let toggle_mode = Arc::new(AtomicBool::new(cfg.shortcut_mode.is_toggle()));
    let (events_tx, events) = mpsc::unbounded_channel();
    let mut inbox = Inbox {
        events,
        waiting: VecDeque::new(),
    };
    let (bindings_tx, mut bindings_rx) = tokio::sync::watch::channel(Bindings::default());
    let rebinder = shortcut::RebinderSlot::default();
    let portal = async {
        if let Err(e) = ashpd::register_host_app(APP_ID.parse().expect("valid app id")).await {
            config::log_line(&format!("couldn't register {APP_ID} with portal: {e}"));
        }
    };
    let devices = tokio::task::spawn_blocking(audio::list_input_devices);
    tokio::task::spawn_blocking(audio::prepare_recording);
    let history = tokio::task::spawn_blocking(|| {
        config::history_dir()
            .ok()
            .and_then(|dir| HistoryStore::latest_in(&dir))
            .map(|entry| entry.text)
    });
    let mut active_mic = None;
    let mut devices_loaded = false;

    let tray = YapTray {
        state: State::Idle,
        icon: tray_icon(),
        events: events_tx.clone(),
        bindings: Bindings::default(),
        has_last: false,
        toggle_mode: toggle_mode.clone(),
        devices: Vec::new(),
        selected_mic_id: cfg.selected_mic_id.clone(),
    };
    let hud = Hud::spawn(events_tx.clone());
    let (control, tray, _) = tokio::join!(
        control::serve(events_tx.clone(), bindings_rx.clone(), rebinder.clone()),
        tray.assume_sni_available(true).spawn(),
        portal,
    );
    let _control = control?;
    let mut ui = Ui {
        tray: tray?,
        hud_visible: hud.visibility(),
        hud,
        state: State::Idle,
        offering: false,
    };

    for kind in [
        tokio::signal::unix::SignalKind::terminate(),
        tokio::signal::unix::SignalKind::interrupt(),
    ] {
        let mut signal = tokio::signal::unix::signal(kind)?;
        let tx = events_tx.clone();
        tokio::spawn(async move {
            signal.recv().await;
            let _ = tx.send(Event::Quit);
        });
    }

    let bindings_shown = bindings_rx.clone();
    tokio::spawn({
        let tray = ui.tray.clone();
        async move {
            while bindings_rx.changed().await.is_ok() {
                let bound = bindings_rx.borrow_and_update().clone();
                tray.update(|t| t.bindings = bound).await;
            }
        }
    });

    let told_marker = config::data_dir().map(|d| d.join("shortcut-unavailable"));
    let shortcut = match Shortcut::register(
        events_tx.clone(),
        ui.hud.visibility(),
        bindings_tx,
        toggle_mode.clone(),
        rebinder,
    )
    .await
    {
        Ok(s) => {
            if let Ok(marker) = &told_marker {
                let _ = std::fs::remove_file(marker);
            }
            Some(s)
        }
        Err(e) => {
            config::log_line(&format!("global shortcut unavailable: {e:#}"));
            // Setup explains this better.
            if cfg.has_completed_onboarding && told_marker.as_ref().is_ok_and(|m| !m.exists()) {
                desktop::notify(
                    "Yap: global shortcut unavailable",
                    &format!(
                        "{e:#}\n\nBind \"yap --toggle\" to a key in your desktop's keyboard settings, or use the tray icon."
                    ),
                );
                if let Ok(marker) = &told_marker {
                    if let Some(parent) = marker.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(marker, "");
                }
            }
            None
        }
    };

    let mut paster = Paster::new();
    config::log_line(&format!(
        "paste backend: {}",
        if paster.has_uinput() {
            "/dev/uinput"
        } else {
            "XDG RemoteDesktop portal"
        }
    ));
    let muter = MediaMuter::default();
    let mut context = cfg.smart_context_formatting.then(FocusWatcher::spawn);
    let mut active: Option<ActiveRecording> = None;
    let mut failed: Option<FailedRecording> = None;

    let mut last = history.await.unwrap_or_default();
    if last.is_some() {
        ui.tray.update(|t| t.has_last = true).await;
    }

    tokio::spawn({
        let events = events_tx.clone();
        async move {
            let _ = events.send(Event::InitialDevices(devices.await.unwrap_or_default()));
            audio::watch_devices(|| events.send(Event::DevicesChanged).is_ok()).await;
        }
    });
    tokio::spawn({
        let events = events_tx.clone();
        async move {
            // Once per start, so that an idle Yap has no timer.
            tokio::time::sleep(UPDATE_CHECK_DELAY).await;
            if let Ok(updater::UpdateCheckResult::Available(release)) =
                updater::check_for_updates().await
            {
                let _ = events.send(Event::UpdateAvailable(release.version));
            }
        }
    });

    let mut quit = inbox.drain();
    set_state_name(State::Idle.name());
    telemetry::event("app_ready", || {
        json!({
            "startup_ms": telemetry::since_process_start().map(telemetry::millis),
            "rss_kb": telemetry::usage().rss_kb,
            "version": VERSION,
            "onboarding": !cfg.has_completed_onboarding,
            "shortcuts": shortcut.is_some(),
            "hud": ui.hud.is_available(),
            "uinput": paster.has_uinput(),
        })
    });
    if !quit && !cfg.has_completed_onboarding {
        window::open("onboarding");
    }

    while !quit {
        let Some(event) = inbox.next().await else {
            break;
        };

        match (event, active.take()) {
            (Event::Quit, cur) => {
                if let Some(rec) = cur {
                    rec.cancel_session();
                }
                muter.restore();
                quit = true;
            }
            (Event::ReloadConfig, cur) => {
                active = cur;
                let old = std::mem::replace(&mut cfg, config::load());
                if !cfg.cleanup_enabled {
                    yap_core::cleanup::unload();
                }
                // Also after deleting the model, which makes the window choose another one.
                if old.transcription_model != cfg.transcription_model
                    || old.fallback_model != cfg.fallback_model
                {
                    local_asr::unload();
                }
                if old.smart_context_formatting != cfg.smart_context_formatting {
                    context = cfg.smart_context_formatting.then(FocusWatcher::spawn);
                }
                toggle_mode.store(cfg.shortcut_mode.is_toggle(), Ordering::Relaxed);
                let devs = refresh_devices(&ui, &cfg).await;
                active_mic = mic_id(&devs, &cfg);
                devices_loaded = true;
            }
            (Event::InitialDevices(devices), cur) => {
                active = cur;
                if !devices_loaded {
                    active_mic = mic_id(&devices, &cfg);
                    show_devices(&ui, &cfg, devices).await;
                    devices_loaded = true;
                }
            }
            (Event::RefreshDevices, cur) => {
                active = cur;
                let devs = refresh_devices(&ui, &cfg).await;
                active_mic = mic_id(&devs, &cfg);
                devices_loaded = true;
            }
            (Event::DevicesChanged, cur) => {
                active = cur;
                let devs = refresh_devices(&ui, &cfg).await;
                let mic = audio::active_device(&devs, cfg.selected_mic_id.as_deref());
                let changed = active_mic.as_deref() != mic.map(|mic| mic.id.as_str());
                if let Some(mic) = mic.filter(|_| changed && ui.can_interrupt()) {
                    ui.notice(format!("Using {}", mic.name), NoticeIcon::Mic);
                }
                active_mic = mic.map(|mic| mic.id.clone());
            }
            (Event::UpdateAvailable(version), cur) => {
                active = cur;
                // About offers the update either way.
                if ui.can_interrupt() && ui.is_hidden() && !window::is_open().await {
                    let what = if updater::can_install(&updater::install_mode()) {
                        "open About to install"
                    } else {
                        "see About"
                    };
                    ui.notice(
                        format!("Update v{version} available — {what}"),
                        NoticeIcon::Check,
                    );
                }
            }
            (Event::FinishOnboarding { announce }, cur) => {
                active = cur;
                cfg.has_completed_onboarding = true;
                if announce && ui.can_interrupt() {
                    ui.notice(ready_notice(&bindings_shown.borrow(), &cfg), NoticeIcon::Check);
                }
            }
            (Event::SetShortcutMode(mode), cur) => {
                active = cur;
                cfg.shortcut_mode = mode;
                toggle_mode.store(mode.is_toggle(), Ordering::Relaxed);
                if let Err(e) = config::update(|saved| saved.shortcut_mode = mode) {
                    config::log_line(&format!("couldn't save shortcut mode: {e:#}"));
                }
                ui.tray.update(|_| {}).await;
            }
            (Event::SelectMic(mic_id), cur) => {
                active = cur;
                cfg.selected_mic_id = mic_id.clone();
                if let Err(e) = config::update(|saved| saved.selected_mic_id = mic_id.clone()) {
                    config::log_line(&format!("couldn't save microphone: {e:#}"));
                }
                let devs = refresh_devices(&ui, &cfg).await;
                active_mic = self::mic_id(&devs, &cfg);
                devices_loaded = true;
                let label = match mic_id.as_deref() {
                    Some(id) => audio::active_device(&devs, Some(id))
                        .map_or_else(|| "Selected microphone".to_string(), |d| d.name.clone()),
                    None => "System Default".to_string(),
                };
                ui.notice(format!("Using {label}"), NoticeIcon::Mic);
            }
            (Event::StartHold, None) => {
                failed = None;
                active = start_dictation(&mut ui, &muter, &cfg, &data_dir, false).await;
            }
            (Event::Start | Event::Toggle | Event::ToggleHandsFree, None) => {
                failed = None;
                active = start_dictation(&mut ui, &muter, &cfg, &data_dir, true).await;
            }
            // Pressing hands-free while holding locks the session into hands-free mode!
            (Event::ToggleHandsFree, Some(mut rec)) if !rec.hands_free => {
                rec.hands_free = true;
                ui.set(State::Recording { hands_free: true }).await;
                active = Some(rec);
            }
            // Releasing the hold shortcut after locking into hands-free keeps recording.
            (Event::StopHold, Some(rec)) if rec.hands_free => {
                active = Some(rec);
            }
            // Pressing Push-to-Talk while already in Hands-Free finishes dictation (matching macOS/Windows).
            (Event::StartHold, Some(rec)) if rec.hands_free => {
                failed = finish_dictation(
                    &mut ui,
                    &muter,
                    &mut paster,
                    context.as_ref(),
                    &mut last,
                    &cfg,
                    &data_dir,
                    rec,
                    &mut inbox,
                    &mut quit,
                )
                .await;
            }
            (Event::Toggle | Event::ToggleHandsFree | Event::StopHold | Event::StopHud, Some(rec)) => {
                failed = finish_dictation(
                    &mut ui,
                    &muter,
                    &mut paster,
                    context.as_ref(),
                    &mut last,
                    &cfg,
                    &data_dir,
                    rec,
                    &mut inbox,
                    &mut quit,
                )
                .await;
            }
            (Event::Start | Event::StartHold | Event::Retry | Event::PasteLast, Some(rec)) => {
                active = Some(rec);
            }
            (Event::StopHold | Event::StopHud, None) => {}
            (Event::Dismiss, None) => {
                failed = None;
                ui.set(State::Idle).await;
            }
            (Event::Dismiss, Some(rec)) => {
                rec.cancel_session();
                muter.restore();
                let recorded_for = rec.plan.primary;
                match rec.recording.stop().await {
                    Ok(samples) => {
                        log_recorded(&samples);
                        failed = cancel(
                            &mut ui,
                            FailedRecording {
                                samples: Arc::new(samples),
                                recorded_for,
                            },
                        )
                        .await
                    }
                    Err(e) => {
                        config::log_line(&format!("cancel stop failed: {e:#}"));
                        ui.set(State::Idle).await;
                    }
                }
            }
            (Event::PasteLast, None) => {
                let Some(text) = last.clone() else {
                    continue;
                };
                let pasted = deliver(&mut ui, &mut paster, context.as_ref(), &text).await;
                telemetry::paste_done(&text, pasted, None);
                quit |= inbox.drain();
                log_ready_for_commands();
            }
            (Event::CopyLast, cur) => {
                active = cur;
                if let Some(text) = &last {
                    if let Err(e) = desktop::copy_to_clipboard(text).await {
                        desktop::notify("Couldn't copy", &format!("{e:#}"));
                    }
                }
            }
            (Event::Retry, None) => {
                let Some(prev) = failed.take() else {
                    continue;
                };
                let plan = retry_plan(prev.recorded_for, &cfg, &data_dir);
                if let Some(model) = plan.missing_primary {
                    // Keeps the recording, so that Retry works once this is sorted out.
                    config::log_line(&not_downloaded(model));
                    desktop::notify("Couldn't transcribe", &not_downloaded(model));
                    ui.set(State::Failed {
                        why: HudFailure::Error,
                    })
                    .await;
                    failed = Some(prev);
                    continue;
                }
                ui.set(State::Transcribing).await;
                let session = plan
                    .uses_cloud()
                    .then(|| GoogleSpeechSession::replay(&prev.samples));
                let work = transcribe(
                    &data_dir,
                    session,
                    plan,
                    &prev.samples,
                    false,
                    cfg.cleanup_enabled,
                );
                failed = match unless_dismissed(work, &mut inbox, &mut quit).await {
                    Some(result) => {
                        let context = context.as_ref();
                        settle(&mut ui, &mut paster, context, &mut last, result, prev).await
                    }
                    None => cancel(&mut ui, prev).await,
                };
                quit |= inbox.drain();
                log_ready_for_commands();
            }
        }
    }

    muter.restore();
    ui.set(State::Idle).await;
    if let Some(s) = &shortcut {
        s.unregister().await;
    }
    Ok(())
}

/// Lists the microphones again and shows them in the tray menu.
async fn refresh_devices(ui: &Ui, cfg: &LinuxConfig) -> Vec<AudioInputDevice> {
    let devices = tokio::task::spawn_blocking(audio::list_input_devices)
        .await
        .unwrap_or_default();
    show_devices(ui, cfg, devices.clone()).await;
    devices
}

async fn show_devices(ui: &Ui, cfg: &LinuxConfig, devices: Vec<AudioInputDevice>) {
    let selected = cfg.selected_mic_id.clone();
    ui.tray
        .update(move |t| {
            t.selected_mic_id = selected;
            t.devices = devices;
        })
        .await;
}

fn mic_id(devices: &[AudioInputDevice], cfg: &LinuxConfig) -> Option<String> {
    audio::active_device(devices, cfg.selected_mic_id.as_deref()).map(|mic| mic.id.clone())
}

fn ready_notice(bindings: &Bindings, cfg: &LinuxConfig) -> String {
    let keys = shortcut::label(&bindings.push_to_talk);
    match (keys, shortcut::label(&bindings.hands_free)) {
        (Some(keys), _) if cfg.shortcut_mode.is_toggle() => format!("Ready — press {keys} anywhere"),
        (Some(keys), _) => format!("Ready — hold {keys} anywhere"),
        (None, Some(keys)) => format!("Ready — press {keys} anywhere"),
        (None, None) => "Ready — use the tray icon or yap --toggle".into(),
    }
}

async fn start_dictation(
    ui: &mut Ui,
    muter: &MediaMuter,
    cfg: &LinuxConfig,
    data_dir: &Path,
    hands_free: bool,
) -> Option<ActiveRecording> {
    let plan = transcription_plan(cfg, data_dir);
    if let Some(model) = plan.missing_primary {
        // Never upload instead: the user chose to keep audio on this computer.
        config::log_line(&not_downloaded(model));
        ui.set(State::Idle).await;
        ui.notice(
            "Model isn't downloaded — get it or switch in Models",
            NoticeIcon::Mic,
        );
        return None;
    }

    if cfg.sound_effects_enabled {
        audio::play_chime(true);
    }
    if cfg.mute_media_while_dictating {
        muter.mute_after(if cfg.sound_effects_enabled {
            CHIME_BEFORE_MUTE
        } else {
            Duration::ZERO
        });
    }

    let session = plan.uses_cloud().then(GoogleSpeechSession::new);
    let audio_tx = session.as_ref().map(GoogleSpeechSession::audio_sender);
    let hud = ui.hud.clone();
    match Recording::start(cfg.selected_mic_id.as_deref(), audio_tx, move |level| {
        hud.set_level(level)
    }) {
        Ok(recording) => {
            // Loads the model while the user speaks. Does nothing for Yap Cloud.
            local_asr::prewarm(data_dir, plan.primary);
            ui.set(State::Recording { hands_free }).await;
            telemetry::event("record_start", || {
                json!({
                    "mode": if hands_free { "hands_free" } else { "hold" },
                    "audio_source": telemetry::audio_source(),
                    "engine": engine(plan.primary),
                })
            });
            Some(ActiveRecording {
                recording,
                session,
                plan,
                hands_free,
            })
        }
        Err(e) => {
            if let Some(session) = session {
                session.cancel();
            }
            muter.restore();
            config::log_line(&format!("couldn't start recording: {e:#}"));
            telemetry::event("record_failed", || json!({ "error": format!("{e:#}") }));
            desktop::notify("Couldn't start recording", &format!("{e:#}"));
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish_dictation(
    ui: &mut Ui,
    muter: &MediaMuter,
    paster: &mut Paster,
    context: Option<&FocusWatcher>,
    last: &mut Option<String>,
    cfg: &LinuxConfig,
    data_dir: &Path,
    rec: ActiveRecording,
    inbox: &mut Inbox,
    quit: &mut bool,
) -> Option<FailedRecording> {
    telemetry::mark_release();
    muter.restore();
    if cfg.sound_effects_enabled {
        audio::play_chime(false);
    }
    ui.set(State::Transcribing).await;
    let recorded_for = rec.plan.primary;
    let failed = match rec.recording.stop().await {
        Ok(samples) => {
            let samples = Arc::new(samples);
            log_recorded(&samples);
            let work = transcribe(
                data_dir,
                rec.session,
                rec.plan,
                &samples,
                true,
                cfg.cleanup_enabled,
            );
            let outcome = unless_dismissed(work, inbox, quit).await;
            let recording = FailedRecording {
                samples,
                recorded_for,
            };
            match outcome {
                Some(result) => settle(ui, paster, context, last, result, recording).await,
                None => cancel(ui, recording).await,
            }
        }
        Err(e) => {
            // Dropping the session cancels it.
            config::log_line(&format!("recording failed: {e:#}"));
            telemetry::event("record_failed", || json!({ "error": format!("{e:#}") }));
            desktop::notify("Recording failed", &format!("{e:#}"));
            ui.set(State::Idle).await;
            None
        }
    };
    *quit |= inbox.drain();
    log_ready_for_commands();
    failed
}

fn log_recorded(samples: &[i16]) {
    telemetry::event("record_stop", || {
        json!({
            "samples": samples.len(),
            "duration_ms": samples.len() as f64 * 1000.0 / f64::from(HistoryStore::SAMPLE_RATE),
        })
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use TranscriptionModelId::{Cloud, CohereTranscribe2Nano, ParakeetV2, ParakeetV3};

    /// Pretends that `models` are downloaded.
    fn data_dir(name: &str, models: &[TranscriptionModelId]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("yap-linux-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for &model in models {
            let folder = local_asr::model_dir(&dir, model);
            std::fs::create_dir_all(&folder).unwrap();
            for file in local_asr::descriptor(model).unwrap().files {
                std::fs::write(folder.join(file.filename), "x").unwrap();
            }
        }
        dir
    }

    /// A session that fails like one without a network connection, without contacting anything.
    fn offline_session() -> GoogleSpeechSession {
        let nowhere = reqwest::Proxy::all("http://127.0.0.1:1").unwrap();
        let client = reqwest::Client::builder().proxy(nowhere).build().unwrap();
        GoogleSpeechSession::with_client(client)
    }

    #[test]
    fn plan_follows_the_config_and_what_is_downloaded() {
        let dir = data_dir("plan-test", &[ParakeetV3]);
        let plan = |primary, enabled, fallback| {
            let cfg = LinuxConfig {
                transcription_model: primary,
                offline_fallback_enabled: enabled,
                fallback_model: fallback,
                ..LinuxConfig::default()
            };
            transcription_plan(&cfg, &dir)
        };
        assert_eq!(plan(Cloud, true, Some(ParakeetV3)).fallback, Some(ParakeetV3));
        assert_eq!(plan(Cloud, false, Some(ParakeetV3)).fallback, None);
        assert_eq!(plan(Cloud, true, Some(ParakeetV2)).fallback, None, "not downloaded");
        assert_eq!(plan(Cloud, true, None).fallback, None);

        let local = plan(ParakeetV3, true, Some(ParakeetV3));
        assert!(!local.uses_cloud() && local.fallback.is_none() && local.missing_primary.is_none());
        let missing = plan(CohereTranscribe2Nano, true, Some(ParakeetV3));
        assert_eq!(missing.missing_primary, Some(CohereTranscribe2Nano));
        assert!(!missing.uses_cloud() && missing.fallback.is_none());

        // Audio captured under an on-device model never retries in Yap Cloud, even after switching
        // settings to Cloud or deleting the model.
        let cloud_cfg = LinuxConfig {
            transcription_model: Cloud,
            ..LinuxConfig::default()
        };
        let keep_local = retry_plan(ParakeetV3, &cloud_cfg, &dir);
        assert_eq!(keep_local.primary, ParakeetV3);
        assert!(!keep_local.uses_cloud());
        let deleted_local = retry_plan(CohereTranscribe2Nano, &cloud_cfg, &dir);
        assert_eq!(deleted_local.missing_primary, Some(CohereTranscribe2Nano));
        assert!(!deleted_local.uses_cloud());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn without_a_fallback_a_network_error_is_reported() {
        let plan = TranscriptionPlan::resolve(Cloud, true, None, |_| true);
        let dir = data_dir("no-fallback-test", &[]);
        let samples = Arc::new(vec![0; 16_000]);
        let result =
            transcribe(&dir, Some(offline_session()), plan, &samples, false, false).await;
        assert!(result.is_err());
    }

    /// Runs a real model from `$YAP_ASR_TEST_DIR/models` on `$YAP_ASR_TEST_DIR/audio/jfk.wav`.
    #[tokio::test]
    async fn real_model_transcribes_offline() {
        let Some(dir) = std::env::var_os("YAP_ASR_TEST_DIR").map(std::path::PathBuf::from) else {
            return;
        };
        let wav = std::fs::read(dir.join("audio/jfk.wav")).unwrap();
        let start = wav.windows(4).position(|tag| tag == b"data").unwrap() + 8;
        let samples = Arc::new(audio_utils::pcm_le_bytes_to_i16(&wav[start..]));
        let expected = "And so, my fellow Americans, ask not what your country can do for you, \
                        ask what you can do for your country.";
        let ready = |model| local_asr::is_downloaded(&dir, model);
        let model = [CohereTranscribe2Nano, ParakeetV2, ParakeetV3]
            .into_iter()
            .find(|&model| ready(model))
            .expect("a downloaded model");

        // Yap Cloud can't be reached.
        let plan = TranscriptionPlan::resolve(Cloud, true, Some(model), ready);
        let text = transcribe(&dir, Some(offline_session()), plan, &samples, true, false).await;
        assert_eq!(text.unwrap().as_deref(), Some(expected));

        // The model is the user's choice.
        let plan = TranscriptionPlan::resolve(model, true, None, ready);
        let text = transcribe(&dir, None, plan, &samples, true, true).await;
        assert_eq!(text.unwrap().as_deref(), Some(expected));
        local_asr::unload();
    }

    #[test]
    fn settings_wait_while_busy_but_commands_do_not() {
        let (tx, events) = mpsc::unbounded_channel();
        let mut inbox = Inbox {
            events,
            waiting: VecDeque::new(),
        };
        for event in [Event::Toggle, Event::ReloadConfig, Event::Retry, Event::DevicesChanged] {
            tx.send(event).unwrap();
        }
        assert!(!inbox.drain());
        assert_eq!(inbox.waiting, [Event::ReloadConfig, Event::DevicesChanged]);
        tx.send(Event::Quit).unwrap();
        assert!(inbox.drain());
    }

    #[test]
    fn ready_notice_names_the_shortcut() {
        let bindings = Bindings {
            push_to_talk: vec![0x0400_0020],
            hands_free: vec![0x0600_0020],
            paste_last: Vec::new(),
        };
        let mut cfg = LinuxConfig::default();
        assert_eq!(ready_notice(&bindings, &cfg), "Ready — hold Ctrl+Space anywhere");
        cfg.shortcut_mode = ShortcutMode::Toggle;
        assert_eq!(ready_notice(&bindings, &cfg), "Ready — press Ctrl+Space anywhere");
        assert_eq!(
            ready_notice(&Bindings::default(), &cfg),
            "Ready — use the tray icon or yap --toggle"
        );
    }
}
