#![cfg(windows)]

use std::ffi::OsStr;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

use serde::Deserialize;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const REPO: &str = "getyap/yap";

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub html_url: String,
    pub asset_url: Option<String>,
    pub asset_is_installer: bool,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate(String),
    Available(ReleaseInfo),
    Installing(String),
    Failed(String),
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

/// Client for update checks, kept so repeated checks reuse its TLS setup. The idle connection
/// closes after 30 s, so nothing stays open between checks.
fn api_client() -> reqwest::Result<reqwest::Client> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client.clone());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .user_agent(format!("yap/{CURRENT_VERSION}"))
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()?;
    Ok(CLIENT.get_or_init(|| client).clone())
}

/// `custom` points the tests at a local server.
fn release_api_url(custom: Option<String>) -> String {
    custom
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| format!("https://api.github.com/repos/{REPO}/releases/latest"))
}

pub async fn check_for_updates() -> UpdateState {
    let url = release_api_url(std::env::var("YAP_UPDATE_API_URL").ok());
    let client = match api_client() {
        Ok(c) => c,
        Err(e) => return UpdateState::Failed(format!("HTTP client error: {e}")),
    };

    let resp = match client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("Cache-Control", "no-cache")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return UpdateState::Failed(e.to_string()),
    };

    let status = resp.status();
    if status.as_u16() == 404 {
        return UpdateState::UpToDate(CURRENT_VERSION.to_string());
    }
    if !status.is_success() {
        return UpdateState::Failed(format!("GitHub API returned HTTP {}", status.as_u16()));
    }

    let body = match resp.text().await {
        Ok(t) => t,
        Err(e) => return UpdateState::Failed(format!("Failed to read response: {e}")),
    };

    let release: GhRelease = match serde_json::from_str(&body) {
        Ok(r) => r,
        Err(e) => return UpdateState::Failed(format!("Invalid release payload: {e}")),
    };

    let remote_ver = normalize_version(&release.tag_name);
    if !is_newer(&remote_ver, CURRENT_VERSION) {
        return UpdateState::UpToDate(CURRENT_VERSION.to_string());
    }

    let (asset_url, asset_is_installer) = select_windows_asset(&release.assets);
    if asset_url.is_none() {
        // Don't advertise a release on Windows until its Windows installer asset is published.
        return UpdateState::UpToDate(CURRENT_VERSION.to_string());
    }
    UpdateState::Available(ReleaseInfo {
        version: remote_ver,
        html_url: release.html_url,
        asset_url,
        asset_is_installer,
        notes: release.body.unwrap_or_default(),
    })
}

