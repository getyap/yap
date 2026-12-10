//! Global dictation shortcuts for Linux (KDE Plasma `KGlobalAccel` backend).
//!
//! Registers defaults under System Settings → Shortcuts → Yap so users can freely rebind:
//! - `push-to-talk`: `Ctrl+Space` (holds to talk, or toggles when Shortcut Mode = Toggle)
//! - `hands-free`: `Ctrl+Shift+Space` (press once to start hands-free dictation, press again to stop)
//! - `paste-last`: `Ctrl+Alt+V` (re-paste the last transcription)
//! - `dismiss`: `Esc` (dynamically grabbed ONLY while the HUD is on screen)
//!
//! All component signals are consumed from a single D-Bus stream so quick press/release pairs
//! never reorder. Non-KDE desktops return a clean error so Yap runs with `yap --toggle` fallback.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use anyhow::{Context, Result, bail};
use futures_util::StreamExt;
use tokio::sync::{mpsc::UnboundedSender, watch};
use zbus::zvariant::OwnedObjectPath;

use crate::Event;

const COMPONENT: &str = "yap";
const COMPONENT_DISPLAY: &str = "Yap";
const PUSH_TO_TALK: &str = "push-to-talk";
const HANDS_FREE: &str = "hands-free";
const PASTE_LAST: &str = "paste-last";
const DISMISS: &str = "dismiss";

// Qt key codes:
// Qt::ControlModifier = 0x0400_0000
// Qt::ShiftModifier   = 0x0200_0000
// Qt::AltModifier     = 0x0800_0000
// Qt::Key_Space       = 0x20
// Qt::Key_V           = 0x56
// Qt::Key_Escape      = 0x0100_0000
const CTRL_SPACE: i32 = 0x0400_0000 | 0x20;
const CTRL_SHIFT_SPACE: i32 = 0x0400_0000 | 0x0200_0000 | 0x20;
const CTRL_ALT_V: i32 = 0x0400_0000 | 0x0800_0000 | 0x56;
const ESC: i32 = 0x0100_0000;

const DISMISS_ID: [&str; 4] = [
    COMPONENT,
    DISMISS,
    COMPONENT_DISPLAY,
    "Cancel or dismiss (while showing)",
];

const ACTIONS: [([&str; 4], i32); 3] = [
    (
        [COMPONENT, PUSH_TO_TALK, COMPONENT_DISPLAY, "Push to talk"],
        CTRL_SPACE,
    ),
    (
        [COMPONENT, HANDS_FREE, COMPONENT_DISPLAY, "Hands-free dictation"],
        CTRL_SHIFT_SPACE,
    ),
    (
        [COMPONENT, PASTE_LAST, COMPONENT_DISPLAY, "Paste last transcription"],
        CTRL_ALT_V,
    ),
];

const SET_PRESENT: u32 = 2;
const IS_DEFAULT: u32 = 8;

#[zbus::proxy(
    interface = "org.kde.KGlobalAccel",
    default_service = "org.kde.kglobalaccel",
    default_path = "/kglobalaccel"
)]
trait KGlobalAccel {
    #[zbus(name = "doRegister")]
    fn do_register(&self, action_id: &[&str]) -> zbus::Result<()>;

    #[zbus(name = "setShortcutKeys")]
    fn set_shortcut_keys(
        &self,
        action_id: &[&str],
        keys: &[(Vec<i32>,)],
        flags: u32,
    ) -> zbus::Result<Vec<(Vec<i32>,)>>;

    #[zbus(name = "setInactive")]
    fn set_inactive(&self, action_id: &[&str]) -> zbus::Result<()>;

    #[zbus(name = "getComponent")]
    fn get_component(&self, component_unique: &str) -> zbus::Result<OwnedObjectPath>;

    #[zbus(signal, name = "yourShortcutsChanged")]
    fn your_shortcuts_changed(
        &self,
        action_id: Vec<String>,
        new_keys: Vec<(Vec<i32>,)>,
    ) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.kde.kglobalaccel.Component",
    default_service = "org.kde.kglobalaccel"
)]
trait Component {
    #[zbus(signal, name = "globalShortcutPressed")]
    fn global_shortcut_pressed(
        &self,
        component_unique: String,
        shortcut_unique: String,
        timestamp: i64,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "globalShortcutReleased")]
    fn global_shortcut_released(
        &self,
        component_unique: String,
        shortcut_unique: String,
        timestamp: i64,
    ) -> zbus::Result<()>;
}

