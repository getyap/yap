mod backend;
mod config;
mod control;
mod updater;
mod window;

use std::future::Future;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::Result;
use ksni::TrayMethods;
use tokio::sync::mpsc;
use yap_core::audio_utils;
use yap_core::google_speech::GoogleSpeechSession;
use yap_core::history::HistoryStore;
use yap_core::hud_render::{HudFailure, NoticeIcon};

use backend::audio::{self, AudioInputDevice, MediaMuter, Recording};
use backend::hud::Hud;
use backend::paste::Paster;
use backend::shortcut::{self, Bindings, Shortcut};
use backend::{DesktopEnv, desktop};
use config::{APP_ID, LinuxConfig, ShortcutMode, VERSION};

const USAGE: &str = "usage: yap [--toggle | --window [history|settings|about] | --version]

With no options, starts the Yap background daemon (tray icon, HUD, global shortcuts).
  --toggle                      Start or stop recording in the running Yap daemon.
  --window [history|settings|about]
                                Open or focus the Yap window on the chosen page.
  --version                     Print version information.";

const TRAY_ICON_SIZE: u32 = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Toggle,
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
    SelectMic(Option<String>),
    SetShortcutMode(ShortcutMode),
    Quit,
}

#[derive(Clone, Copy, Debug)]
enum State {
    Idle,
    Recording { hands_free: bool },
    Transcribing,
    Failed { why: HudFailure },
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
}

impl Ui {
    async fn set(&mut self, state: State) {
        self.tray.update(|t| t.state = state).await;
        match state {
            State::Recording { hands_free } => self.hud.show_recording(hands_free),
            State::Transcribing => self.hud.busy(),
            State::Failed { why } => self.hud.fail(why),
            State::Idle => self.hud.hide(),
        }
    }

