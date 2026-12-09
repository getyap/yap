//! Desktop utilities: clipboard fallback, desktop notifications, URLs, and System Settings launch.

use std::process::Stdio;

use anyhow::{Context, Result, bail};
use tokio::{io::AsyncWriteExt, process::Command};

use crate::config::APP_ID;

/// Copies `text` to the system clipboard using `wl-copy` on Wayland or `xclip`/`xsel` on X11.
pub async fn copy_to_clipboard(text: &str) -> Result<()> {
    let mut cmd = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        Command::new("wl-copy")
    } else {
        let mut c = Command::new("xclip");
        c.args(["-selection", "clipboard"]);
        c
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("starting clipboard tool (wl-copy / xclip)")?;
    let mut stdin = child.stdin.take().expect("stdin is piped");
    stdin.write_all(text.as_bytes()).await?;
    drop(stdin);
    let status = child.wait().await?;
    if !status.success() {
        bail!("clipboard tool exited with {status}");
    }
    Ok(())
}

/// Synchronous clipboard copy for Qt/QML slots.
pub fn copy_to_clipboard_sync(text: &str) -> bool {
    let mut cmd = if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        std::process::Command::new("wl-copy")
    } else {
        let mut c = std::process::Command::new("xclip");
        c.args(["-selection", "clipboard"]);
        c
    };
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            child.wait()
        })
        .is_ok_and(|s| s.success())
}

/// Sends a desktop notification via `notify-send`.
pub fn notify(summary: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args([
            "--app-name",
            "Yap",
            "--icon",
            APP_ID,
            "--expire-time",
            "3500",
        ])
        .arg(summary)
        .arg(body)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

/// Opens an external URL in the user's default browser.
pub fn open_url(url: &str) {
    let _ = std::process::Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut c| std::thread::spawn(move || c.wait()));
}

/// Opens KDE Plasma's Shortcuts KCM (`kcmshell6 kcm_keys`) so users can customize Yap's global shortcuts.
pub fn open_kde_shortcuts() -> bool {
    for (bin, args) in [
        ("kcmshell6", &["kcm_keys"][..]),
        ("systemsettings", &["kcm_keys"][..]),
        ("kcmshell5", &["kcm_keys"][..]),
    ] {
        if let Ok(mut child) = std::process::Command::new(bin)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return true;
        }
    }
    false
}
