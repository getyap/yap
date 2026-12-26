//! Pastes dictated text into the focused window by synthesizing `Ctrl+V`.
//!
//! Preferred path: silent virtual keyboard on `/dev/uinput` (instant, zero popups when the
//! user has uinput access via udev rule). Fallback: XDG `RemoteDesktop` portal (works across
//! compositors with a one-time permission grant).
//!
//! On KDE Plasma Wayland, waits via KWin's `org_kde_kwin_keystate` protocol for any held
//! shortcut modifiers to be released before emitting `Ctrl+V`. On non-KDE compositors where
//! `org_kde_kwin_keystate` isn't present, proceeds directly.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ashpd::desktop::{
    PersistMode,
    remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
};
use evdev::{AttributeSet, EventType, InputEvent, KeyCode, uinput::VirtualDevice};
use smithay_client_toolkit::reexports::client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols_plasma::keystate::client::org_kde_kwin_keystate::{
    self, OrgKdeKwinKeystate,
};

use crate::backend::atspi::FocusWatcher;
use crate::backend::{clipboard, desktop};
use crate::config;
use crate::telemetry::{self, Fault};
use yap_core::text_context;

const XK_CONTROL_L: i32 = 0xffe3;
const XK_V: i32 = 0x0076;
const MODIFIERS_WAIT: Duration = Duration::from_secs(10);
// The copy-and-paste fallback cannot observe when the target has fetched its selection.
const FALLBACK_KEY_INTERVAL: Duration = Duration::from_millis(10);
/// Long enough for any responsive app, and too short to notice.
const CONTEXT_WAIT: Duration = Duration::from_millis(80);

/// Set once the compositor turns out not to offer keystate v5, so later pastes skip asking.
static NO_KEYSTATE: AtomicBool = AtomicBool::new(false);

pub struct Paster {
    keyboard: Option<VirtualDevice>,
}

impl Paster {
    /// Creates the virtual keyboard at startup so the compositor has time to register it.
    pub fn new() -> Self {
        let keyboard = virtual_keyboard()
            .inspect_err(|e| {
                config::log_line(&format!(
                    "no /dev/uinput access ({e}), falling back to XDG RemoteDesktop portal"
                ));
            })
            .ok();
        Self { keyboard }
    }

    pub fn has_uinput(&self) -> bool {
        self.keyboard.is_some()
    }

    /// Pastes `text` into the focused window, preserving the user's clipboard. With `context`, fits
    /// its spacing and capitalization to the text already there.
    /// Returns `true` if an app accepted the pasted text, `false` if nothing took it.
    pub async fn paste(&mut self, text: &str, context: Option<&FocusWatcher>) -> Result<bool> {
        let clipboard = tokio::task::spawn_blocking(clipboard::Clipboard::connect);
        if !NO_KEYSTATE.load(Ordering::Relaxed) {
            match tokio::task::spawn_blocking(|| modifiers_released(MODIFIERS_WAIT)).await? {
                Ok(true) => {}
                Ok(false) => {
                    config::log_line("modifier keys still held, skipping paste");
                    return Ok(false);
                }
                Err(_) => {
                    // Non-KDE compositor or older KWin without keystate v5 — paste anyway.
                }
            }
        }

        let around = match context {
            Some(focus) => focus.read_surrounding_text(CONTEXT_WAIT).await,
            None => None,
        };
        let text = &match &around {
            Some((before, after)) => {
                text_context::format(text, before.as_deref(), after.as_deref())
            }
            None => text.to_owned(),
        };
        telemetry::note_paste(|| telemetry::Paste {
            text: text.clone(),
            had_context: around.is_some(),
            landed: None,
        });

        let lease = match clipboard.await? {
            Ok(clipboard) => {
                let text = text.clone();
                tokio::task::spawn_blocking(move || clipboard.lend(&text)).await?
            }
            Err(error) => Err(error),
        };

        let lease = match lease {
            Ok(lease) => lease,
            Err(e) => {
                config::log_line(&format!(
                    "ext-data-control unavailable ({e:#}); copying to clipboard and pasting"
                ));
                desktop::copy_to_clipboard(text).await?;
                tokio::time::sleep(Duration::from_millis(100)).await;
                self.press(FALLBACK_KEY_INTERVAL).await?;
                telemetry::note_landed(Instant::now());
                return Ok(true);
            }
        };

        let (keys_sent, pressed) = tokio::sync::oneshot::channel();
        let clipboard = tokio::task::spawn_blocking(move || lease.give_back(pressed));
        let pressed = self.press(Duration::ZERO).await;
        let _ = keys_sent.send(pressed.is_ok());
        let landed = clipboard.await?;
        pressed.map(|()| landed)
    }