/// Active Qt key sequences bound in KGlobalAccel for tray and Settings display.
#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Bindings {
    pub push_to_talk: Vec<i32>,
    pub hands_free: Vec<i32>,
    pub paste_last: Vec<i32>,
}

impl Bindings {
    fn set(&mut self, action: &str, keys: &[(Vec<i32>,)]) {
        let first = keys
            .iter()
            .map(|(seq,)| seq.iter().copied().filter(|&k| k != 0).collect::<Vec<_>>())
            .find(|seq| !seq.is_empty());
        match action {
            PUSH_TO_TALK => self.push_to_talk = first.unwrap_or_default(),
            HANDS_FREE => self.hands_free = first.unwrap_or_default(),
            PASTE_LAST => self.paste_last = first.unwrap_or_default(),
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShortcutSignal {
    Pressed,
    Released,
}

#[derive(Default)]
struct ShortcutState {
    esc_down: bool,
    hands_free_down: bool,
    paste_last_down: bool,
    push_to_talk_down: Option<bool>,
}

/// Active shortcut registration handle. Call `unregister()` on exit.
pub struct Shortcut {
    accel: KGlobalAccelProxy<'static>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Shortcut {
    pub async fn register(
        events: UnboundedSender<Event>,
        mut hud_visible: watch::Receiver<bool>,
        bindings: watch::Sender<Bindings>,
        toggle_mode: Arc<AtomicBool>,
    ) -> Result<Self> {
        let conn = zbus::Connection::session().await?;
        if !is_kde(&conn).await {
            bail!("KGlobalAccel is only available on KDE Plasma");
        }
        let accel = KGlobalAccelProxy::new(&conn)
            .await
            .context("connecting to KGlobalAccel")?;

        let mut bound = Bindings::default();
        for (id, key) in ACTIONS {
            accel.do_register(&id).await?;
            accel
                .set_shortcut_keys(&id, &[(vec![key],)], IS_DEFAULT)
                .await?;
            let effective = accel
                .set_shortcut_keys(&id, &[(vec![key],)], SET_PRESENT)
                .await?;
            bound.set(id[1], &effective);
        }
        bindings.send_replace(bound);

        let mut rebound = accel.receive_your_shortcuts_changed().await?;
        let rebind_task = tokio::spawn(async move {
            while let Some(signal) = rebound.next().await {
                if let Ok(args) = signal.args() {
                    if args.action_id.first().is_some_and(|c| c == COMPONENT) {
                        if let Some(action) = args.action_id.get(1) {
                            bindings.send_modify(|b| b.set(action, &args.new_keys));
                        }
                    }
                }
            }
        });

        accel.do_register(&DISMISS_ID).await?;
        accel
            .set_shortcut_keys(&DISMISS_ID, &[(vec![ESC],)], IS_DEFAULT)
            .await?;
        let initial_shown = *hud_visible.borrow_and_update();
        if initial_shown {
            accel
                .set_shortcut_keys(&DISMISS_ID, &[(vec![ESC],)], SET_PRESENT)
                .await?;
        } else {
            accel.set_inactive(&DISMISS_ID).await?;
        }

        let esc_task = tokio::spawn({
            let accel = accel.clone();
            async move {
                while hud_visible.changed().await.is_ok() {
                    let shown = *hud_visible.borrow_and_update();
                    let res = if shown {
                        accel
                            .set_shortcut_keys(&DISMISS_ID, &[(vec![ESC],)], SET_PRESENT)
                            .await
                            .map(drop)
                    } else {
                        accel.set_inactive(&DISMISS_ID).await
                    };
                    if let Err(e) = res {
                        crate::config::log_line(&format!(
                            "couldn't {} Esc shortcut: {e}",
                            if shown { "grab" } else { "release" }
                        ));
                    }
                }
                let _ = accel.set_inactive(&DISMISS_ID).await;
            }
        });

        let path = accel.get_component(COMPONENT).await?;
        let component = ComponentProxy::builder(&conn).path(path)?.build().await?;
        let mut signals = component.inner().receive_all_signals().await?;

        let signal_task = tokio::spawn(async move {
            let mut state = ShortcutState::default();
            while let Some(message) = signals.next().await {
                let signal = match message.header().member().map(|m| m.as_str()) {
                    Some("globalShortcutPressed") => ShortcutSignal::Pressed,
                    Some("globalShortcutReleased") => ShortcutSignal::Released,
                    _ => continue,
                };
                let body = message.body();
                let Ok((_, shortcut, _)) = body.deserialize::<(String, String, i64)>() else {
                    continue;
                };
                if let Some(event) = handle_signal(
                    signal,
                    &shortcut,
                    toggle_mode.load(Ordering::Relaxed),
                    &mut state,
                ) {
                    if events.send(event).is_err() {
                        break;
                    }
                }
            }
        });

        Ok(Self {
            accel,
            tasks: vec![rebind_task, esc_task, signal_task],
        })
    }

    pub async fn unregister(&self) {
        for task in &self.tasks {
            task.abort();
        }
        for id in ACTIONS.map(|(id, _)| id).into_iter().chain([DISMISS_ID]) {
            let _ = self.accel.set_inactive(&id).await;
        }
    }
}

fn push_to_talk_pressed(toggle: bool, down: &mut Option<bool>) -> Option<Event> {
    if down.is_some() {
        return None;
    }
    *down = Some(toggle);
    Some(if toggle {
        Event::ToggleHandsFree
    } else {
        Event::StartHold
    })
}

fn push_to_talk_released(down: &mut Option<bool>) -> Option<Event> {
    match down.take() {
        Some(false) => Some(Event::StopHold),
        _ => None,
    }
}

fn handle_signal(
    signal: ShortcutSignal,
    shortcut: &str,
    toggle: bool,
    state: &mut ShortcutState,
) -> Option<Event> {
    match (signal, shortcut) {
        (ShortcutSignal::Pressed, PUSH_TO_TALK) => {
            push_to_talk_pressed(toggle, &mut state.push_to_talk_down)
        }
        (ShortcutSignal::Released, PUSH_TO_TALK) => {
            push_to_talk_released(&mut state.push_to_talk_down)
        }
        (ShortcutSignal::Pressed, HANDS_FREE) if !state.hands_free_down => {
            state.hands_free_down = true;
            Some(Event::ToggleHandsFree)
        }
        (ShortcutSignal::Released, HANDS_FREE) => {
            state.hands_free_down = false;
            None
        }
        (ShortcutSignal::Pressed, DISMISS) if !state.esc_down => {
            state.esc_down = true;
            Some(Event::Dismiss)
        }
        (ShortcutSignal::Released, DISMISS) => {
            state.esc_down = false;
            None
        }
        (ShortcutSignal::Pressed, PASTE_LAST) => {
            state.paste_last_down = true;
            None
        }
        (ShortcutSignal::Released, PASTE_LAST) if state.paste_last_down => {
            state.paste_last_down = false;
            Some(Event::PasteLast)
        }
        _ => None,
    }
}

async fn is_kde(conn: &zbus::Connection) -> bool {
    match std::env::var("XDG_CURRENT_DESKTOP") {
        Ok(desktops) => desktops.split(':').any(|d| d.eq_ignore_ascii_case("KDE")),
        Err(_) => match zbus::fdo::DBusProxy::new(conn).await {
            Ok(dbus) => dbus
                .name_has_owner("org.kde.kglobalaccel".try_into().unwrap())
                .await
                .unwrap_or(false),
            Err(_) => false,
        },
    }
}

/// Converts Qt key codes into D-Bus menu shortcut format, e.g. `[["Control", "space"]]`
/// or `[["Control", "Alt"]]` for modifier-only chords.
pub fn menu_shortcut(keys: &[i32]) -> Vec<Vec<String>> {
    let named: Option<Vec<Vec<String>>> = keys
        .iter()
        .map(|&key| {
            let base = key & 0x01ff_ffff;
            let mut mods = key & !0x01ff_ffff;
            let base_mod_bit = match base {
                0x0100_0020 => Some(0x0200_0000), // Qt::Key_Shift
                0x0100_0021 => Some(0x0400_0000), // Qt::Key_Control
                0x0100_0022 | 0x0100_0053 | 0x0100_0054 => Some(0x1000_0000), // Qt::Key_Meta / Super_L / Super_R
                0x0100_0023 | 0x0100_1103 => Some(0x0800_0000), // Qt::Key_Alt / AltGr
                _ => None,
            };
            if let Some(bit) = base_mod_bit {
                mods |= bit;
            }
            let mut tokens: Vec<String> = [
                (0x0400_0000, "Control"),
                (0x0800_0000, "Alt"),
                (0x0200_0000, "Shift"),
                (0x1000_0000, "Super"),
            ]
            .into_iter()
            .filter(|(bit, _)| mods & bit != 0)
            .map(|(_, name)| name.to_owned())
            .collect();
            if base == 0 || base_mod_bit.is_some() {
                if tokens.is_empty() {
                    return None;
                }
            } else {
                tokens.push(key_name(base)?);
            }
            Some(tokens)
        })
        .collect();
    named.unwrap_or_default()
}

/// Human-readable shortcut label, e.g. `"Ctrl+Space"`.
pub fn label(keys: &[i32]) -> Option<String> {
    let shortcut = menu_shortcut(keys);
    let presses: Vec<String> = shortcut
        .iter()
        .map(|press| {
            press
                .iter()
                .map(|t| match t.as_str() {
                    "Control" => "Ctrl".to_owned(),
                    "Super" => "Meta".to_owned(),
                    "space" => "Space".to_owned(),
                    other => other.to_owned(),
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect();
    (!presses.is_empty()).then(|| presses.join(", "))
}

fn key_name(key: i32) -> Option<String> {
    let name = match key {
        0x20 => "space".to_owned(),
        0x2b => "plus".to_owned(),
        0x2d => "minus".to_owned(),
        0x21..=0x7e => char::from(key as u8).to_ascii_uppercase().to_string(),
        0x0100_0030..=0x0100_0052 => format!("F{}", key - 0x0100_0030 + 1),
        _ => [
            (0x0100_0000, "Esc"),
            (0x0100_0001, "Tab"),
            (0x0100_0003, "Backspace"),
            (0x0100_0004, "Return"),
            (0x0100_0005, "Enter"),
            (0x0100_0006, "Ins"),
            (0x0100_0007, "Del"),
            (0x0100_0008, "Pause"),
            (0x0100_0009, "Print"),
            (0x0100_0010, "Home"),
            (0x0100_0011, "End"),
            (0x0100_0012, "Left"),
            (0x0100_0013, "Up"),
            (0x0100_0014, "Right"),
            (0x0100_0015, "Down"),
            (0x0100_0016, "PgUp"),
            (0x0100_0017, "PgDown"),
        ]
        .into_iter()
        .find(|&(code, _)| code == key)?
        .1
        .to_owned(),
    };
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_default_shortcuts() {
        assert_eq!(label(&[CTRL_SPACE]).as_deref(), Some("Ctrl+Space"));
        assert_eq!(
            label(&[CTRL_SHIFT_SPACE]).as_deref(),
            Some("Ctrl+Shift+Space")
        );
        assert_eq!(label(&[CTRL_ALT_V]).as_deref(), Some("Ctrl+Alt+V"));
    }

    #[test]
    fn hold_and_hands_free_state_transitions() {
        let mut state = ShortcutState::default();
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PUSH_TO_TALK, false, &mut state),
            Some(Event::StartHold)
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PUSH_TO_TALK, false, &mut state),
            None
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PUSH_TO_TALK, false, &mut state),
            Some(Event::StopHold)
        );

        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, HANDS_FREE, false, &mut state),
            Some(Event::ToggleHandsFree)
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, HANDS_FREE, false, &mut state),
            None
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, HANDS_FREE, false, &mut state),
            None
        );
    }

    #[test]
    fn toggle_mode_suppresses_repeat_and_release() {
        let mut state = ShortcutState::default();
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PUSH_TO_TALK, true, &mut state),
            Some(Event::ToggleHandsFree)
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PUSH_TO_TALK, true, &mut state),
            None
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PUSH_TO_TALK, true, &mut state),
            None
        );
        // Switching from toggle -> hold mid-press still honors the mode at press time.
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PUSH_TO_TALK, true, &mut state),
            Some(Event::ToggleHandsFree)
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PUSH_TO_TALK, false, &mut state),
            None
        );
    }

    #[test]
    fn modifier_chords_display_labels_and_paste_last_requires_press_release() {
        assert_eq!(
            label(&[0x0400_0000 | 0x0100_0023]).as_deref(),
            Some("Ctrl+Alt")
        );
        assert_eq!(
            label(&[0x0400_0000 | 0x0800_0000]).as_deref(),
            Some("Ctrl+Alt")
        );
        assert_eq!(
            label(&[0x0400_0000 | 0x0100_0020]).as_deref(),
            Some("Ctrl+Shift")
        );
        assert_eq!(label(&[0x0100_0022]).as_deref(), Some("Meta"));

        let mut state = ShortcutState::default();
        // Stray release without press does not paste.
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PASTE_LAST, false, &mut state),
            None
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Pressed, PASTE_LAST, false, &mut state),
            None
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PASTE_LAST, false, &mut state),
            Some(Event::PasteLast)
        );
        assert_eq!(
            handle_signal(ShortcutSignal::Released, PASTE_LAST, false, &mut state),
            None
        );
    }
}
