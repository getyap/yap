//! On-device speech recognition for Windows and Linux: the model catalog, opt-in downloads, and
//! transcription with ONNX Runtime. Only `download_model` uses the network.
//!
//! Everything that downloads, loads or transcribes blocks, so call it from `spawn_blocking` or a
//! worker thread.
mod engine;

use crate::{
    cleanup::{ensure_reaper, release_memory, Asr, Cache, IDLE_UNLOAD},
    download,
};
use engine::LoadedAsr;
use serde::{Deserialize, Deserializer, Serialize};
use std::{
    fmt, fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, PoisonError,
    },
    time::Instant,
};

/// A speech-to-text model. The string IDs are saved in `config.json` and shared with the macOS app.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize)]
pub enum TranscriptionModelId {
    /// Yap Cloud, the free hosted service.
    #[default]
    #[serde(rename = "cloud")]
    Cloud,
    #[serde(rename = "cohere-transcribe-2-nano")]
    CohereTranscribe2Nano,
    #[serde(rename = "parakeet-ultra")]
    ParakeetUltra,
    #[serde(rename = "parakeet-v3")]
    ParakeetV3,
    #[serde(rename = "parakeet-v2")]
    ParakeetV2,
}

impl TranscriptionModelId {
    pub const ALL: [Self; 5] = [
        Self::Cloud,
        Self::CohereTranscribe2Nano,
        Self::ParakeetUltra,
        Self::ParakeetV3,
        Self::ParakeetV2,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cloud => "cloud",
            Self::CohereTranscribe2Nano => "cohere-transcribe-2-nano",
            Self::ParakeetUltra => "parakeet-ultra",
            Self::ParakeetV3 => "parakeet-v3",
            Self::ParakeetV2 => "parakeet-v2",
        }
    }

    /// `None` for IDs this version doesn't know, such as macOS-only models.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|model| model.as_str() == id)
    }

    /// Whether audio stays on this computer.
    pub fn is_on_device(self) -> bool {
        self != Self::Cloud
    }

    /// Name to show in the UI.
    pub fn name(self) -> &'static str {
        descriptor(self).map_or("Yap Cloud", |model| model.name)
    }

    /// Cleanup policy for this model's transcripts.
    pub fn cleanup_asr(self) -> Asr {
        descriptor(self).map_or(Asr::Qwen3, |model| model.cleanup_asr)
    }
}

impl fmt::Display for TranscriptionModelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Unknown IDs become [`TranscriptionModelId::Cloud`]: one value from a newer or macOS config must
/// not make the whole file unreadable, because that resets every setting.
impl<'de> Deserialize<'de> for TranscriptionModelId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_model_id(deserializer)
    }
}

/// Reads a model ID, treating anything unknown as [`TranscriptionModelId::Cloud`].
pub fn deserialize_model_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<TranscriptionModelId, D::Error> {
    Ok(deserialize_opt_model_id(deserializer)?.unwrap_or_default())
}

/// Reads an optional model ID, treating anything unknown as `None`.
pub fn deserialize_opt_model_id<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<TranscriptionModelId>, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_str().and_then(TranscriptionModelId::from_id))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelArch {
    /// NeMo Conformer encoder with a token-and-duration transducer (Parakeet).
    NemoTdt,
    /// Conformer encoder with a cached attention decoder (Cohere Transcribe 2).
    CohereAed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelFile {
    pub filename: &'static str,
    pub url: &'static str,
    pub expected_bytes: u64,
}

/// An on-device model that can be downloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelDescriptor {
    pub id: TranscriptionModelId,
    pub name: &'static str,
    /// Plain-language traits shown under the name, e.g. "Fast · English".
    pub tagline: &'static str,
    pub description: &'static str,
    /// Download size, e.g. "489 MB".
    pub size_label: &'static str,
    pub approx_bytes: u64,
    pub languages: &'static [&'static str],
    pub license: &'static str,
    pub repo_url: &'static str,
    pub recommended: bool,
    pub arch: ModelArch,
    pub cleanup_asr: Asr,
    pub files: &'static [ModelFile],
}

