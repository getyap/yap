//! `Onboarding` QObject behind the first-run setup page: checks the microphone, how Yap pastes, and
//! how dictation starts.

use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;

use crate::backend::{DesktopEnv, audio, desktop, paste};
use crate::config::{self, ShortcutMode};
use crate::control;
use crate::updater::has_command;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        // JSON list of checks, empty until the first ones finish.
        #[qproperty(QString, checks)]
        #[qproperty(bool, ready)]
        // How to start a dictation, such as "Hold" and "Ctrl+Space".
        #[qproperty(QString, verb)]
        #[qproperty(QString, keys)]
        type Onboarding = super::OnboardingRust;

        #[qinvokable]
        fn refresh(self: Pin<&mut Onboarding>);

        // Never shows setup by itself again. `announce` tells how to dictate in the HUD.
        #[qinvokable]
        fn finish(self: &Onboarding, announce: bool);

        #[qinvokable]
        #[cxx_name = "copyText"]
        fn copy_text(self: &Onboarding, text: &QString) -> bool;
    }

    impl cxx_qt::Threading for Onboarding {}
}

const TOGGLE_COMMAND: &str = "yap --toggle";

pub struct OnboardingRust {
    checks: QString,
    ready: bool,
    verb: QString,
    keys: QString,
    checking: bool,
}

impl Default for OnboardingRust {
    fn default() -> Self {
        Self {
            checks: QString::from("[]"),
            ready: false,
            verb: QString::default(),
            keys: QString::default(),
            checking: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq, serde::Serialize)]
struct Check {
    icon: &'static str,
    title: &'static str,
    detail: String,
    ok: bool,
    /// A command the user has to bind to a key.
    command: &'static str,
}

fn microphone_check(has_pipewire_tools: bool, microphone: Option<String>) -> Check {
    let ok = has_pipewire_tools && microphone.is_some();
    Check {
        icon: "audio-input-microphone-symbolic",
        title: "Microphone",
        detail: match microphone {
            _ if !has_pipewire_tools => {
                "Install PipeWire's tools: pw-record, pw-play and pactl".into()
            }
            Some(name) => name,
            None => "Connect a microphone".into(),
        },
        ok,
        command: "",
    }
}

fn paste_check(has_uinput: bool, has_portal: bool) -> Check {
    Check {
        icon: "edit-paste-symbolic",
        title: "Pasting",
        detail: if has_uinput {
            "Directly, through /dev/uinput"
        } else if has_portal {
            "Through the desktop portal, which asks for permission the first time"
        } else {
            "Yap can't press keys here, so it offers text to copy instead"
        }
        .into(),
        ok: has_uinput || has_portal,
        command: "",
    }
}

/// `keys` is empty outside KDE Plasma, or if the user removed the shortcuts.
fn shortcut_check(env: DesktopEnv, is_running: bool, keys: &str) -> Check {
    let (detail, ok, command) = match keys {
        _ if !is_running => ("Yap isn't running. Start it to dictate".into(), false, ""),
        keys if !keys.is_empty() => (keys.to_owned(), true, ""),
        // Works, but only the user knows whether the command is bound.
        _ if env != DesktopEnv::KdePlasma => (
            format!("Bind this command to a key in {} settings", env.display_name()),
            true,
            TOGGLE_COMMAND,
        ),
        _ => ("Set one in Settings".into(), false, ""),
    };
    Check {
        icon: "input-keyboard-symbolic",
        title: "Shortcut",
        detail,
        ok,
        command,
    }
}

struct Report {
    checks: Vec<Check>,
    verb: &'static str,
    keys: String,
}

async fn check() -> Report {
    let cfg = config::load();
    let system = tokio::task::spawn_blocking(move || {
        let has_tools = ["pw-record", "pw-play", "pactl"].into_iter().all(has_command);
        let devices = audio::list_input_devices();
        let microphone = audio::active_device(&devices, cfg.selected_mic_id.as_deref());
        (
            microphone_check(has_tools, microphone.map(|m| m.name.clone())),
            paste::can_use_uinput(),
        )
    });
    let (system, has_portal, bindings) = tokio::join!(
        system,
        paste::has_portal(),
        control::get_shortcut_bindings()
    );
    let (microphone, has_uinput) =
        system.unwrap_or_else(|_| (microphone_check(false, None), false));

    let is_running = bindings.is_some();
    let bindings: serde_json::Value = bindings
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    let label = |action: &str| bindings[action].as_str().unwrap_or_default().to_owned();
    let (hold, press) = (label("push_to_talk"), label("hands_free"));
    let (verb, keys) = match cfg.shortcut_mode {
        ShortcutMode::Hold if !hold.is_empty() => ("Hold", hold),
        ShortcutMode::Toggle if !hold.is_empty() => ("Press", hold),
        _ => ("Press", press),
    };
    Report {
        checks: vec![
            microphone,
            paste_check(has_uinput, has_portal),
            shortcut_check(DesktopEnv::detect(), is_running, &keys),
        ],
        verb,
        keys,
    }
}

impl qobject::Onboarding {
    fn refresh(mut self: Pin<&mut Self>) {
        if self.checking {
            return;
        }
        self.as_mut().rust_mut().checking = true;
        let thread = self.qt_thread();
        super::runtime().spawn(async move {
            let report = check().await;
            let _ = thread.queue(move |mut page| {
                page.as_mut().rust_mut().checking = false;
                page.as_mut().set_verb(QString::from(report.verb));
                page.as_mut().set_keys(QString::from(&report.keys));
                page.as_mut().set_ready(report.checks.iter().all(|check| check.ok));
                let checks = serde_json::to_string(&report.checks).expect("plain strings");
                page.as_mut().set_checks(QString::from(&checks));
            });
        });
    }

    fn finish(&self, announce: bool) {
        if let Err(e) = config::update(|cfg| cfg.has_completed_onboarding = true) {
            config::log_line(&format!("couldn't save settings: {e:#}"));
        }
        // Blocks for a moment, because the window may close right after.
        super::runtime().block_on(control::finish_onboarding(announce));
    }

    fn copy_text(&self, text: &QString) -> bool {
        desktop::copy_to_clipboard_sync(&text.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_explain_what_is_missing() {
        assert!(microphone_check(true, Some("Shure MV7".into())).ok);
        assert!(!microphone_check(true, None).ok);
        let no_tools = microphone_check(false, Some("Shure MV7".into()));
        assert!(!no_tools.ok && no_tools.detail.contains("pw-record"));

        assert!(paste_check(true, false).ok);
        assert!(paste_check(false, true).ok);
        assert!(!paste_check(false, false).ok);
    }

    #[test]
    fn shortcut_check_offers_the_command_only_without_kde() {
        let kde = shortcut_check(DesktopEnv::KdePlasma, true, "Ctrl+Space");
        assert!(kde.ok && kde.command.is_empty() && kde.detail == "Ctrl+Space");
        assert!(!shortcut_check(DesktopEnv::KdePlasma, true, "").ok);

        let gnome = shortcut_check(DesktopEnv::Gnome, true, "");
        assert!(gnome.ok && gnome.command == TOGGLE_COMMAND);
        assert!(!shortcut_check(DesktopEnv::Gnome, false, "").ok);
    }
}
