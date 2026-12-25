//! On-demand loader and verified downloader for Microsoft's ONNX Runtime DLLs on Windows.
//!
//! Keeping `onnxruntime.dll` out of the Windows installer cuts ~14 MB unpacked from the default
//! install while keeping Yap Cloud and the entire UI working offline out of the box. The first
//! time a user explicitly downloads an on-device model or transcript cleanup, Yap downloads the
//! pinned Microsoft release archive, verifies its SHA-256 digest, and extracts the DLLs into
//! `<data_dir>/runtime/`. On macOS and Linux, `ort` keeps its existing linked runtime unchanged.

use anyhow::Result;
#[cfg(target_os = "windows")]
use anyhow::bail;
#[cfg(any(target_os = "windows", test))]
use anyhow::{ensure, Context};
#[cfg(any(target_os = "windows", test))]
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "windows", test))]
use std::fs::{self, File};
#[cfg(any(target_os = "windows", test))]
use std::io::{self, Read, Write};
use std::path::Path;
#[cfg(any(target_os = "windows", test))]
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
#[cfg(target_os = "windows")]
use std::time::{Duration, Instant};

#[cfg(target_os = "windows")]
pub const ORT_VERSION: &str = "1.24.2";
#[cfg(any(target_os = "windows", test))]
const ORT_ZIP_URL: &str = "https://github.com/microsoft/onnxruntime/releases/download/v1.24.2/onnxruntime-win-x64-1.24.2.zip";
#[cfg(target_os = "windows")]
const ORT_ZIP_SHA256: &str = "8e3e9c826375352e29cb2614fe44f3d7a4b0ff7b8028ad7a456af9d949a7e8b0";
#[cfg(target_os = "windows")]
const ORT_ZIP_BYTES: u64 = 74_075_355;

#[cfg(any(target_os = "windows", test))]
const ORT_DLL_NAME: &str = "onnxruntime.dll";
#[cfg(target_os = "windows")]
const ORT_DLL_BYTES: u64 = 14_148_680;
#[cfg(target_os = "windows")]
const ORT_DLL_SHA256: &str = "114947d633e6844ce3c4b51ef6678f776628571d08a5763859c61642c8dcca9c";
#[cfg(target_os = "windows")]
const ORT_DLL_ZIP_ENTRY: &str = "onnxruntime-win-x64-1.24.2/lib/onnxruntime.dll";

#[cfg(target_os = "windows")]
const PROVIDERS_DLL_NAME: &str = "onnxruntime_providers_shared.dll";
#[cfg(target_os = "windows")]
const PROVIDERS_DLL_BYTES: u64 = 22_048;
#[cfg(target_os = "windows")]
const PROVIDERS_DLL_SHA256: &str =
    "c10763a3764f5c292072533560c341565be64f38fd2807ed5035cd177d3bbb26";
#[cfg(target_os = "windows")]
const PROVIDERS_DLL_ZIP_ENTRY: &str =
    "onnxruntime-win-x64-1.24.2/lib/onnxruntime_providers_shared.dll";

#[cfg(any(target_os = "windows", test))]
const PART_PREFIX: &str = "onnxruntime.";
#[cfg(any(target_os = "windows", test))]
const PART_SUFFIX: &str = ".part";

#[cfg(any(target_os = "windows", test))]
pub fn runtime_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("runtime")
}

#[cfg(any(target_os = "windows", test))]
fn runtime_url(configured: Option<String>) -> String {
    configured
        .filter(|url| !url.is_empty())
        .unwrap_or_else(|| ORT_ZIP_URL.to_string())
}

#[cfg(any(target_os = "windows", test))]
fn candidate_dll_paths(
    ort_dylib_env: Option<&Path>,
    exe_dir: Option<&Path>,
    data_dir: &Path,
) -> Vec<PathBuf> {
    let mut paths = Vec::with_capacity(4);
    if let Some(env_path) = ort_dylib_env.filter(|p| !p.as_os_str().is_empty()) {
        paths.push(env_path.to_path_buf());
    }
    if let Some(exe_dir) = exe_dir {
        paths.push(exe_dir.join(ORT_DLL_NAME));
        paths.push(exe_dir.join("runtime").join(ORT_DLL_NAME));
    }
    paths.push(runtime_dir(data_dir).join(ORT_DLL_NAME));
    paths
}

#[cfg(target_os = "windows")]
fn find_existing_dll(data_dir: &Path) -> Option<PathBuf> {
    let env_path = std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from);
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(Path::parent);
    candidate_dll_paths(env_path.as_deref(), exe_dir, data_dir)
        .into_iter()
        .find(|p| p.is_file())
}

