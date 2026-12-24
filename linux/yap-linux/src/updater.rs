//! Live GitHub Releases update checker and in-app updater for `getyap/yap` (Linux).
//!
//! Queries `https://api.github.com/repos/getyap/yap/releases/latest` with
//! `Cache-Control: no-cache` so `Check for Updates` / `Recheck` always hits GitHub live.
//! Only advertises an update when a Linux release asset (`.tar.gz`) is present on the release.
//!
//! How an update is installed depends on where Yap runs from, see `InstallMode`. A new binary is
//! first unpacked and run once. Only then does it replace the old one, in a single rename.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::{ffi::OsStrExt, ffi::OsStringExt, fs::PermissionsExt, process::CommandExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use anyhow::{Context, Result, bail, ensure};
use reqwest::header::{ACCEPT, CACHE_CONTROL, PRAGMA, USER_AGENT};
use serde::Deserialize;

use crate::config::{self, APP_ID, VERSION};
use crate::control;

pub const RELEASES_API_URL: &str = "https://api.github.com/repos/getyap/yap/releases/latest";
pub const RELEASES_PAGE_URL: &str = "https://github.com/getyap/yap/releases";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateCheckResult {
    UpToDate {
        current: String,
    },
    Available(Release),
}

/// A newer release with a Linux build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub download_url: String,
    pub release_url: String,
    /// SHA-256 of the download, in hex. GitHub has it for every recent release.
    pub sha256: Option<String>,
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
    digest: Option<String>,
}

/// Debug builds can check a test server instead.
fn api_url() -> String {
    std::env::var("YAP_RELEASES_API")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .unwrap_or_else(|| RELEASES_API_URL.to_string())
}

/// Checks GitHub Releases for a newer Linux build of Yap.
pub async fn check_for_updates() -> Result<UpdateCheckResult> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?;

    let resp = client
        .get(api_url())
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
        Some(asset) => Ok(UpdateCheckResult::Available(Release {
            version: latest,
            download_url: asset.browser_download_url.clone(),
            release_url,
            sha256: asset
                .digest
                .as_ref()
                .and_then(|digest| digest.strip_prefix("sha256:"))
                .map(str::to_owned),
        })),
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

/// Who may replace the running binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallMode {
    /// The user can, as in `~/.local/bin`. Holds the binary's folder.
    UserWritable(PathBuf),
    /// Only root can, as in `/usr/local/bin`, where `install.sh` puts it.
    SystemWritableViaElevation,
    /// It belongs to the distribution's package manager.
    PackageManaged,
}

impl InstallMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UserWritable(_) => "user",
            Self::SystemWritableViaElevation => "system",
            Self::PackageManaged => "package",
        }
    }
}

pub fn install_mode() -> InstallMode {
    match config::current_exe_clean() {
        Ok(exe) => classify(&exe, is_writable),
        Err(_) => InstallMode::PackageManaged,
    }
}

fn classify(exe: &Path, is_writable: impl Fn(&Path) -> bool) -> InstallMode {
    // Prefixes that package managers, Nix, Flatpak, Snap and AppImage own, even when root runs Yap.
    let managed = ["/usr", "/bin", "/sbin", "/nix", "/gnu", "/app", "/snap"];
    let is_managed = (managed.iter().any(|dir| exe.starts_with(dir))
        && !exe.starts_with("/usr/local"))
        || exe.as_os_str().as_bytes().starts_with(b"/tmp/.mount_");
    match exe.parent() {
        Some(dir) if !is_managed && is_writable(dir) => InstallMode::UserWritable(dir.to_owned()),
        Some(_) if !is_managed => InstallMode::SystemWritableViaElevation,
        _ => InstallMode::PackageManaged,
    }
}

