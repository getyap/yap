//! Single-instance daemon D-Bus service and remote control.
//!
//! The running Yap daemon owns `io.github.mohiwalla.yap` at `/io/github/mohiwalla/yap`:
//! - `yap --toggle` calls `Toggle()` (universal fallback for non-KDE compositors/WMs)
//! - The Kirigami window calls `ReloadConfig()` whenever settings change
//! - `GetShortcutBindings()` returns live KGlobalAccel binding labels as JSON for Settings
//! - `SetShortcutBinding()`, `ResetShortcutBinding()` and `PauseShortcuts()` let Settings change
//!   them on KDE Plasma
//! - `FinishOnboarding()` tells the daemon that first-run setup is done

use anyhow::{Result, bail};
use tokio::sync::{mpsc::UnboundedSender, watch};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

use crate::Event;
use crate::backend::shortcut::{self, Bindings, Rebinder, RebinderSlot};
use crate::config::APP_ID;

const PATH: &str = "/io/github/mohiwalla/yap";

struct Service {
    events: UnboundedSender<Event>,
    bindings: watch::Receiver<Bindings>,
    rebinder: RebinderSlot,
}

impl Service {
    fn rebinder(&self) -> zbus::fdo::Result<&Rebinder> {
        self.rebinder.get().ok_or_else(|| {
            zbus::fdo::Error::NotSupported("Yap can only change shortcuts on KDE Plasma".into())
        })
    }
}

fn failed(error: anyhow::Error) -> zbus::fdo::Error {
    zbus::fdo::Error::Failed(format!("{error:#}"))
}

#[zbus::interface(name = "io.github.mohiwalla.yap")]
impl Service {
    fn toggle(&self) {
        let _ = self.events.send(Event::Toggle);
    }

    fn reload_config(&self) {
        let _ = self.events.send(Event::ReloadConfig);
    }

    fn quit(&self) {
        let _ = self.events.send(Event::Quit);
    }

    fn get_shortcut_bindings(&self) -> String {
        let b = self.bindings.borrow().clone();
        serde_json::json!({
            "push_to_talk": shortcut::label(&b.push_to_talk).unwrap_or_default(),
            "hands_free": shortcut::label(&b.hands_free).unwrap_or_default(),
            "paste_last": shortcut::label(&b.paste_last).unwrap_or_default(),
        })
        .to_string()
    }

    /// Binds `action` ("push-to-talk", "hands-free" or "paste-last") to Qt key codes and returns
    /// the new label.
    async fn set_shortcut_binding(
        &self,
        action: &str,
        qt_key_seq: Vec<i32>,
    ) -> zbus::fdo::Result<String> {
        self.rebinder()?.set(action, &qt_key_seq).await.map_err(failed)
    }

    async fn reset_shortcut_binding(&self, action: &str) -> zbus::fdo::Result<String> {
        self.rebinder()?.reset(action).await.map_err(failed)
    }

    async fn pause_shortcuts(&self, paused: bool) -> zbus::fdo::Result<()> {
        self.rebinder()?.pause(paused).await.map_err(failed)
    }

    fn finish_onboarding(&self, announce: bool) {
        let _ = self.events.send(Event::FinishOnboarding { announce });
    }
}

#[zbus::proxy(
    interface = "io.github.mohiwalla.yap",
    default_service = "io.github.mohiwalla.yap",
    default_path = "/io/github/mohiwalla/yap"
)]
trait Control {
    fn toggle(&self) -> zbus::Result<()>;
    fn reload_config(&self) -> zbus::Result<()>;
    fn quit(&self) -> zbus::Result<()>;
    fn get_shortcut_bindings(&self) -> zbus::Result<String>;
    fn set_shortcut_binding(&self, action: &str, qt_key_seq: &[i32]) -> zbus::Result<String>;
    fn reset_shortcut_binding(&self, action: &str) -> zbus::Result<String>;
    fn pause_shortcuts(&self, paused: bool) -> zbus::Result<()>;
    fn finish_onboarding(&self, announce: bool) -> zbus::Result<()>;
}

/// Claims `io.github.mohiwalla.yap`. Fails if another Yap daemon already holds it.
pub async fn serve(
    events: UnboundedSender<Event>,
    bindings: watch::Receiver<Bindings>,
    rebinder: RebinderSlot,
) -> Result<zbus::Connection> {
    let service = Service {
        events,
        bindings,
        rebinder,
    };
    let conn = zbus::connection::Builder::session()?
        .serve_at(PATH, service)?
        .build()
        .await?;
    match conn
        .request_name_with_flags(APP_ID, RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(conn),
        Ok(_) | Err(zbus::Error::NameTaken) => bail!("Yap is already running"),
        Err(e) => Err(anyhow::Error::from(e).context("claiming Yap's D-Bus name")),
    }
}

async fn daemon() -> Result<ControlProxy<'static>> {
    let conn = zbus::Connection::session().await?;
    Ok(ControlProxy::new(&conn).await?)
}

/// Says in plain words why the daemon didn't do something.
fn explain(error: zbus::Error) -> anyhow::Error {
    match error {
        zbus::Error::MethodError(name, ..)
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" =>
        {
            anyhow::anyhow!("Yap isn't running")
        }
        zbus::Error::MethodError(_, Some(message), _) => anyhow::anyhow!(message),
        e => e.into(),
    }
}

/// Toggles recording in the running Yap daemon.
pub async fn toggle() -> Result<()> {
    daemon().await?.toggle().await.map_err(explain)
}

/// Asks the running Yap daemon (if any) to reload `~/.config/yap/config.json`.
pub async fn reload_config() {
    if let Ok(daemon) = daemon().await {
        let _ = daemon.reload_config().await;
    }
}

/// Reads the daemon's currently active KGlobalAccel binding labels as JSON, or returns None.
pub async fn get_shortcut_bindings() -> Option<String> {
    daemon().await.ok()?.get_shortcut_bindings().await.ok()
}

/// Binds `key`, or the default without one, and returns the new label.
pub async fn bind_shortcut(action: &str, key: Option<i32>) -> Result<String> {
    let daemon = daemon().await?;
    match key {
        Some(key) => daemon.set_shortcut_binding(action, &[key]).await,
        None => daemon.reset_shortcut_binding(action).await,
    }
    .map_err(explain)
}

pub async fn pause_shortcuts(paused: bool) -> Result<()> {
    daemon().await?.pause_shortcuts(paused).await.map_err(explain)
}

pub async fn finish_onboarding(announce: bool) {
    if let Ok(daemon) = daemon().await {
        let _ = daemon.finish_onboarding(announce).await;
    }
}

/// Process ID of the running daemon.
pub async fn daemon_pid() -> Option<u32> {
    let conn = zbus::Connection::session().await.ok()?;
    let dbus = zbus::fdo::DBusProxy::new(&conn).await.ok()?;
    let name = zbus::names::BusName::try_from(APP_ID).ok()?;
    dbus.get_connection_unix_process_id(name).await.ok()
}

pub async fn quit() {
    if let Ok(daemon) = daemon().await {
        let _ = daemon.quit().await;
    }
}
