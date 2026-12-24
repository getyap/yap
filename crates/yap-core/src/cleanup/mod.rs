//! Optional, local transcript cleanup for Windows and Linux using the Hex
//! CleanupTagger v3 schema-3 runtime (MIT-licensed from anomalyco/hex).
//! Only the explicit install action uses the network. Dictation always fails
//! open to the raw text.
mod atoms;
mod clock;
mod config;
mod crf;
mod itn;
mod post;
mod render;
mod safety;
mod v3;

use anyhow::{anyhow, ensure, Context, Result};
use atoms::Atoms;
use config::{Asr, Config, OUTPUTS, WIDTHS};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex, TryLockError,
    },
    time::{Duration, Instant},
};
use tokenizers::Tokenizer;
use v3::{Logits, ProtectedTerms};

const URL: &str = "https://github.com/anomalyco/hex/releases/download/model-cleanup-tagger-3/HexCleanupTagger-3-onnx.zip";
const HASH: &str = "e8e468e3e36b45a0c62f6aab136a49ecb0de451e43690f02bffe5303140c42ce";
const SIZE: usize = 26_975_342;

fn archive(dir: &Path) -> PathBuf {
    dir.join("models/cleanup-v3.zip")
}

pub fn installed(dir: &Path) -> bool {
    fs::metadata(archive(dir)).is_ok_and(|m| m.len() == SIZE as u64)
}

pub async fn install(dir: PathBuf) -> Result<()> {
    let mut response = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()?
        .get(URL)
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::with_capacity(SIZE);
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= SIZE,
            "oversized cleanup archive"
        );
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || -> Result<()> {
        let mut model = Model::load(&bytes)?;
        model.clean("We can, uh, ship.", Asr::Qwen3)?;
        let directory = dir.join("models");
        fs::create_dir_all(&directory)?;
        let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
        tmp.write_all(&bytes)?;
        tmp.persist(archive(&dir))?;
        Ok(())
    })
    .await?
}

struct Model {
    session: Session,
    tokenizer: Tokenizer,
    config: Config,
    cls: i64,
    sep: i64,
    style_prose: i64,
    asr_qwen3: i64,
    asr_parakeet: i64,
    asr_apple: i64,
}