    async fn press(&mut self, key_interval: Duration) -> Result<()> {
        telemetry::check(Fault::PasteUnavailable)?;
        match &mut self.keyboard {
            Some(keyboard) => uinput_paste(keyboard, key_interval).await,
            None => portal_paste(key_interval).await,
        }
    }
}

fn modifiers_released(timeout: Duration) -> Result<bool> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Modifiers>(&conn)?;
    let keystate: OrgKdeKwinKeystate = globals
        .bind(&queue.handle(), 5..=5, ())
        // Only a missing global is remembered. A failed connection may work next time.
        .inspect_err(|_| NO_KEYSTATE.store(true, Ordering::Relaxed))
        .context("KWin keystate v5 not available")?;
    let mut held = Modifiers::default();
    keystate.fetchStates();
    queue.roundtrip(&mut held)?;
    let deadline = Instant::now() + timeout;
    while held.any() && Instant::now() < deadline {
        clipboard::dispatch_for(&mut queue, &mut held, Duration::from_millis(20))?;
    }
    keystate.destroy();
    Ok(!held.any())
}

#[derive(Default)]
struct Modifiers([bool; 8]);

impl Modifiers {
    fn any(&self) -> bool {
        // Indices 0..3 are Caps/Num/Scroll Lock; 3..8 are Ctrl/Alt/Shift/AltGr/Meta.
        self.0[3..].iter().any(|&down| down)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Modifiers {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinKeystate, ()> for Modifiers {
    fn event(
        held: &mut Self,
        _: &OrgKdeKwinKeystate,
        event: org_kde_kwin_keystate::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let org_kde_kwin_keystate::Event::StateChanged { key, state } = event {
            if let Some(down) = held.0.get_mut(key as usize) {
                *down = state != 0;
            }
        }
    }
}

fn virtual_keyboard() -> std::io::Result<VirtualDevice> {
    let keys = AttributeSet::from_iter([KeyCode::KEY_LEFTCTRL, KeyCode::KEY_V]);
    VirtualDevice::builder()?
        .name("yap virtual keyboard")
        .with_keys(&keys)?
        .build()
}

/// Whether this user may create virtual keyboards. Doesn't create one.
pub fn can_use_uinput() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/uinput")
        .is_ok()
}

/// Whether the desktop lets apps ask for permission to press keys.
pub async fn has_portal() -> bool {
    let connecting = async {
        let portal = RemoteDesktop::new().await?;
        portal.available_device_types().await
    };
    tokio::time::timeout(Duration::from_secs(2), connecting)
        .await
        .is_ok_and(|types| types.is_ok_and(|types| types.contains(DeviceType::Keyboard)))
}

async fn uinput_paste(keyboard: &mut VirtualDevice, key_interval: Duration) -> Result<()> {
    let events = [
        (KeyCode::KEY_LEFTCTRL, 1),
        (KeyCode::KEY_V, 1),
        (KeyCode::KEY_V, 0),
        (KeyCode::KEY_LEFTCTRL, 0),
    ]
    .map(|(key, value)| InputEvent::new(EventType::KEY.0, key.0, value));
    if key_interval.is_zero() {
        return keyboard.emit(&events).context("sending key via uinput");
    }
    for event in events {
        keyboard.emit(&[event]).context("sending key via uinput")?;
        tokio::time::sleep(key_interval).await;
    }
    Ok(())
}

async fn portal_paste(key_interval: Duration) -> Result<()> {
    let token_path = config::data_dir()?.join("portal-token");
    let token = tokio::fs::read_to_string(&token_path).await.ok();

    let proxy = RemoteDesktop::new()
        .await
        .context("connecting to XDG RemoteDesktop portal")?;
    let session = proxy.create_session(Default::default()).await?;
    proxy
        .select_devices(
            &session,
            SelectDevicesOptions::default()
                .set_devices(ashpd::enumflags2::BitFlags::from(DeviceType::Keyboard))
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(token.as_deref()),
        )
        .await?
        .response()?;
    let started = proxy
        .start(&session, None, Default::default())
        .await?
        .response()
        .context("input control permission was not granted")?;
    if let Some(token) = started.restore_token() {
        if let Some(parent) = token_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(&token_path, token).await?;
    }

    let result = async {
        for (keysym, state) in [
            (XK_CONTROL_L, KeyState::Pressed),
            (XK_V, KeyState::Pressed),
            (XK_V, KeyState::Released),
            (XK_CONTROL_L, KeyState::Released),
        ] {
            proxy
                .notify_keyboard_keysym(&session, keysym, state, Default::default())
                .await?;
            if !key_interval.is_zero() {
                tokio::time::sleep(key_interval).await;
            }
        }
        anyhow::Ok(())
    }
    .await;
    let _ = session.close().await;
    result
}