#[cfg(target_os = "windows")]
fn is_runtime_dir_complete(dir: &Path) -> bool {
    let ok_size = |name: &str, expected: u64| {
        fs::metadata(dir.join(name)).is_ok_and(|m| m.is_file() && m.len() == expected)
    };
    ok_size(ORT_DLL_NAME, ORT_DLL_BYTES) && ok_size(PROVIDERS_DLL_NAME, PROVIDERS_DLL_BYTES)
}

/// Returns whether an ONNX Runtime library is already present locally (no download needed).
pub fn is_available(data_dir: &Path) -> bool {
    #[cfg(target_os = "windows")]
    {
        if find_existing_dll(data_dir).is_some() {
            let env_path = std::env::var_os("ORT_DYLIB_PATH").map(PathBuf::from);
            if env_path.as_deref().is_some_and(Path::is_file) {
                return true;
            }
            if let Some(exe_dir) = std::env::current_exe()
                .ok()
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_owned)
            {
                if exe_dir.join(ORT_DLL_NAME).is_file()
                    || exe_dir.join("runtime").join(ORT_DLL_NAME).is_file()
                {
                    return true;
                }
            }
            return is_runtime_dir_complete(&runtime_dir(data_dir));
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = data_dir;
        true
    }
}

/// Ensures `ort` has loaded `onnxruntime.dll` on Windows before any session is created.
/// No-op on macOS and Linux.
pub fn ensure_initialized(data_dir: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        use std::sync::OnceLock;
        static INITIALIZED: OnceLock<PathBuf> = OnceLock::new();
        if INITIALIZED.get().is_some() {
            return Ok(());
        }
        let path = find_existing_dll(data_dir).with_context(|| {
            "ONNX Runtime is not installed yet. Download an on-device model or cleanup model first."
        })?;
        let builder = ort::init_from(&path)
            .with_context(|| format!("loading ONNX Runtime from {}", path.display()))?;
        let _ = builder.commit();
        let _ = INITIALIZED.set(path);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = data_dir;
        Ok(())
    }
}

/// Ensures ONNX Runtime DLLs are available locally on Windows, downloading and verifying the
/// official Microsoft release archive into `<data_dir>/runtime/` if absent.
/// No-op on macOS and Linux.
pub fn ensure_downloaded_with_progress(
    data_dir: &Path,
    cancel: &AtomicBool,
    on_progress: impl Fn(f32) + Send + Sync,
) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        if is_available(data_dir) {
            on_progress(1.0);
            return Ok(());
        }
        let dir = runtime_dir(data_dir);
        let url = runtime_url(std::env::var("YAP_ORT_RUNTIME_URL").ok());
        crate::download::run_blocking(download_and_extract(
            dir,
            url,
            ORT_ZIP_BYTES,
            ORT_ZIP_SHA256,
            cancel,
            &on_progress,
        ))?
        .context("ONNX Runtime download failed")?;
        on_progress(1.0);
        Ok(())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (data_dir, cancel);
        on_progress(1.0);
        Ok(())
    }
}

#[cfg(target_os = "windows")]
async fn download_and_extract(
    dir: PathBuf,
    url: String,
    max_bytes: u64,
    expected_zip_sha256: &str,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(f32) + Send + Sync),
) -> Result<()> {
    let fetched = crate::download::unless_cancelled(
        cancel,
        fetch_zip_to_temp(&dir, &url, max_bytes, expected_zip_sha256, cancel, on_progress),
    )
    .await;
    let Some(zip_path) = fetched.transpose()? else {
        bail!("ONNX Runtime download cancelled");
    };
    let extract_dir = dir.clone();
    tokio::task::spawn_blocking(move || extract_verified_dlls(zip_path.path(), &extract_dir))
        .await??;
    Ok(())
}

#[cfg(target_os = "windows")]
async fn fetch_zip_to_temp(
    dir: &Path,
    url: &str,
    max_bytes: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(f32) + Send + Sync),
) -> Result<tempfile::NamedTempFile> {
    use std::sync::atomic::Ordering;

    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(PART_PREFIX)
        .suffix(PART_SUFFIX)
        .tempfile_in(dir)?;
    let mut response = crate::download::client()?
        .get(url)
        .send()
        .await?
        .error_for_status()?;
    let expected_total = response.content_length().unwrap_or(max_bytes).max(1);
    let mut hasher = Sha256::new();
    let mut received: u64 = 0;
    let mut last_tick = Instant::now() - Duration::from_secs(1);
    let mut last_progress = -1.0f32;
    while let Some(chunk) = response.chunk().await? {
        ensure!(!cancel.load(Ordering::Relaxed), "ONNX Runtime download cancelled");
        received += chunk.len() as u64;
        ensure!(received <= max_bytes, "oversized ONNX Runtime archive");
        hasher.update(&chunk);
        tmp.write_all(&chunk)?;
        let progress = (received as f32 / expected_total as f32).min(1.0);
        if received == expected_total
            || (progress - last_progress >= 0.01 && last_tick.elapsed() >= Duration::from_millis(100))
        {
            last_progress = progress;
            last_tick = Instant::now();
            on_progress(progress * 0.92);
        }
    }
    tmp.flush()?;
    let digest = format!("{:x}", hasher.finalize());
    ensure!(
        digest == expected_sha256,
        "ONNX Runtime archive checksum mismatch"
    );
    Ok(tmp)
}