impl Model {
    fn load(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() == SIZE && format!("{:x}", Sha256::digest(bytes)) == HASH,
            "invalid cleanup archive"
        );
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let mut read = |name: &str| -> Result<Vec<u8>> {
            let mut data = Vec::new();
            zip.by_name(&format!("cleanup-v3/{name}"))?
                .read_to_end(&mut data)?;
            Ok(data)
        };
        let config = Config::parse(&read("runtime.json")?).map_err(|e| anyhow!("{e}"))?;
        let tokenizer =
            Tokenizer::from_bytes(read("tokenizer.json")?).map_err(|e| anyhow!("{e}"))?;
        let id = |name: &str| -> Result<i64> {
            tokenizer
                .token_to_id(name)
                .map(i64::from)
                .with_context(|| format!("missing cleanup token {name}"))
        };
        let cls = id("[CLS]")?;
        let sep = id("[SEP]")?;
        let (asr_qwen3, asr_parakeet, asr_apple, style_prose) = if config.prefix_tokens {
            (
                id("<asr:qwen3>")?,
                id("<asr:parakeet>")?,
                id("<asr:apple>")?,
                id("<style:prose>")?,
            )
        } else {
            (0, 0, 0, 0)
        };
        let session = Session::builder()?
            .with_intra_threads(4)
            .map_err(ort::Error::<()>::from)?
            // Without this, int8 math overflows on x86-64 CPUs that lack VNNI and cleanup
            // silently returns the raw text. CPUs with VNNI ignore the setting.
            .with_precise_qmm()
            .map_err(ort::Error::<()>::from)?
            .commit_from_memory(&read("cleanup_tagger_v3.int8.onnx")?)?;
        Ok(Self {
            session,
            tokenizer,
            config,
            cls,
            sep,
            style_prose,
            asr_qwen3,
            asr_parakeet,
            asr_apple,
        })
    }

    fn prefix_for(&self, asr: Asr) -> Vec<i64> {
        if !self.config.prefix_tokens {
            return vec![self.cls];
        }
        let asr_id = match asr {
            Asr::Qwen3 => self.asr_qwen3,
            Asr::Parakeet => self.asr_parakeet,
            Asr::Apple => self.asr_apple,
        };
        vec![self.cls, asr_id, self.style_prose]
    }

    fn clean(&mut self, raw: &str, asr: Asr) -> Result<String> {
        let deadline = Instant::now() + Duration::from_secs(3);
        let protected = ProtectedTerms::default();
        let mut lines = Vec::new();
        for line in raw.split('\n') {
            let atoms = Atoms::new(line);
            if atoms.items.is_empty() {
                lines.push(line.to_owned());
                continue;
            }
            let words = atoms.model_words();
            let logits = self.score(&words, asr, deadline)?;
            let (rendered, _, _) = v3::decode(&atoms, &logits, &self.config, asr, &protected)
                .map_err(|e| anyhow!("{e}"))?;
            lines.push(rendered);
        }
        Ok(post::finish(&lines.join("\n")))
    }

    fn score(&mut self, words: &[String], asr: Asr, deadline: Instant) -> Result<Vec<Logits>> {
        let mut encoded = Vec::with_capacity(words.len());
        for word in words {
            ensure!(
                word.len() <= 256 && Instant::now() < deadline,
                "cleanup budget exceeded"
            );
            let tokens = self
                .tokenizer
                .encode(word.as_str(), false)
                .map_err(|e| anyhow!("{e}"))?;
            ensure!(!tokens.is_empty(), "empty cleanup token");
            encoded.push(tokens);
        }
        let prefix = self.prefix_for(asr);
        let max_seq = self.config.max_seq_len.min(256);
        let mut logits = vec![Logits::default(); words.len()];
        let mut margins = vec![0usize; words.len()];
        let mut start = 0;
        while start < words.len() {
            ensure!(Instant::now() < deadline, "cleanup timed out");
            let mut ids = prefix.clone();
            let mut positions = Vec::new();
            let mut end = start;
            while end < words.len() && ids.len() + encoded[end].len() + 1 <= max_seq {
                positions.push(ids.len());
                ids.extend(encoded[end].get_ids().iter().copied().map(i64::from));
                end += 1;
            }
            ensure!(end > start, "cleanup word too long");
            ids.push(self.sep);
            let count = ids.len();
            let outputs = self.session.run(ort::inputs! {
                "input_ids" => Tensor::from_array(([1, count], ids))?,
                "attention_mask" => Tensor::from_array(([1, count], vec![1i64; count]))?
            })?;
            ensure!(Instant::now() < deadline, "cleanup timed out");

            let extract = |idx: usize| -> Result<&[f32]> {
                let name = OUTPUTS[idx];
                let width = WIDTHS[idx];
                let (shape, values) = outputs
                    .get(name)
                    .with_context(|| format!("missing {name} head"))?
                    .try_extract_tensor::<f32>()?;
                ensure!(
                    **shape == [1, count as i64, width as i64]
                        && values.len() == count * width
                        && values.iter().all(|v| v.is_finite()),
                    "invalid {name} logits"
                );
                Ok(values)
            };
            let action_vals = extract(0)?;
            let left_vals = extract(1)?;
            let right_vals = extract(2)?;
            let case_vals = extract(3)?;
            let span_vals = extract(4)?;

            let win_len = positions.len();
            for (local, &pos) in positions.iter().enumerate() {
                let i = start + local;
                let margin = local.min(win_len - 1 - local) + 1;
                if margin > margins[i] {
                    margins[i] = margin;
                    logits[i] = Logits {
                        action: std::array::from_fn(|k| action_vals[pos * 15 + k]),
                        left: std::array::from_fn(|k| left_vals[pos * 64 + k]),
                        right: std::array::from_fn(|k| right_vals[pos * 64 + k]),
                        case: std::array::from_fn(|k| case_vals[pos * 4 + k]),
                        span: std::array::from_fn(|k| span_vals[pos * 11 + k]),
                    };
                }
            }
            if end == words.len() {
                break;
            }
            start = (start + 1).max(end.saturating_sub(16));
        }
        ensure!(!margins.contains(&0), "cleanup missing atom scores");
        Ok(logits)
    }
}