fn is_writable(dir: &Path) -> bool {
    std::ffi::CString::new(dir.as_os_str().as_bytes())
        // SAFETY: `dir` is a valid C string for the duration of the call.
        .is_ok_and(|dir| unsafe { libc::access(dir.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

/// Whether `command` is installed.
pub fn has_command(command: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| {
            fs::metadata(dir.join(command))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

/// Whether Yap can install updates by itself, asking for a password if need be.
pub fn can_install(mode: &InstallMode) -> bool {
    match mode {
        InstallMode::UserWritable(_) => true,
        InstallMode::SystemWritableViaElevation => has_command("pkexec"),
        InstallMode::PackageManaged => false,
    }
}

/// Downloads `release` and replaces the running binary with it, reporting each step. The new
/// version only runs after `relaunch`.
pub async fn install(release: Release, on_status: impl Fn(String)) -> Result<()> {
    let mode = install_mode();
    ensure!(
        can_install(&mode),
        "Yap can't update itself here. Get the new version from the release page."
    );
    ensure!(
        cfg!(debug_assertions)
            || release
                .download_url
                .starts_with("https://github.com/getyap/yap/releases/download/"),
        "unexpected download address"
    );
    let exe = config::current_exe_clean()?;
    let temp = TempDir::new()?;
    let archive = temp.0.join("yap.tar.gz");
    download(&release, &archive, &on_status).await?;
    on_status(if matches!(mode, InstallMode::UserWritable(_)) {
        "Installing…".into()
    } else {
        "Waiting for your password…".into()
    });
    tokio::task::spawn_blocking(move || {
        if let Some(expected) = &release.sha256 {
            ensure!(
                sha256(&archive)?.eq_ignore_ascii_case(expected),
                "the download is damaged, please try again"
            );
        }
        let package = Package::unpack(&archive, &temp.0.join("unpacked"))?;
        package.check(&release.version)?;
        match mode {
            InstallMode::UserWritable(_) => package.install(&exe, &data_home()?),
            _ => package.install_as_root(&exe),
        }
    })
    .await?
}

async fn download(release: &Release, to: &Path, on_status: &impl Fn(String)) -> Result<()> {
    let version = &release.version;
    on_status(format!("Downloading v{version}…"));
    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(30))
        .build()?;
    let mut response = client
        .get(&release.download_url)
        .header(USER_AGENT, format!("yap-linux/{VERSION}"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .context("downloading the update")?;
    let total = response.content_length().filter(|&total| total > 0);
    let mut file = File::create(to)?;
    let (mut received, mut shown) = (0, 0);
    while let Some(chunk) = response.chunk().await.context("downloading the update")? {
        file.write_all(&chunk)?;
        received += chunk.len() as u64;
        if let Some(percent) = total.map(|total| received * 100 / total) {
            if percent > shown {
                shown = percent;
                on_status(format!("Downloading v{version}… {percent}%"));
            }
        }
    }
    Ok(())
}

/// A private folder that is deleted when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self> {
        let template = std::env::temp_dir().join("yap-update-XXXXXX");
        let template = std::ffi::CString::new(template.into_os_string().into_vec())?.into_raw();
        // SAFETY: `template` is a valid, writable C string, and is freed right after.
        let (created, path) = unsafe {
            let created = !libc::mkdtemp(template).is_null();
            (created, std::ffi::CString::from_raw(template))
        };
        ensure!(
            created,
            "creating a temporary folder: {}",
            std::io::Error::last_os_error()
        );
        Ok(Self(OsString::from_vec(path.into_bytes()).into()))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `$XDG_DATA_HOME`, where `install.sh --user` puts the launcher entry and icon.
fn data_home() -> Result<PathBuf> {
    let yap = config::data_dir()?;
    Ok(yap.parent().context("no data folder")?.to_owned())
}

fn desktop_file(data: &Path) -> PathBuf {
    data.join(format!("applications/{APP_ID}.desktop"))
}

fn icon_file(data: &Path) -> PathBuf {
    data.join(format!("icons/hicolor/512x512/apps/{APP_ID}.png"))
}

/// An unpacked release archive.
struct Package {
    binary: PathBuf,
    desktop: PathBuf,
    icon: PathBuf,
}

impl Package {
    fn unpack(archive: &Path, into: &Path) -> Result<Self> {
        fs::create_dir_all(into)?;
        run(Command::new("tar")
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(into)
            .arg("--no-same-owner"))
        .context("unpacking the update")?;
        // Releases keep everything in one folder, named after the version.
        let folders = fs::read_dir(into)?.flatten().map(|entry| entry.path());
        let folder = std::iter::once(into.to_owned())
            .chain(folders)
            // Not through a link, which could point anywhere.
            .find(|dir| {
                let is_real = |path: &Path| fs::symlink_metadata(path).ok();
                is_real(dir).is_some_and(|m| m.is_dir())
                    && is_real(&dir.join("yap")).is_some_and(|m| m.is_file())
            })
            .context("the update has no yap binary in it")?;
        Ok(Self {
            binary: folder.join("yap"),
            desktop: folder.join(format!("{APP_ID}.desktop")),
            icon: folder.join("icon.png"),
        })
    }

    /// Runs the new binary, which fails if this system lacks a library that it needs.
    fn check(&self, version: &str) -> Result<()> {
        let mode = fs::metadata(&self.binary)?.permissions().mode();
        ensure!(mode & 0o111 != 0, "the new version isn't executable");
        let output = run(Command::new(&self.binary).arg("--version"))
            .context("the new version doesn't run on this system")?;
        let printed = String::from_utf8_lossy(&output.stdout);
        ensure!(
            printed.trim() == format!("yap {version}"),
            "expected version {version} but got \"{}\"",
            printed.trim()
        );
        Ok(())
    }

    fn install(&self, exe: &Path, data: &Path) -> Result<()> {
        replace(&self.binary, exe, 0o755)?;
        // Leave these alone if the user removed them or never had them. Yap works without.
        let desktop = desktop_file(data);
        if desktop.exists() {
            if let Ok(entry) = fs::read_to_string(&self.desktop) {
                // Launchers may not have ~/.local/bin in their PATH.
                let entry = entry.replace("Exec=yap", &format!("Exec={}", exe.display()));
                fs::write(&desktop, entry)?;
            }
        }
        let icon = icon_file(data);
        if icon.exists() && self.icon.is_file() {
            replace(&self.icon, &icon, 0o644)?;
        }
        Ok(())
    }

    /// Has polkit ask for a password, then does the same as `install` for `/usr/local`.
    fn install_as_root(&self, exe: &Path) -> Result<()> {
        let output = Command::new("pkexec")
            .args(self.root_command(exe)?)
            .stdin(Stdio::null())
            .output()
            .context("starting pkexec")?;
        match output.status.code() {
            Some(0) => Ok(()),
            Some(126) => bail!("no permission to update {}", exe.display()),
            Some(127) => bail!("couldn't ask for your password"),
            _ => bail!("installing: {}", String::from_utf8_lossy(&output.stderr).trim()),
        }
    }

    /// The program and arguments that root runs.
    fn root_command(&self, exe: &Path) -> Result<Vec<OsString>> {
        // The hash is checked on root's copy, so nothing can swap the binary during the prompt.
        const SCRIPT: &str = r#"set -e
new="$2.yap-new"
trap 'rm -f "$new"' EXIT
install -m755 "$1" "$new"
echo "$3  $new" | sha256sum --check --status
mv -f "$new" "$2"
[ ! -f "$5" ] || [ ! -f "$4" ] || install -m644 "$4" "$5"
[ ! -f "$7" ] || [ ! -f "$6" ] || install -m644 "$6" "$7"
"#;
        let data = exe
            .parent()
            .and_then(Path::parent)
            .context("unexpected install folder")?
            .join("share");
        let script = ["/bin/sh", "-c", SCRIPT, "yap-update"].map(OsString::from);
        let args = [
            self.binary.clone().into_os_string(),
            exe.into(),
            sha256(&self.binary)?.into(),
            self.desktop.clone().into(),
            desktop_file(&data).into(),
            self.icon.clone().into(),
            icon_file(&data).into(),
        ];
        Ok(script.into_iter().chain(args).collect())
    }
}

/// Copies `from` next to `to`, then renames it over `to`. A running binary keeps its old file.
fn replace(from: &Path, to: &Path, mode: u32) -> Result<()> {
    let name = to.file_name().context("no file name")?.to_string_lossy();
    let new = to.with_file_name(format!(".{name}.yap-new"));
    let replaced = (|| {
        fs::copy(from, &new)?;
        fs::set_permissions(&new, fs::Permissions::from_mode(mode))?;
        File::open(&new)?.sync_all()?;
        fs::rename(&new, to)
    })();
    if replaced.is_err() {
        let _ = fs::remove_file(&new);
    }
    replaced.with_context(|| format!("replacing {}", to.display()))
}

fn sha256(path: &Path) -> Result<String> {
    let output = run(Command::new("sha256sum").arg("--").arg(path))?;
    let printed = String::from_utf8_lossy(&output.stdout);
    // A leading backslash marks an escaped file name.
    let hash = printed.trim_start_matches('\\').split_whitespace().next();
    Ok(hash.context("sha256sum printed nothing")?.to_owned())
}

fn run(command: &mut Command) -> Result<Output> {
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("starting {name}"))?;
    if !output.status.success() {
        let error = String::from_utf8_lossy(&output.stderr);
        bail!("{name} failed: {}", error.trim());
    }
    Ok(output)
}

/// Restarts the daemon, and opens this window again once it has closed. Close it afterwards.
pub async fn relaunch() -> Result<()> {
    let exe = config::current_exe_clean()?;
    let daemon = control::daemon_pid().await;
    start_after(daemon, "", &exe, &[])?;
    let window = std::process::id();
    start_after(Some(window), "-window", &exe, &["--window", "about"])?;
    control::quit().await;
    Ok(())
}

/// Starts `exe` once process `pid` has exited, detached from this process.
fn start_after(pid: Option<u32>, unit: &str, exe: &Path, args: &[&str]) -> Result<()> {
    // Gives up waiting after 15 seconds. Yap then finds the other instance and leaves it alone.
    const SCRIPT: &str = r#"i=0
while [ -n "$1" ] && kill -0 "$1" 2>/dev/null && [ $i -lt 150 ]; do sleep 0.1; i=$((i+1)); done
shift
exec "$@""#;
    let pid = pid.map(|pid| pid.to_string()).unwrap_or_default();
    let script = ["/bin/sh", "-c", SCRIPT, "yap-relaunch", &pid].map(OsStr::new);
    let command = script
        .into_iter()
        .chain([exe.as_os_str()])
        .chain(args.iter().map(OsStr::new));

    // A unit of its own, because systemd may stop everything in the daemon's unit along with it.
    let id = std::process::id();
    let mut systemd = Command::new("systemd-run");
    systemd
        .args(["--user", "--collect", "--quiet"])
        .arg(format!("--unit=app-{APP_ID}{unit}@{id}.service"));
    for (name, _) in std::env::vars_os() {
        let name = name.to_string_lossy();
        if ["XDG_", "WAYLAND_", "DISPLAY", "QT_", "KDE_", "DBUS_", "PATH", "LANG", "LC_"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            systemd.arg(format!("--setenv={name}"));
        }
    }
    if run(systemd.arg("--").args(command.clone())).is_ok() {
        return Ok(());
    }

    let mut words = command;
    let mut detached = Command::new(words.next().context("nothing to start")?);
    detached
        .args(words)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` may be called between fork and exec.
    unsafe {
        detached.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    detached.spawn().context("restarting Yap")?;
    Ok(())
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

    #[test]
    fn install_mode_depends_on_where_yap_runs() {
        let user = |dir: &Path| dir.starts_with("/home/me");
        let mode = |exe: &str| classify(Path::new(exe), user);
        assert_eq!(
            mode("/home/me/.local/bin/yap"),
            InstallMode::UserWritable("/home/me/.local/bin".into())
        );
        assert_eq!(mode("/usr/local/bin/yap"), InstallMode::SystemWritableViaElevation);
        assert_eq!(mode("/opt/yap/yap"), InstallMode::SystemWritableViaElevation);
        for packaged in ["/usr/bin/yap", "/bin/yap", "/nix/store/abc-yap/bin/yap", "/app/bin/yap"] {
            assert_eq!(mode(packaged), InstallMode::PackageManaged, "{packaged}");
            // Not even when root runs it.
            assert_eq!(classify(Path::new(packaged), |_| true), InstallMode::PackageManaged);
        }
        assert!(!can_install(&InstallMode::PackageManaged));
    }

    /// Packs a release like CI does, with a script in place of the binary.
    fn release(dir: &Path, script: &str) -> PathBuf {
        let folder = dir.join("yap-v9.9.9-linux-x86_64");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("yap"), script).unwrap();
        fs::set_permissions(folder.join("yap"), fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(
            folder.join(format!("{APP_ID}.desktop")),
            "Exec=yap\n[Desktop Action Settings]\nExec=yap --window settings\n",
        )
        .unwrap();
        fs::write(folder.join("icon.png"), "new icon").unwrap();
        let archive = dir.join("yap.tar.gz");
        run(Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(dir)
            .arg("yap-v9.9.9-linux-x86_64"))
        .unwrap();
        archive
    }

    #[test]
    fn installs_a_release_over_the_old_one() {
        let temp = TempDir::new().unwrap();
        let archive = release(&temp.0, "#!/bin/sh\necho yap 9.9.9\n");
        let package = Package::unpack(&archive, &temp.0.join("unpacked")).unwrap();
        package.check("9.9.9").unwrap();
        assert!(package.check("9.9.8").is_err());

        let exe = temp.0.join("bin/yap");
        let data = temp.0.join("share");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, "old").unwrap();

        // Without a launcher entry or icon, none are added.
        package.install(&exe, &data).unwrap();
        assert!(!data.exists());
        assert_eq!(fs::read(&exe).unwrap(), fs::read(&package.binary).unwrap());
        assert_eq!(fs::metadata(&exe).unwrap().permissions().mode() & 0o777, 0o755);

        for old in [desktop_file(&data), icon_file(&data)] {
            fs::create_dir_all(old.parent().unwrap()).unwrap();
            fs::write(old, "old").unwrap();
        }
        package.install(&exe, &data).unwrap();
        assert_eq!(
            fs::read_to_string(desktop_file(&data)).unwrap(),
            format!(
                "Exec={exe}\n[Desktop Action Settings]\nExec={exe} --window settings\n",
                exe = exe.display()
            )
        );
        assert_eq!(fs::read_to_string(icon_file(&data)).unwrap(), "new icon");
        // Nothing is left next to the binary.
        assert_eq!(fs::read_dir(exe.parent().unwrap()).unwrap().count(), 1);

        let path = temp.0.clone();
        drop(temp);
        assert!(!path.exists());
    }

    /// Runs what root would, minus the password prompt.
    #[test]
    fn the_root_script_installs_only_the_checked_binary() {
        let temp = TempDir::new().unwrap();
        let archive = release(&temp.0, "#!/bin/sh\necho yap 9.9.9\n");
        let package = Package::unpack(&archive, &temp.0.join("unpacked")).unwrap();
        let exe = temp.0.join("local/bin/yap");
        let icon = icon_file(&temp.0.join("local/share"));
        for old in [&exe, &icon] {
            fs::create_dir_all(old.parent().unwrap()).unwrap();
            fs::write(old, "old").unwrap();
        }
        let install = |command: &[OsString]| run(Command::new(&command[0]).args(&command[1..]));

        // Someone swaps the binary while the password prompt is up.
        let command = package.root_command(&exe).unwrap();
        let genuine = fs::read(&package.binary).unwrap();
        fs::write(&package.binary, "malware").unwrap();
        assert!(install(&command).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        assert_eq!(fs::read_dir(exe.parent().unwrap()).unwrap().count(), 1);

        fs::write(&package.binary, &genuine).unwrap();
        install(&command).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), genuine);
        assert_eq!(fs::read_to_string(&icon).unwrap(), "new icon");
        assert!(!desktop_file(&temp.0.join("local/share")).exists());
    }

    #[test]
    fn rejects_releases_that_do_not_run() {
        let temp = TempDir::new().unwrap();
        let archive = release(&temp.0, "#!/bin/sh\nexit 1\n");
        let package = Package::unpack(&archive, &temp.0.join("a")).unwrap();
        assert!(package.check("9.9.9").is_err());

        fs::write(&archive, "not an archive").unwrap();
        assert!(Package::unpack(&archive, &temp.0.join("b")).is_err());

        // A link in place of the binary could point at any file.
        let folder = temp.0.join("yap-v9.9.9-linux-x86_64");
        fs::remove_file(folder.join("yap")).unwrap();
        std::os::unix::fs::symlink("/bin/true", folder.join("yap")).unwrap();
        run(Command::new("tar").arg("-czf").arg(&archive).arg("-C").arg(&folder).arg("."))
            .unwrap();
        assert!(Package::unpack(&archive, &temp.0.join("c")).is_err());
    }
}