#[cfg(target_os = "windows")]
fn extract_verified_dlls(zip_path: &Path, dest_dir: &Path) -> Result<()> {
    fs::create_dir_all(dest_dir)?;
    let file = File::open(zip_path)?;
    let mut archive = zip::ZipArchive::new(file)?;
    extract_entry(
        &mut archive,
        ORT_DLL_ZIP_ENTRY,
        dest_dir,
        ORT_DLL_NAME,
        ORT_DLL_BYTES,
        ORT_DLL_SHA256,
    )?;
    extract_entry(
        &mut archive,
        PROVIDERS_DLL_ZIP_ENTRY,
        dest_dir,
        PROVIDERS_DLL_NAME,
        PROVIDERS_DLL_BYTES,
        PROVIDERS_DLL_SHA256,
    )?;
    Ok(())
}

#[cfg(any(target_os = "windows", test))]
fn extract_entry(
    archive: &mut zip::ZipArchive<File>,
    entry_name: &str,
    dest_dir: &Path,
    out_name: &str,
    expected_bytes: u64,
    expected_sha256: &str,
) -> Result<()> {
    let mut entry = archive
        .by_name(entry_name)
        .with_context(|| format!("missing {entry_name} in ONNX Runtime archive"))?;
    let mut tmp = tempfile::Builder::new()
        .prefix(PART_PREFIX)
        .suffix(PART_SUFFIX)
        .tempfile_in(dest_dir)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut written: u64 = 0;
    loop {
        let n = entry.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= expected_bytes, "oversized {out_name} entry");
        hasher.update(&buf[..n]);
        tmp.write_all(&buf[..n])?;
    }
    ensure!(
        written == expected_bytes,
        "unexpected {out_name} size: {written} != {expected_bytes}"
    );
    let digest = format!("{:x}", hasher.finalize());
    ensure!(digest == expected_sha256, "{out_name} checksum mismatch");
    tmp.as_file().sync_all()?;
    tmp.persist(dest_dir.join(out_name))
        .map_err(|e| io::Error::new(e.error.kind(), format!("saving {out_name}: {}", e.error)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_url_defaults_and_overrides() {
        assert_eq!(runtime_url(None), ORT_ZIP_URL);
        assert_eq!(runtime_url(Some(String::new())), ORT_ZIP_URL);
        assert_eq!(
            runtime_url(Some("http://127.0.0.1:9999/ort.zip".into())),
            "http://127.0.0.1:9999/ort.zip"
        );
    }

    #[test]
    fn candidate_paths_follow_expected_priority() {
        let env = Path::new("/env/onnxruntime.dll");
        let exe_dir = Path::new("/app");
        let data_dir = Path::new("/data");
        assert_eq!(
            candidate_dll_paths(Some(env), Some(exe_dir), data_dir),
            vec![
                PathBuf::from("/env/onnxruntime.dll"),
                PathBuf::from("/app/onnxruntime.dll"),
                PathBuf::from("/app/runtime/onnxruntime.dll"),
                PathBuf::from("/data/runtime/onnxruntime.dll"),
            ]
        );
        assert_eq!(
            candidate_dll_paths(None, Some(exe_dir), data_dir),
            vec![
                PathBuf::from("/app/onnxruntime.dll"),
                PathBuf::from("/app/runtime/onnxruntime.dll"),
                PathBuf::from("/data/runtime/onnxruntime.dll"),
            ]
        );
    }

    #[test]
    fn extract_entry_verifies_size_and_sha256() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("test.zip");
        let payload = b"hello onnxruntime";
        let digest = format!("{:x}", Sha256::digest(payload));
        {
            let file = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(file);
            zw.start_file("pkg/lib/onnxruntime.dll", zip::write::SimpleFileOptions::default())
                .unwrap();
            zw.write_all(payload).unwrap();
            zw.finish().unwrap();
        }
        let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        assert!(extract_entry(
            &mut archive,
            "pkg/lib/onnxruntime.dll",
            dir.path(),
            "bad.dll",
            payload.len() as u64,
            "0000"
        )
        .is_err());
        assert!(!dir.path().join("bad.dll").exists());

        let mut archive = zip::ZipArchive::new(File::open(&zip_path).unwrap()).unwrap();
        extract_entry(
            &mut archive,
            "pkg/lib/onnxruntime.dll",
            dir.path(),
            "good.dll",
            payload.len() as u64,
            &digest,
        )
        .unwrap();
        assert_eq!(fs::read(dir.path().join("good.dll")).unwrap(), payload);
    }
}