const COHERE_LANGUAGES: [&str; 14] = [
    "Arabic",
    "Chinese",
    "Dutch",
    "English",
    "French",
    "German",
    "Greek",
    "Italian",
    "Japanese",
    "Korean",
    "Polish",
    "Portuguese",
    "Spanish",
    "Vietnamese",
];

const PARAKEET_LANGUAGES: [&str; 25] = [
    "Bulgarian",
    "Croatian",
    "Czech",
    "Danish",
    "Dutch",
    "English",
    "Estonian",
    "Finnish",
    "French",
    "German",
    "Greek",
    "Hungarian",
    "Italian",
    "Latvian",
    "Lithuanian",
    "Maltese",
    "Polish",
    "Portuguese",
    "Romanian",
    "Russian",
    "Slovak",
    "Slovenian",
    "Spanish",
    "Swedish",
    "Ukrainian",
];

/// On-device models in display order. Yap Cloud is not in it, as there is nothing to download.
pub const MODELS: &[ModelDescriptor] = &[
    ModelDescriptor {
        id: TranscriptionModelId::ParakeetUltra,
        name: "Parakeet Ultra",
        tagline: "Fast & reliable · 25 European languages",
        description: "Moondream’s post-trained Parakeet v3. Fast and dependable on short or long dictation.",
        size_label: "668 MB",
        approx_bytes: 667_868_883,
        languages: &PARAKEET_LANGUAGES,
        license: "CC BY 4.0",
        repo_url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx",
        recommended: true,
        arch: ModelArch::NemoTdt,
        cleanup_asr: Asr::Parakeet,
        files: &[
            ModelFile {
                filename: "nemo128.onnx",
                url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx/resolve/main/nemo128.onnx",
                expected_bytes: 139_764,
            },
            ModelFile {
                filename: "encoder-model.int8.onnx",
                url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx/resolve/main/int8/encoder-model.int8.onnx",
                expected_bytes: 649_431_593,
            },
            ModelFile {
                filename: "decoder_joint-model.int8.onnx",
                url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx/resolve/main/int8/decoder_joint-model.int8.onnx",
                expected_bytes: 18_203_490,
            },
            ModelFile {
                filename: "vocab.txt",
                url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx/resolve/main/vocab.txt",
                expected_bytes: 93_939,
            },
            ModelFile {
                filename: "config.json",
                url: "https://huggingface.co/Olicorne/parakeet-tdt-0.6b-v3-ultra-onnx/resolve/main/config.json",
                expected_bytes: 97,
            },
        ],
    },
    ModelDescriptor {
        id: TranscriptionModelId::CohereTranscribe2Nano,
        name: "Cohere Transcribe 2.0 Nano",
        tagline: "14 languages · Best for longer clips",
        description: "Strong on full sentences and detects the language you speak.",
        size_label: "489 MB",
        approx_bytes: 489_314_430,
        languages: &COHERE_LANGUAGES,
        license: "Apache 2.0",
        repo_url: "https://huggingface.co/istupakov/cohere-transcribe-2.0-nano-onnx",
        recommended: false,
        arch: ModelArch::CohereAed,
        cleanup_asr: Asr::Qwen3,
        files: &[
            ModelFile {
                filename: "nemo128.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/nemo128.onnx",
                expected_bytes: 138_778,
            },
            ModelFile {
                filename: "encoder-model.int8.onnx",
                url: "https://huggingface.co/istupakov/cohere-transcribe-2.0-nano-onnx/resolve/main/encoder-model.int8.onnx",
                expected_bytes: 395_855_083,
            },
            ModelFile {
                filename: "decoder-model.int8.onnx",
                url: "https://huggingface.co/istupakov/cohere-transcribe-2.0-nano-onnx/resolve/main/decoder-model.int8.onnx",
                expected_bytes: 93_112_634,
            },
            ModelFile {
                filename: "vocab.txt",
                url: "https://huggingface.co/istupakov/cohere-transcribe-2.0-nano-onnx/resolve/main/vocab.txt",
                expected_bytes: 207_432,
            },
            ModelFile {
                filename: "config.json",
                url: "https://huggingface.co/istupakov/cohere-transcribe-2.0-nano-onnx/resolve/main/config.json",
                expected_bytes: 503,
            },
        ],
    },
    ModelDescriptor {
        id: TranscriptionModelId::ParakeetV3,
        name: "Parakeet v3",
        tagline: "Fast · 25 European languages",
        description: "NVIDIA’s multilingual Parakeet TDT 0.6B.",
        size_label: "660 MB",
        approx_bytes: 660_163_211,
        languages: &PARAKEET_LANGUAGES,
        license: "CC BY 4.0",
        repo_url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx",
        recommended: false,
        arch: ModelArch::NemoTdt,
        cleanup_asr: Asr::Parakeet,
        files: &[
            ModelFile {
                filename: "nemo128.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/nemo128.onnx",
                expected_bytes: 138_778,
            },
            ModelFile {
                filename: "encoder-model.int8.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/encoder-model.int8.onnx",
                expected_bytes: 636_386_400,
            },
            ModelFile {
                filename: "decoder_joint-model.int8.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/decoder_joint-model.int8.onnx",
                expected_bytes: 23_543_873,
            },
            ModelFile {
                filename: "vocab.txt",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/vocab.txt",
                expected_bytes: 93_939,
            },
            ModelFile {
                filename: "config.json",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v3-onnx/resolve/main/config.json",
                expected_bytes: 221,
            },
        ],
    },
    ModelDescriptor {
        id: TranscriptionModelId::ParakeetV2,
        name: "Parakeet v2",
        tagline: "Fast · English",
        description: "NVIDIA’s English-only Parakeet TDT 0.6B.",
        size_label: "646 MB",
        approx_bytes: 646_251_576,
        languages: &["English"],
        license: "CC BY 4.0",
        repo_url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx",
        recommended: false,
        arch: ModelArch::NemoTdt,
        cleanup_asr: Asr::Parakeet,
        files: &[
            ModelFile {
                filename: "nemo128.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/main/nemo128.onnx",
                expected_bytes: 138_778,
            },
            ModelFile {
                filename: "encoder-model.int8.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/main/encoder-model.int8.onnx",
                expected_bytes: 636_386_400,
            },
            ModelFile {
                filename: "decoder_joint-model.int8.onnx",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/main/decoder_joint-model.int8.onnx",
                expected_bytes: 9_716_793,
            },
            ModelFile {
                filename: "vocab.txt",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/main/vocab.txt",
                expected_bytes: 9_384,
            },
            ModelFile {
                filename: "config.json",
                url: "https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/main/config.json",
                expected_bytes: 221,
            },
        ],
    },
];

