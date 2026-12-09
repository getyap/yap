//! Single-instance daemon D-Bus service and remote control.
//!
//! The running Yap daemon owns `io.github.mohiwalla.yap` at `/io/github/mohiwalla/yap`:
//! - `yap --toggle` calls `Toggle()` (universal fallback for non-KDE compositors/WMs)
//! - The Kirigami window calls `ReloadConfig()` whenever settings change
//! - `GetShortcutBindings()` returns live KGlobalAccel binding labels as JSON for Settings

use anyhow::{Result, bail};
use tokio::sync::{mpsc::UnboundedSender, watch};
use zbus::fdo::{RequestNameFlags, RequestNameReply};

use crate::Event;
use crate::backend::shortcut::{self, Bindings};
use crate::config::APP_ID;

const PATH: &str = "/io/github/mohiwalla/yap";

struct Service {
    events: UnboundedSender<Event>,
    bindings: watch::Receiver<Bindings>,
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
}

/// Claims `io.github.mohiwalla.yap`. Fails if another Yap daemon already holds it.
pub async fn serve(
    events: UnboundedSender<Event>,
    bindings: watch::Receiver<Bindings>,
) -> Result<zbus::Connection> {
    let conn = zbus::connection::Builder::session()?
        .serve_at(PATH, Service { events, bindings })?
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

/// Toggles recording in the running Yap daemon.
pub async fn toggle() -> Result<()> {
    let conn = zbus::Connection::session().await?;
    let proxy = ControlProxy::new(&conn).await?;
    proxy.toggle().await.map_err(|e| match e {
        zbus::Error::MethodError(name, ..)
            if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" =>
        {
            anyhow::anyhow!("Yap isn't running")
        }
        e => anyhow::Error::from(e).context("asking Yap to toggle recording"),
    })
}

/// Asks the running Yap daemon (if any) to reload `~/.config/yap/config.json`.
pub async fn reload_config() {
    let Ok(conn) = zbus::Connection::session().await else {
        return;
    };
    let Ok(proxy) = ControlProxy::new(&conn).await else {
        return;
    };
    let _ = proxy.reload_config().await;
}

/// Reads the daemon's currently active KGlobalAccel binding labels as JSON, or returns None.
pub async fn get_shortcut_bindings() -> Option<String> {
    let conn = zbus::Connection::session().await.ok()?;
    let proxy = ControlProxy::new(&conn).await.ok()?;
    proxy.get_shortcut_bindings().await.ok()
}
