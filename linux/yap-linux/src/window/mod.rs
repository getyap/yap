//! Native KDE Plasma 6 Kirigami window (`yap --window [history|models|settings|about|onboarding]`).
//!
//! Runs in its own process so the background dictation daemon stays tiny (~5 MB RSS)
//! and never loads Qt unless the user opens the window. A second invocation activates
//! the running window over D-Bus and switches to the requested page.

mod app;
mod model;
mod models;
mod onboarding;

use std::sync::OnceLock;

use anyhow::Result;
use zbus::fdo::{RequestNameFlags, RequestNameReply};

use crate::backend::desktop;
use crate::{config, telemetry};

const BUS_NAME: &str = "io.github.mohiwalla.yap.Window";
const PATH: &str = "/io/github/mohiwalla/yap/Window";

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

pub(crate) fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("tokio runtime for Yap window")
    })
}

/// Launches the window process from the daemon without blocking.
pub fn open(tab: &str) {
    let tab = normalize_tab(tab).to_string();
    match config::current_exe_clean().and_then(|exe| {
        std::process::Command::new(exe)
            .args(["--window", &tab])
            .spawn()
            .map_err(Into::into)
    }) {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => desktop::notify("Couldn't open Yap", &format!("{e:#}")),
    }
}

fn normalize_tab(tab: &str) -> &'static str {
    match tab.to_ascii_lowercase().as_str() {
        "models" => "models",
        "settings" => "settings",
        "about" => "about",
        "onboarding" => "onboarding",
        _ => "history",
    }
}

/// Whether a Yap window is open.
pub async fn is_open() -> bool {
    async {
        let conn = zbus::Connection::session().await?;
        let dbus = zbus::fdo::DBusProxy::new(&conn).await?;
        anyhow::Ok(dbus.name_has_owner(BUS_NAME.try_into()?).await?)
    }
    .await
    .unwrap_or(false)
}

struct Service;

#[zbus::interface(name = "io.github.mohiwalla.yap.Window")]
impl Service {
    fn activate(&self, tab: &str) {
        app::ffi::activate_window(normalize_tab(tab));
    }

    fn close(&self) {
        app::ffi::close_window();
    }
}

#[zbus::proxy(
    interface = "io.github.mohiwalla.yap.Window",
    default_service = "io.github.mohiwalla.yap.Window",
    default_path = "/io/github/mohiwalla/yap/Window"
)]
trait Window {
    fn activate(&self, tab: &str) -> zbus::Result<()>;
    fn close(&self) -> zbus::Result<()>;
}

/// Closes the window as its close button does. Does nothing without one.
pub async fn close() -> Result<()> {
    if is_open().await {
        let conn = zbus::Connection::session().await?;
        WindowProxy::new(&conn).await?.close().await?;
    }
    Ok(())
}

/// Called from C++ once the window shows its first page.
fn log_opened(tab: &str) {
    telemetry::event("window_opened", || {
        serde_json::json!({
            "tab": tab,
            "open_ms": telemetry::since_process_start().map(telemetry::millis),
            "rss_kb": telemetry::usage().rss_kb,
        })
    });
}

/// Runs the Qt/Kirigami window, or raises & switches tabs in the existing window.
pub fn run(initial_tab: &str) -> Result<()> {
    let tab = normalize_tab(initial_tab);
    let _bus = match runtime().block_on(claim()) {
        Ok(Some(conn)) => conn,
        Ok(None) => {
            return runtime().block_on(async {
                let conn = zbus::Connection::session().await?;
                WindowProxy::new(&conn).await?.activate(tab).await?;
                Ok(())
            });
        }
        Err(e) => return Err(e),
    };

    cxx_qt::init_crate!(cxx_qt_lib);
    cxx_qt::init_qml_module!("io.github.mohiwalla.yap");
    let code = app::ffi::run_window(tab);
    telemetry::event("window_closed", || serde_json::json!({ "code": code }));
    match code {
        0 => Ok(()),
        code => anyhow::bail!("Yap window exited with code {code}"),
    }
}

async fn claim() -> Result<Option<zbus::Connection>> {
    let conn = zbus::connection::Builder::session()?
        .serve_at(PATH, Service)?
        .build()
        .await?;
    match conn
        .request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into())
        .await
    {
        Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => Ok(Some(conn)),
        Ok(_) | Err(zbus::Error::NameTaken) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