/// `None` for [`TranscriptionModelId::Cloud`].
pub fn descriptor(id: TranscriptionModelId) -> Option<&'static ModelDescriptor> {
    MODELS.iter().find(|model| model.id == id)
}

/// Which model transcribes a dictation, and what to try if it fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscriptionPlan {
    pub primary: TranscriptionModelId,
    pub fallback: Option<TranscriptionModelId>,
    /// The chosen on-device model when its files are gone. Show an error that offers to download
    /// it again or pick another model; don't transcribe.
    pub missing_primary: Option<TranscriptionModelId>,
}

impl TranscriptionPlan {
    /// `is_ready` tells whether a model is downloaded, usually via [`is_downloaded`].
    ///
    /// An on-device choice never falls back to the cloud, not even when its files are missing: the
    /// user picked it so that audio stays on this computer.
    pub fn resolve(
        primary: TranscriptionModelId,
        offline_fallback_enabled: bool,
        fallback_model: Option<TranscriptionModelId>,
        is_ready: impl Fn(TranscriptionModelId) -> bool,
    ) -> Self {
        if primary.is_on_device() {
            return Self {
                primary,
                fallback: None,
                missing_primary: (!is_ready(primary)).then_some(primary),
            };
        }
        Self {
            primary,
            fallback: fallback_model
                .filter(|id| offline_fallback_enabled && id.is_on_device() && is_ready(*id)),
            missing_primary: None,
        }
    }

    /// Whether to open a hosted streaming session while recording.
    pub fn uses_cloud(&self) -> bool {
        self.primary == TranscriptionModelId::Cloud
    }
}