/// A loaded model with its data directory and last use.
type Cache<M> = Mutex<Option<(PathBuf, M, Instant)>>;

static CACHE: Cache<Model> = Mutex::new(None);
static REAPER_RUNNING: AtomicBool = AtomicBool::new(false);
const IDLE_UNLOAD: Duration = Duration::from_secs(600);

/// Clears the running flag even if the runtime drops the task before it finishes.
struct ReaperGuard(&'static AtomicBool);

impl Drop for ReaperGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// Starts the idle-unload task unless one is already running. Returns whether it started one.
fn ensure_reaper<M: Send>(
    cache: &'static Cache<M>,
    running: &'static AtomicBool,
    idle: Duration,
) -> bool {
    if running.swap(true, Ordering::AcqRel) {
        return false;
    }
    tokio::spawn(reap_when_idle(cache, ReaperGuard(running), idle));
    true
}

async fn reap_when_idle<M: Send>(cache: &'static Cache<M>, guard: ReaperGuard, idle: Duration) {
    loop {
        let wait = match cache.try_lock() {
            Ok(mut slot) => {
                let left = slot
                    .as_ref()
                    .and_then(|(_, _, last)| idle.checked_sub(last.elapsed()))
                    .filter(|left| !left.is_zero());
                let Some(left) = left else {
                    *slot = None;
                    // Clear the flag before unlocking, so a model loaded next gets its own reaper.
                    drop(guard);
                    return;
                };
                left
            }
            // Loading or cleaning right now, so it can't be idle before another full period.
            Err(TryLockError::WouldBlock) => idle,
            Err(TryLockError::Poisoned(_)) => return,
        };
        tokio::time::sleep(wait).await;
    }
}

pub fn unload() {
    if let Ok(mut cache) = CACHE.try_lock() {
        *cache = None;
    }
}

pub async fn clean(dir: PathBuf, raw: String) -> String {
    if raw.len() > 16000 || raw.trim().is_empty() || !installed(&dir) {
        return raw;
    }
    let input = raw.clone();
    let work = tokio::task::spawn_blocking(move || -> Result<String> {
        let mut cache = CACHE.lock().map_err(|_| anyhow!("cleanup unavailable"))?;
        if !cache.as_ref().is_some_and(|(path, _, _)| *path == dir) {
            let model = Model::load(&fs::read(archive(&dir))?)?;
            *cache = Some((dir, model, Instant::now()));
        }
        let (_, model, last) = cache.as_mut().context("cleanup unavailable")?;
        *last = Instant::now();
        model.clean(&input, Asr::Qwen3)
    });
    let result = tokio::time::timeout(Duration::from_secs(10), work).await;
    ensure_reaper(&CACHE, &REAPER_RUNNING, IDLE_UNLOAD);
    match result {
        Ok(Ok(Ok(text))) if !text.trim().is_empty() => text,
        _ => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_bundle_fails_load() {
        assert!(Model::load(b"corrupt").is_err());
    }

    #[tokio::test]
    async fn real_cleanup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().to_owned();
        let input = "Let's meet on Tuesday, sorry, Wednesday.\nWe can, uh, ship.";
        assert_eq!(clean(path.clone(), input.into()).await, input);
        let Some(file) = std::env::var_os("YAP_CLEANUP_TEST_ARCHIVE") else {
            return Ok(());
        };
        fs::create_dir_all(path.join("models"))?;
        fs::copy(&file, archive(&path))?;
        // `clean()` hides failures by returning the raw text, so run the model directly first to
        // put the real error in the test output.
        let mut model = Model::load(&fs::read(&file)?).context("loading the cleanup model")?;
        assert_eq!(
            model
                .clean(input, Asr::Qwen3)
                .context("running the cleanup model")?,
            "Let's meet on Wednesday.\nWe can ship."
        );
        assert_eq!(
            clean(path.clone(), input.into()).await,
            "Let's meet on Wednesday.\nWe can ship."
        );
        for row in include_str!("../../../../Tests/cleanup.tsv").lines() {
            let (src, expected) = row.split_once('\t').unwrap();
            assert_eq!(clean(path.clone(), src.into()).await, expected, "{src}");
        }
        // Also verify Parakeet and Apple ASR policies directly on the real ONNX model.
        assert_eq!(
            model.clean(
                "Hey, could you please give me a microphone no, I mean uh microphone stand.",
                Asr::Parakeet
            )?,
            "Hey, could you please give me a microphone stand."
        );
        assert_eq!(
            model.clean(
                "Hey, this seems to work, but um I'm not really sure if we can meet at like 5 pm. I mean uh sorry 6 pm.",
                Asr::Parakeet
            )?,
            "Hey, this seems to work, but, I'm not really sure if we can meet at 6 pm."
        );
        assert_eq!(
            model.clean("Give me five minutes, no, like ten minutes.", Asr::Parakeet)?,
            "Give me ten minutes."
        );
        assert_eq!(
            model.clean("Book two, no, like three tickets.", Asr::Parakeet)?,
            "Book three tickets."
        );
        assert_eq!(
            model.clean("Can we meet at five pm? No, six pm tomorrow.", Asr::Parakeet)?,
            "Can we meet at 6 pm tomorrow."
        );
        assert_eq!(
            model.clean("Can we meet at five pm? No, six pm tomorrow.", Asr::Qwen3)?,
            "Can we meet at six pm tomorrow."
        );
        for asr in [Asr::Qwen3, Asr::Parakeet, Asr::Apple] {
            let kept_day = model.clean("Can we meet at five pm tomorrow? Uh no, six pm.", asr)?;
            assert!(kept_day.contains("tomorrow"), "{}: {kept_day}", asr.name());
        }
        assert_eq!(
            model.clean("I don't want to delete --force or port 8080.", Asr::Parakeet)?,
            "I don't want to delete --force or port 8080."
        );
        let long = "This is a test of the system. ".repeat(76)
            + "Let's meet on Tuesday, sorry, Wednesday.";
        assert!(clean(path, long)
            .await
            .ends_with("Let's meet on Wednesday."));
        Ok(())
    }

    #[tokio::test]
    async fn only_one_reaper_runs_and_it_unloads_an_idle_model() {
        static CACHE: Cache<()> = Mutex::new(None);
        static RUNNING: AtomicBool = AtomicBool::new(false);
        let idle = Duration::from_millis(80);
        let touch = || *CACHE.lock().unwrap() = Some((PathBuf::new(), (), Instant::now()));

        touch();
        assert!(ensure_reaper(&CACHE, &RUNNING, idle));
        for _ in 0..50 {
            assert!(!ensure_reaper(&CACHE, &RUNNING, idle), "second reaper");
        }
        // Use halfway through the idle period postpones the unload.
        tokio::time::sleep(idle / 2).await;
        touch();
        let last_use = Instant::now();
        while RUNNING.load(Ordering::Acquire) {
            assert!(last_use.elapsed() < Duration::from_secs(5), "never unloaded");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(last_use.elapsed() >= idle);
        assert!(CACHE.lock().unwrap().is_none());

        // The next model gets a new reaper.
        touch();
        assert!(ensure_reaper(&CACHE, &RUNNING, idle));
    }

    #[test]
    fn reaper_flag_clears_when_its_runtime_shuts_down() {
        static CACHE: Cache<()> = Mutex::new(None);
        static RUNNING: AtomicBool = AtomicBool::new(false);
        *CACHE.lock().unwrap() = Some((PathBuf::new(), (), Instant::now()));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async { assert!(ensure_reaper(&CACHE, &RUNNING, IDLE_UNLOAD)) });
        drop(runtime);
        assert!(!RUNNING.load(Ordering::Acquire));
    }
}