pub async fn download_and_install(release: &ReleaseInfo) -> Result<bool, String> {
    let Some(asset_url) = release.asset_url.as_deref() else {
        open_url(&release.html_url);
        return Ok(false);
    };

    let pid = std::process::id();
    let tmp_dir = std::env::temp_dir().join(format!("yap-update-{pid}"));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir)
        .map_err(|e| format!("Couldn't create update temp directory: {e}"))?;

    let filename = if release.asset_is_installer {
        "yap-setup.exe"
    } else {
        "yap-new.exe"
    };
    let download_path = tmp_dir.join(filename);

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .user_agent(format!("yap/{CURRENT_VERSION}"))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;

    let mut resp = client
        .get(asset_url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Download failed (HTTP {})", resp.status().as_u16()));
    }

    {
        let mut file = std::fs::File::create(&download_path)
            .map_err(|e| format!("Couldn't create update file: {e}"))?;
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("Download interrupted: {e}"))?
        {
            file.write_all(&chunk)
                .map_err(|e| format!("Couldn't write update file: {e}"))?;
        }
        file.flush()
            .map_err(|e| format!("Couldn't flush update file: {e}"))?;
    }

    if release.asset_is_installer {
        Command::new(&download_path)
            .args([
                "/SILENT",
                "/CLOSEAPPLICATIONS",
                "/RESTARTAPPLICATIONS",
            ])
            .spawn()
            .map_err(|e| format!("Couldn't launch installer: {e}"))?;
        Ok(true)
    } else {
        let current_exe = std::env::current_exe()
            .map_err(|e| format!("Couldn't resolve current executable path: {e}"))?;
        let script_path = std::env::temp_dir().join(format!("yap-apply-update-{pid}.cmd"));
        let script = build_portable_update_script(pid, &download_path, &current_exe, &tmp_dir);
        std::fs::write(&script_path, script)
            .map_err(|e| format!("Couldn't write update helper script: {e}"))?;

        Command::new("cmd.exe")
            .args(["/C", &script_path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .map_err(|e| format!("Couldn't spawn update helper: {e}"))?;

        Ok(true)
    }
}

fn build_portable_update_script(
    pid: u32,
    src_exe: &PathBuf,
    dst_exe: &PathBuf,
    tmp_dir: &PathBuf,
) -> String {
    let src = src_exe.display();
    let dst = dst_exe.display();
    let tmp = tmp_dir.display();
    format!(
        "@echo off\r\n\
         setlocal\r\n\
         set \"TRIES=0\"\r\n\
         :waitloop\r\n\
         tasklist /FI \"PID eq {pid}\" /NH 2>NUL | find /I \"{pid}\" >NUL\r\n\
         if not errorlevel 1 (\r\n\
           set /A TRIES+=1\r\n\
           if %TRIES% LSS 40 (\r\n\
             timeout /t 1 /nobreak >NUL\r\n\
             goto waitloop\r\n\
           )\r\n\
         )\r\n\
         move /Y \"{src}\" \"{dst}\" >NUL 2>&1\r\n\
         if errorlevel 1 (\r\n\
           copy /Y \"{src}\" \"{dst}\" >NUL 2>&1\r\n\
         )\r\n\
         start \"\" \"{dst}\"\r\n\
         rmdir /S /Q \"{tmp}\" >NUL 2>&1\r\n\
         del /F /Q \"%~f0\" >NUL 2>&1\r\n"
    )
}

pub fn open_url(url: &str) {
    let wide = to_wide_null(url);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn normalize_version(raw: &str) -> String {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
        .to_string()
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        normalize_version(s)
            .split('.')
            .filter_map(|part| {
                let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
                digits.parse::<u64>().ok()
            })
            .collect()
    };
    let r = parse(remote);
    let l = parse(local);
    let n = r.len().max(l.len());
    for i in 0..n {
        let rv = *r.get(i).unwrap_or(&0);
        let lv = *l.get(i).unwrap_or(&0);
        if rv != lv {
            return rv > lv;
        }
    }
    false
}

fn select_windows_asset(assets: &[GhAsset]) -> (Option<String>, bool) {
    // Prefer Inno Setup installer (`*-windows-x64-setup.exe`).
    if let Some(asset) = assets
        .iter()
        .find(|a| a.name.to_ascii_lowercase().ends_with("-windows-x64-setup.exe"))
    {
        return (Some(asset.browser_download_url.clone()), true);
    }

    // Fallback to portable single-binary exe (`yap-windows-x64.exe`).
    if let Some(asset) = assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower == "yap-windows-x64.exe"
            || (lower.ends_with("-windows-x64.exe") && !lower.ends_with("-setup.exe"))
    }) {
        return (Some(asset.browser_download_url.clone()), false);
    }

    (None, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_url_is_github_unless_overridden() {
        let github = "https://api.github.com/repos/getyap/yap/releases/latest";
        assert_eq!(release_api_url(None), github);
        assert_eq!(release_api_url(Some(" ".into())), github);
        assert_eq!(release_api_url(Some("http://127.0.0.1:1/r".into())), "http://127.0.0.1:1/r");
    }

    #[test]
    fn normalize_strips_v_prefix() {
        assert_eq!(normalize_version("v0.3.2"), "0.3.2");
        assert_eq!(normalize_version("V1.2.3"), "1.2.3");
        assert_eq!(normalize_version(" 0.4.0 "), "0.4.0");
    }

    #[test]
    fn semver_comparison_matches_swift() {
        assert!(is_newer("0.3.2", "0.3.1"));
        assert!(is_newer("v0.10.0", "0.3.9"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("0.3.1", "0.3.1"));
        assert!(!is_newer("0.3.0", "0.3.1"));
        assert!(!is_newer("0.3", "0.3.0"));
    }

    #[test]
    fn asset_selection_prefers_installer_over_portable() {
        let assets = vec![
            GhAsset {
                name: "yap-macos.zip".into(),
                browser_download_url: "https://example.com/mac.zip".into(),
            },
            GhAsset {
                name: "yap-windows-x64.exe".into(),
                browser_download_url: "https://example.com/portable.exe".into(),
            },
            GhAsset {
                name: "yap-v0.4.0-windows-x64-setup.exe".into(),
                browser_download_url: "https://example.com/setup.exe".into(),
            },
        ];
        assert_eq!(
            select_windows_asset(&assets),
            (Some("https://example.com/setup.exe".into()), true)
        );
    }

    #[test]
    fn asset_selection_falls_back_to_portable() {
        let assets = vec![
            GhAsset {
                name: "yap-macos.zip".into(),
                browser_download_url: "https://example.com/mac.zip".into(),
            },
            GhAsset {
                name: "yap-windows-x64.exe".into(),
                browser_download_url: "https://example.com/portable.exe".into(),
            },
        ];
        assert_eq!(
            select_windows_asset(&assets),
            (Some("https://example.com/portable.exe".into()), false)
        );
    }
}