#[derive(Debug, thiserror::Error)]
pub enum AsrError {
    #[error("Yap Cloud doesn't run on this computer")]
    NotOnDevice,
    #[error("{} isn't downloaded", .0.name())]
    NotDownloaded(TranscriptionModelId),
    #[error("{} is already downloading", .0.name())]
    AlreadyDownloading(TranscriptionModelId),
    #[error("Download cancelled")]
    Cancelled,
    #[error("Download failed: {0}")]
    Network(#[from] reqwest::Error),
    #[error("Couldn't save the model: {0}")]
    Io(#[from] io::Error),
    #[error("Couldn't run the model: {0}")]
    Model(String),
}

impl From<anyhow::Error> for AsrError {
    fn from(error: anyhow::Error) -> Self {
        Self::Model(format!("{error:#}"))
    }
}

pub fn models_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("models")
}

pub fn model_dir(data_dir: &Path, id: TranscriptionModelId) -> PathBuf {
    models_dir(data_dir).join(id.as_str())
}

/// Whether all of a model's files are on disk. Always true for Yap Cloud, which has none.
pub fn is_downloaded(data_dir: &Path, id: TranscriptionModelId) -> bool {
    let dir = model_dir(data_dir, id);
    descriptor(id).is_none_or(|model| {
        model
            .files
            .iter()
            .all(|file| file_size(&dir.join(file.filename)) > 0)
    })
}

/// Disk space a model takes, including a partial download.
pub fn installed_bytes(data_dir: &Path, id: TranscriptionModelId) -> u64 {
    fs::read_dir(model_dir(data_dir, id)).map_or(0, |entries| {
        entries
            .flatten()
            .map(|entry| file_size(&entry.path()))
            .sum()
    })
}

fn file_size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |m| if m.is_file() { m.len() } else { 0 })
}

/// Where to download a model file into `dir`, the model's own folder: its usual address, or
/// `<base_url>/<model id>/<filename>` from a test server.
fn download_url(file: &ModelFile, dir: &Path, base_url: Option<&str>) -> String {
    match (base_url.filter(|base| !base.is_empty()), dir.file_name()) {
        (Some(base), Some(id)) => format!(
            "{}/{}/{}",
            base.trim_end_matches('/'),
            id.to_string_lossy(),
            file.filename
        ),
        _ => file.url.to_string(),
    }
}

/// Share of the progress bar for downloading; the rest is for checking that the model runs.
const DOWNLOAD_SHARE: f32 = 0.95;

/// Downloads a model and checks that it runs, reporting 0.0..=1.0 with a short status.
///
/// Setting `cancel` stops it promptly and deletes the partial download. After a network error the
/// files that did finish stay, so trying again doesn't fetch them twice.
pub fn download_model(
    data_dir: &Path,
    id: TranscriptionModelId,
    cancel: Arc<AtomicBool>,
    on_progress: impl Fn(f32, &str) + Send + Sync + 'static,
) -> Result<(), AsrError> {
    let model = descriptor(id).ok_or(AsrError::NotOnDevice)?;
    let dir = model_dir(data_dir, id);
    let _active = ActiveDownload::start(&dir).ok_or(AsrError::AlreadyDownloading(id))?;
    let was_downloaded = is_downloaded(data_dir, id);
    let needs_ort = !crate::ort_runtime::is_available(data_dir);
    let (ort_share, files_start) = if needs_ort { (0.12, 0.12) } else { (0.0, 0.0) };
    let files_span = DOWNLOAD_SHARE - files_start;
    let ort_result = if needs_ort {
        crate::ort_runtime::ensure_downloaded_with_progress(data_dir, &cancel, |done| {
            on_progress(done * ort_share, "Downloading");
        })
        .map_err(|err| {
            if cancel.load(Ordering::Relaxed) {
                AsrError::Cancelled
            } else {
                AsrError::Model(format!("{err:#}"))
            }
        })
    } else {
        Ok(())
    };
    let result = ort_result
        .and_then(|()| {
            fetch_files(model.files, &dir, &cancel, &|done| {
                on_progress(files_start + done * files_span, "Downloading");
            })
        })
        .and_then(|()| {
            on_progress(DOWNLOAD_SHARE, "Preparing");
            // Free the model in use, if idle, rather than holding two in memory.
            unload();
            crate::ort_runtime::ensure_initialized(data_dir)?;
            let checked = LoadedAsr::load(&dir, model.arch)
                .and_then(|mut loaded| loaded.transcribe(&[0; engine::SAMPLE_RATE]));
            release_memory();
            checked?;
            if cancel.load(Ordering::Relaxed) {
                return Err(AsrError::Cancelled);
            }
            Ok(())
        });
    match &result {
        Ok(()) => on_progress(1.0, "Ready"),
        // Files that can't be loaded are no use, and would make the model look downloaded.
        Err(AsrError::Model(_)) => remove_dir(&dir)?,
        Err(AsrError::Cancelled) if !was_downloaded => remove_dir(&dir)?,
        Err(_) => {}
    }
    result
}