    async fn offer(&mut self, text: &str) {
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
    session: GoogleSpeechSession,
    hands_free: bool,
}

async fn transcribe(
    session: GoogleSpeechSession,
    samples: &[i16],
    check_speech: bool,
    cleanup: bool,
) -> Result<Option<String>> {
    if check_speech && !audio_utils::has_speech(samples, HistoryStore::SAMPLE_RATE as usize) {
        session.cancel();
        return Ok(None);
    }
    let text = session.finish().await?;
    let trimmed = text.trim().to_string();
    if trimmed.is_empty() { return Ok(None); }
    if cleanup {
        if let Ok(dir) = config::data_dir() {
            return Ok(Some(yap_core::cleanup::clean(dir, trimmed).await));
        }
    }
    Ok(Some(trimmed))
}

async fn settle(
    ui: &mut Ui,
    paster: &mut Paster,
    last: &mut Option<String>,
    result: Result<Option<String>>,
    samples: Vec<i16>,
) -> Option<Vec<i16>> {
    let (why, problem) = match result {
        Ok(Some(text)) => {
            ui.tray.update(|t| t.has_last = true).await;
            if let Ok(hist_dir) = config::history_dir() {
                let text_clone = text.clone();
                tokio::task::spawn_blocking(move || {
                    if let Err(e) = HistoryStore::save_in(&text_clone, &samples, &hist_dir) {
                        config::log_line(&format!("couldn't save history: {e}"));
                    }
                });
            }
            deliver(ui, paster, &text).await;
            *last = Some(text);
            return None;
        }
        Ok(None) => (HudFailure::NoSpeech, "no speech detected".to_string()),
        Err(e) => (HudFailure::Error, format!("{e:#}")),
    };
    config::log_line(&problem);
    if !ui.hud.is_available() {
        desktop::notify("Transcription failed", &problem);
    }
    ui.set(State::Failed { why }).await;
    Some(samples)
}

async fn cancel(ui: &mut Ui, samples: Vec<i16>) -> Option<Vec<i16>> {
    config::log_line("dictation cancelled");
    ui.set(State::Failed {
        why: HudFailure::Cancelled,
    })
    .await;
    Some(samples)
}

async fn unless_dismissed<T>(
    work: impl Future<Output = T>,
    events: &mut mpsc::UnboundedReceiver<Event>,
    quit: &mut bool,
) -> Option<T> {
    tokio::pin!(work);
    loop {
        tokio::select! {
            done = &mut work => return Some(done),
            event = events.recv() => match event {
                Some(Event::Dismiss) => return None,
                Some(Event::Quit) => *quit = true,
                Some(_) => {}
                None => return Some(work.await),
            },
        }
    }
}

async fn deliver(ui: &mut Ui, paster: &mut Paster, text: &str) {
    match paster.paste(text).await {
        Ok(true) => ui.set(State::Idle).await,
        Ok(false) => ui.offer(text).await,
        Err(e) => {
            config::log_line(&format!("paste failed: {e:#}"));
            ui.offer(text).await;
        }
    }
}

fn drain(events: &mut mpsc::UnboundedReceiver<Event>) -> bool {
    let mut quit = false;
    while let Ok(event) = events.try_recv() {
        quit |= event == Event::Quit;
    }
    quit
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None => tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?
            .block_on(run_daemon()),
        Some("--toggle") => tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(control::toggle()),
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

    if let Err(e) = ashpd::register_host_app(APP_ID.parse().expect("valid app id")).await {
        config::log_line(&format!("couldn't register {APP_ID} with portal: {e}"));
    }

    let mut cfg = config::load();
    let toggle_mode = Arc::new(AtomicBool::new(cfg.shortcut_mode.is_toggle()));
    let (events_tx, mut events) = mpsc::unbounded_channel();
    let (bindings_tx, mut bindings_rx) = tokio::sync::watch::channel(Bindings::default());
    let _control = control::serve(events_tx.clone(), bindings_rx.clone()).await?;

    let devices = tokio::task::spawn_blocking(audio::list_input_devices)
        .await
        .unwrap_or_default();

    let tray = YapTray {
        state: State::Idle,
        icon: tray_icon(),
        events: events_tx.clone(),
        bindings: Bindings::default(),
        has_last: false,
        toggle_mode: toggle_mode.clone(),
        devices,
        selected_mic_id: cfg.selected_mic_id.clone(),
    };
    let tray = tray.assume_sni_available(true).spawn().await?;
    let mut ui = Ui {
        tray,
        hud: Hud::spawn(events_tx.clone()),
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
            if told_marker.as_ref().is_ok_and(|m| !m.exists()) {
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
    let mut muter = MediaMuter::new();
    let mut active: Option<ActiveRecording> = None;
    let mut failed: Option<Vec<i16>> = None;

    let mut last: Option<String> = config::history_dir()
        .ok()
        .and_then(|dir| HistoryStore::latest_in(&dir))
        .map(|entry| entry.text);
    ui.tray.update(|t| t.has_last = last.is_some()).await;

    let mut quit = drain(&mut events);

    while !quit {
        let Some(event) = events.recv().await else {
            break;
        };

        match (event, active.take()) {
            (Event::Quit, cur) => {
                if let Some(rec) = cur {
                    rec.session.cancel();
                }
                muter.restore();
                quit = true;
            }
            (Event::ReloadConfig, cur) => {
                active = cur;
                cfg = config::load();
                if !cfg.cleanup_enabled { yap_core::cleanup::unload(); }
                toggle_mode.store(cfg.shortcut_mode.is_toggle(), Ordering::Relaxed);
                let sel = cfg.selected_mic_id.clone();
                let devs = tokio::task::spawn_blocking(audio::list_input_devices)
                    .await
                    .unwrap_or_default();
                ui.tray
                    .update(move |t| {
                        t.selected_mic_id = sel;
                        t.devices = devs;
                    })
                    .await;
            }
            (Event::RefreshDevices, cur) => {
                active = cur;
                let devs = tokio::task::spawn_blocking(audio::list_input_devices)
                    .await
                    .unwrap_or_default();
                ui.tray.update(move |t| t.devices = devs).await;
            }
            (Event::SetShortcutMode(mode), cur) => {
                active = cur;
                cfg.shortcut_mode = mode;
                toggle_mode.store(mode.is_toggle(), Ordering::Relaxed);
                if let Err(e) = config::save(&cfg) {
                    config::log_line(&format!("couldn't save shortcut mode: {e:#}"));
                }
                ui.tray.update(|_| {}).await;
            }
            (Event::SelectMic(mic_id), cur) => {
                active = cur;
                cfg.selected_mic_id = mic_id.clone();
                if let Err(e) = config::save(&cfg) {
                    config::log_line(&format!("couldn't save microphone: {e:#}"));
                }
                let sel = cfg.selected_mic_id.clone();
                ui.tray.update(move |t| t.selected_mic_id = sel).await;
                let label = match mic_id.as_deref() {
                    Some(id) => audio::active_mic_label(Some(id))
                        .unwrap_or_else(|| "Selected microphone".to_string()),
                    None => "System Default".to_string(),
                };
                ui.notice(format!("Using {label}"), NoticeIcon::Mic);
            }
            (Event::StartHold, None) => {
                failed = None;
                active = start_dictation(&mut ui, &mut muter, &cfg, false).await;
            }
            (Event::Toggle | Event::ToggleHandsFree, None) => {
                failed = None;
                active = start_dictation(&mut ui, &mut muter, &cfg, true).await;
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
                failed = finish_dictation(&mut ui, &mut muter, &mut paster, &mut last, &cfg, rec, &mut events, &mut quit).await;
            }
            (Event::Toggle | Event::ToggleHandsFree | Event::StopHold | Event::StopHud, Some(rec)) => {
                failed = finish_dictation(&mut ui, &mut muter, &mut paster, &mut last, &cfg, rec, &mut events, &mut quit).await;
            }
            (Event::StartHold | Event::Retry | Event::PasteLast, Some(rec)) => {
                active = Some(rec);
            }
            (Event::StopHold | Event::StopHud, None) => {}
            (Event::Dismiss, None) => {
                failed = None;
                ui.set(State::Idle).await;
            }
            (Event::Dismiss, Some(rec)) => {
                rec.session.cancel();
                muter.restore();
                match rec.recording.stop().await {
                    Ok(samples) => failed = cancel(&mut ui, samples).await,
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
                deliver(&mut ui, &mut paster, &text).await;
                quit |= drain(&mut events);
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
                let Some(samples) = failed.take() else {
                    continue;
                };
                ui.set(State::Transcribing).await;
                let session = GoogleSpeechSession::replay(&samples);
                let work = transcribe(session, &samples, false, cfg.cleanup_enabled);
                failed = match unless_dismissed(work, &mut events, &mut quit).await {
                    Some(result) => settle(&mut ui, &mut paster, &mut last, result, samples).await,
                    None => cancel(&mut ui, samples).await,
                };
                quit |= drain(&mut events);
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

async fn start_dictation(
    ui: &mut Ui,
    muter: &mut MediaMuter,
    cfg: &LinuxConfig,
    hands_free: bool,
) -> Option<ActiveRecording> {
    if cfg.sound_effects_enabled {
        audio::play_chime(true);
    }
    muter.mute_if_enabled(cfg.mute_media_while_dictating);

    let session = GoogleSpeechSession::new();
    let audio_tx = session.audio_sender();
    let hud = ui.hud.clone();
    match Recording::start(cfg.selected_mic_id.as_deref(), audio_tx, move |level| {
        hud.set_level(level)
    }) {
        Ok(recording) => {
            ui.set(State::Recording { hands_free }).await;
            Some(ActiveRecording {
                recording,
                session,
                hands_free,
            })
        }
        Err(e) => {
            session.cancel();
            muter.restore();
            config::log_line(&format!("couldn't start recording: {e:#}"));
            desktop::notify("Couldn't start recording", &format!("{e:#}"));
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn finish_dictation(
    ui: &mut Ui,
    muter: &mut MediaMuter,
    paster: &mut Paster,
    last: &mut Option<String>,
    cfg: &LinuxConfig,
    rec: ActiveRecording,
    events: &mut mpsc::UnboundedReceiver<Event>,
    quit: &mut bool,
) -> Option<Vec<i16>> {
    muter.restore();
    if cfg.sound_effects_enabled {
        audio::play_chime(false);
    }
    ui.set(State::Transcribing).await;
    let failed = match rec.recording.stop().await {
        Ok(samples) => {
            let work = transcribe(rec.session, &samples, true, cfg.cleanup_enabled);
            match unless_dismissed(work, events, quit).await {
                Some(result) => settle(ui, paster, last, result, samples).await,
                None => cancel(ui, samples).await,
            }
        }
        Err(e) => {
            rec.session.cancel();
            config::log_line(&format!("recording failed: {e:#}"));
            desktop::notify("Recording failed", &format!("{e:#}"));
            ui.set(State::Idle).await;
            None
        }
    };
    *quit |= drain(events);
    failed
}
