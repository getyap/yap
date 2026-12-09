//! Live GitHub Releases update checker for `mohiwalla/yap` (Linux).
//!
//! Queries `https://api.github.com/repos/mohiwalla/yap/releases/latest` with
//! `Cache-Control: no-cache` so `Check for Updates` / `Recheck` always hits GitHub live.
//! Only advertises an update when a Linux release asset (`.tar.gz`) is present on the release.

use anyhow::{Context, Result, bail};
use reqwest::header::{ACCEPT, CACHE_CONTROL, PRAGMA, USER_AGENT};
use serde::Deserialize;

use crate::config::VERSION;

pub const RELEASES_API_URL: &str = "https://api.github.com/repos/mohiwalla/yap/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/mohiwalla/yap/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate {
        current: String,
    },
    Available {
        version: String,
        download_url: String,
        release_url: String,
    },
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

/// Checks GitHub Releases for a newer Linux build of Yap.
pub async fn check_for_updates() -> Result<UpdateCheckResult> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let resp = client
        .get(RELEASES_API_URL)
        .header(USER_AGENT, format!("yap-linux/{VERSION}"))
        .header(ACCEPT, "application/vnd.github+json")
        .header(CACHE_CONTROL, "no-cache")
        .header(PRAGMA, "no-cache")
        .send()
        .await
        .context("contacting GitHub Releases")?;

    if !resp.status().is_success() {
        bail!("GitHub returned HTTP {}", resp.status().as_u16());
    }

    let bytes = resp.bytes().await.context("reading release response")?;
    let release: GitHubRelease =
        serde_json::from_slice(&bytes).context("parsing GitHub release JSON")?;

    let latest = release.tag_name.trim_start_matches('v').to_string();
    let release_url = release
        .html_url
        .unwrap_or_else(|| RELEASES_PAGE_URL.to_string());

    if !is_newer(&latest, VERSION) {
        return Ok(UpdateCheckResult::UpToDate {
            current: VERSION.to_string(),
        });
    }

    let arch = std::env::consts::ARCH;
    let linux_asset = release.assets.iter().find(|a| {
        let lower = a.name.to_ascii_lowercase();
        lower.contains("linux")
            && (lower.ends_with(".tar.gz") || lower.ends_with(".tgz"))
            && (lower.contains(arch) || !lower.contains("aarch64") && !lower.contains("arm64"))
    });

    match linux_asset {
        Some(asset) => Ok(UpdateCheckResult::Available {
            version: latest,
            download_url: asset.browser_download_url.clone(),
            release_url,
        }),
        // Do not advertise an update until the Linux build artifact is attached.
        None => Ok(UpdateCheckResult::UpToDate {
            current: VERSION.to_string(),
        }),
    }
}

/// Compares two dotted numeric semver strings (`0.5.1` > `0.5.0`).
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse::<u64>().unwrap_or(0))
            .collect()
    };
    let a = parse(candidate);
    let b = parse(current);
    let len = a.len().max(b.len());
    for i in 0..len {
        let av = *a.get(i).unwrap_or(&0);
        let bv = *b.get(i).unwrap_or(&0);
        if av != bv {
            return av > bv;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison() {
        assert!(is_newer("0.5.1", "0.5.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(!is_newer("0.5.0", "0.5.0"));
        assert!(!is_newer("0.4.9", "0.5.0"));
        assert!(is_newer("0.5.0.1", "0.5.0"));
    }
}