fn fetch_files(
    files: &[ModelFile],
    dir: &Path,
    cancel: &AtomicBool,
    on_progress: &(dyn Fn(f32) + Send + Sync),
) -> Result<(), AsrError> {
    let fetch = async {
        fs::create_dir_all(dir)?;
        let client = download::client()?;
        // Lets tests download from a local server, such as `testing/cloud_mock/server.py`.
        let base_url = std::env::var("YAP_LOCAL_ASR_BASE_URL").ok();
        let total: u64 = files.iter().map(|file| file.expected_bytes).sum();
        let mut finished = 0;
        let mut reported = -1.0;
        // Often enough for a smooth bar without flooding the UI.
        let mut report = |bytes: u64| {
            let done = (bytes as f32 / total as f32).min(1.0);
            if done - reported >= 0.0025 || (done == 1.0 && reported < 1.0) {
                reported = done;
                on_progress(done);
            }
        };
        report(0);
        for file in files {
            let path = dir.join(file.filename);
            if file_size(&path) != file.expected_bytes {
                let url = download_url(file, dir, base_url.as_deref());
                fetch_file(&client, &url, &path, cancel, |bytes| {
                    report(finished + bytes)
                })
                .await?;
            }
            finished += file.expected_bytes;
            report(finished);
        }
        Ok(())
    };
    download::run_blocking(download::unless_cancelled(cancel, fetch))?
        .unwrap_or(Err(AsrError::Cancelled))
}

/// Streams to `<file>.part` and renames it once complete. Dropping the future, like any error,
/// deletes the partial file.
async fn fetch_file(
    client: &reqwest::Client,
    url: &str,
    path: &Path,
    cancel: &AtomicBool,
    mut on_bytes: impl FnMut(u64),
) -> Result<(), AsrError> {
    let mut part = path.as_os_str().to_owned();
    part.push(".part");
    let part = tempfile::TempPath::try_from_path(PathBuf::from(part))?;
    let mut response = client.get(url).send().await?.error_for_status()?;
    let mut out = fs::File::create(&part)?;
    let mut received = 0;
    while let Some(chunk) = response.chunk().await? {
        if cancel.load(Ordering::Relaxed) {
            return Err(AsrError::Cancelled);
        }
        out.write_all(&chunk)?;
        received += chunk.len() as u64;
        on_bytes(received);
    }
    if received == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "empty download").into());
    }
    out.sync_all()?;
    drop(out);
    part.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Folders being downloaded to, so two downloads never write the same files.
static ACTIVE_DOWNLOADS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

struct ActiveDownload(PathBuf);

impl ActiveDownload {
    fn all() -> MutexGuard<'static, Vec<PathBuf>> {
        ACTIVE_DOWNLOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn start(dir: &Path) -> Option<Self> {
        let mut active = Self::all();
        if active.iter().any(|other| other == dir) {
            return None;
        }
        active.push(dir.to_owned());
        Some(Self(dir.to_owned()))
    }
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        Self::all().retain(|dir| *dir != self.0);
    }
}

/// Unloads a model and deletes its files. Fails while it is downloading; cancel that instead.
pub fn delete_model(data_dir: &Path, id: TranscriptionModelId) -> io::Result<()> {
    if !id.is_on_device() {
        return Ok(());
    }
    let dir = model_dir(data_dir, id);
    let Some(_active) = ActiveDownload::start(&dir) else {
        return Err(io::Error::new(
            io::ErrorKind::ResourceBusy,
            AsrError::AlreadyDownloading(id),
        ));
    };
    // Waits for a transcription in progress and keeps the model from being reloaded meanwhile.
    let mut cache = lock_cache();
    if cache.as_ref().is_some_and(|(loaded, _, _)| *loaded == dir) {
        *cache = None;
        release_memory();
    }
    remove_dir(&dir)
}

fn remove_dir(dir: &Path) -> io::Result<()> {
    match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// The one loaded model, by its folder.
static CACHE: Cache<LoadedAsr> = Mutex::new(None);
static REAPER_RUNNING: AtomicBool = AtomicBool::new(false);

fn lock_cache() -> MutexGuard<'static, Option<(PathBuf, LoadedAsr, Instant)>> {
    CACHE.lock().unwrap_or_else(|poisoned| {
        // A panic while transcribing may have left the model in a bad state, so load it afresh.
        CACHE.clear_poison();
        let mut cache = poisoned.into_inner();
        *cache = None;
        cache
    })
}

/// Runs `work` on the model, loading it first (and unloading any other) if needed.
fn with_model<T>(
    data_dir: &Path,
    id: TranscriptionModelId,
    work: impl FnOnce(&mut LoadedAsr) -> anyhow::Result<T>,
) -> Result<T, AsrError> {
    let model = descriptor(id).ok_or(AsrError::NotOnDevice)?;
    let dir = model_dir(data_dir, id);
    let mut cache = lock_cache();
    let is_loaded = cache.as_ref().is_some_and(|(loaded, _, _)| *loaded == dir);
    // Another process may have deleted the files, as Yap's Linux window and daemon are separate.
    if !is_downloaded(data_dir, id) {
        if is_loaded {
            *cache = None;
            release_memory();
        }
        return Err(AsrError::NotDownloaded(id));
    }
    if !is_loaded {
        *cache = None;
        crate::ort_runtime::ensure_initialized(data_dir)?;
        let loaded = LoadedAsr::load(&dir, model.arch)?;
        *cache = Some((dir, loaded, Instant::now()));
        // Loading needs far more memory than the loaded model.
        release_memory();
    }
    let result = match cache.as_mut() {
        Some((_, model, last_use)) => {
            let result = work(model);
            *last_use = Instant::now();
            result
        }
        None => return Err(AsrError::NotDownloaded(id)),
    };
    drop(cache);
    ensure_reaper(&CACHE, &REAPER_RUNNING, IDLE_UNLOAD);
    Ok(result?)
}

/// Loads a model in the background so the next transcription starts right away. Call it when
/// recording starts. Failures are left for `transcribe_samples` to report.
pub fn prewarm(data_dir: &Path, id: TranscriptionModelId) {
    if !id.is_on_device() {
        return;
    }
    let data_dir = data_dir.to_owned();
    std::thread::spawn(move || with_model(&data_dir, id, |_| Ok(())));
}

/// Frees the loaded model unless it is in use. Models also unload after 10 idle minutes.
pub fn unload() {
    if let Ok(mut cache) = CACHE.try_lock() {
        if cache.take().is_some() {
            release_memory();
        }
    }
}

/// Transcribes 16 kHz mono audio of any length. Blocks while the model loads and runs.
pub fn transcribe_samples(
    data_dir: &Path,
    id: TranscriptionModelId,
    samples_16k: &[i16],
) -> Result<String, AsrError> {
    with_model(data_dir, id, |model| {
        if samples_16k.is_empty() {
            return Ok(String::new());
        }
        model.transcribe(samples_16k)
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod base_url_tests {
    use super::*;

    #[test]
    fn models_download_from_their_usual_address_unless_a_base_url_is_set() {
        for model in MODELS {
            let dir = model_dir(Path::new("data"), model.id);
            for file in model.files {
                assert_eq!(download_url(file, &dir, None), file.url);
                assert_eq!(download_url(file, &dir, Some("")), file.url);
                for base in ["http://127.0.0.1:9/models", "http://127.0.0.1:9/models/"] {
                    assert_eq!(
                        download_url(file, &dir, Some(base)),
                        format!("http://127.0.0.1:9/models/{}/{}", model.id, file.filename)
                    );
                }
            }
        }
    }
}
