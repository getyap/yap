//! Optional, local transcript cleanup for Windows and Linux. Only the explicit
//! install action uses the network. Dictation always fails open to the raw text.
mod decoder;

use anyhow::{anyhow, ensure, Context, Result};
use ort::{session::Session, value::Tensor};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tokenizers::Tokenizer;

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
        model.clean("We can, uh, ship.")?;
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
    decoder: decoder::Decoder,
    prefix: [i64; 3],
    sep: i64,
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
        let decoder = serde_json::from_slice(&read("runtime.json")?)?;
        let tokenizer =
            Tokenizer::from_bytes(read("tokenizer.json")?).map_err(|e| anyhow!("{e}"))?;
        let id = |name: &str| {
            tokenizer
                .token_to_id(name)
                .map(i64::from)
                .context("missing cleanup token")
        };
        let prefix = [id("[CLS]")?, id("<asr:qwen3>")?, id("<style:prose>")?];
        let sep = id("[SEP]")?;
        let session = Session::builder()?
            .with_intra_threads(4)
            .map_err(ort::Error::<()>::from)?
            .commit_from_memory(&read("cleanup_tagger_v3.int8.onnx")?)?;
        Ok(Self {
            session,
            tokenizer,
            decoder,
            prefix,
            sep,
        })
    }

    fn clean(&mut self, raw: &str) -> Result<String> {
        let deadline = Instant::now() + Duration::from_secs(1);
        let mut lines = Vec::new();
        for line in raw.split('\n') {
            let words = decoder::model_words(line);
            if words.len() < 2 {
                lines.push(line.to_owned());
                continue;
            }
            let mut encoded = Vec::with_capacity(words.len());
            for (i, &word) in words.iter().enumerate() {
                ensure!(
                    word.len() <= 256 && Instant::now() < deadline,
                    "cleanup budget exceeded"
                );
                // Restore sentence case when a skipped hesitation began a sentence.
                let mut capitalized;
                let mut input = word;
                if i > 0 && words[i - 1].ends_with('.') {
                    let offset = |w: &str| w.as_ptr() as usize - line.as_ptr() as usize;
                    let gap = &line[offset(words[i - 1]) + words[i - 1].len()..offset(word)];
                    if !gap.trim().is_empty() && word.starts_with(|c: char| c.is_ascii_lowercase())
                    {
                        capitalized = word.to_owned();
                        capitalized[..1].make_ascii_uppercase();
                        input = &capitalized;
                    }
                }
                let tokens = self
                    .tokenizer
                    .encode(input, false)
                    .map_err(|e| anyhow!("{e}"))?;
                ensure!(!tokens.is_empty(), "empty cleanup token");
                encoded.push(tokens);
            }
            // Stitch overlapping windows, taking the most central prediction for each word.
            let mut emissions = vec![[0.; 15]; words.len()];
            let mut margins = vec![0; words.len()];
            let mut start = 0;
            while start < words.len() {
                ensure!(Instant::now() < deadline, "cleanup timed out");
                let mut ids = self.prefix.to_vec();
                let mut positions = Vec::new();
                let mut end = start;
                while end < words.len() && ids.len() + encoded[end].len() < 512 {
                    positions.push(ids.len());
                    ids.extend(encoded[end].get_ids().iter().copied().map(i64::from));
                    end += 1;
                }
                ensure!(end > start, "cleanup word too long");
                ids.push(self.sep);
                let count = ids.len();
                let outputs = self.session.run(ort::inputs! {
                    "input_ids" => Tensor::from_array(([1,count],ids))?,
                    "attention_mask" => Tensor::from_array(([1,count],vec![1i64;count]))?
                })?;
                let (shape, values) = outputs
                    .get("action_logits")
                    .context("missing action head")?
                    .try_extract_tensor::<f32>()?;
                ensure!(
                    **shape == [1, count as i64, 15] && values.iter().all(|v| v.is_finite()),
                    "invalid action logits"
                );
                for (j, pos) in positions.into_iter().enumerate() {
                    let i = start + j;
                    let margin = (j + 1).min(end - i);
                    if margin > margins[i] {
                        margins[i] = margin;
                        emissions[i] = std::array::from_fn(|k| f64::from(values[pos * 15 + k]));
                    }
                }
                if end == words.len() {
                    break;
                }
                start = (start + 1).max(end.saturating_sub(16));
            }
            let mut actions = self.decoder.actions(&emissions);
            decoder::scheduling_actions(&words, &mut actions);
            lines.push(decoder::render(line, &words, &actions));
        }
        Ok(lines.join("\n"))
    }
}

static CACHE: Mutex<Option<(PathBuf, Model, Instant)>> = Mutex::new(None);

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
        model.clean(&input)
    });
    let result = tokio::time::timeout(Duration::from_secs(3), work).await;
    tokio::spawn(async {
        let idle = Duration::from_secs(600);
        tokio::time::sleep(idle).await;
        if let Ok(mut cache) = CACHE.lock() {
            if cache.as_ref().is_some_and(|(_, _, t)| t.elapsed() >= idle) {
                *cache = None;
            }
        }
    });
    match result {
        Ok(Ok(Ok(text))) if !text.trim().is_empty() => text,
        _ => raw,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use decoder::Action::*;
    #[test]
    fn protect_meaning() {
        for token in [
            "not", "don't", "never", "no", "3", "foo.bar", "--force", "a@b", "src/main", "like",
            "Monday.",
        ] {
            let line = format!("keep {token} here");
            let words: Vec<_> = line.split_whitespace().collect();
            assert_eq!(decoder::render(&line, &words, &[Keep, Delete, Keep]), line);
        }
        let line = "Um, keep 8080 here";
        let words: Vec<_> = line.split_whitespace().collect();
        assert_eq!(
            decoder::render(line, &words, &[Delete, Keep, Delete, Keep]),
            "Keep 8080 here"
        );
        assert!(Model::load(b"corrupt").is_err());
    }

    #[test]
    fn numeric_corrections() {
        let render = |line: &str, actions: &[decoder::Action]| {
            decoder::render(line, &line.split_whitespace().collect::<Vec<_>>(), actions)
        };
        let pair = &[Keep, Original, Cue, Keep];
        assert_eq!(render("At 5:30, sorry, 6:15.", pair), "At 6:15.");
        assert_eq!(render("Order 5, no, 6.", pair), "Order 6.");
        assert_eq!(
            render("At 5 no 6:00 p.m.", &[Keep, Original, Cue, Keep, Keep]),
            "At 6:00 p.m."
        );
        let time = &[Keep, Original, Original, Cue, Keep, Keep];
        assert_eq!(render("At 5 p.m.? No, 6 p.m.", time), "At 6 p.m.");
        for line in [
            "At 5 pm? No, 6 people.",
            "At 5 pm? No, next week.",
            "At 5 pm? No, 26 pm.",
        ] {
            assert_eq!(render(line, time), line);
        }
        for line in [
            "Order 5, uh, 6.",
            "Order 5? No, 6.",
            "Use v1.2, no, 3.",
            "Use 5, no, 6/7.",
            "Use 5, no, tomorrow.",
        ] {
            assert_eq!(render(line, pair), line);
        }
        let unpaired = "At 5, no, 6.";
        assert_eq!(render(unpaired, &[Keep, Delete, Delete, Keep]), unpaired);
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
        fs::copy(file, archive(&path))?;
        assert_eq!(
            clean(path.clone(), input.into()).await,
            "Let's meet on Wednesday.\nWe can ship."
        );
        for row in include_str!("../../../../Tests/cleanup.tsv").lines() {
            let (input, expected) = row.split_once('\t').unwrap();
            assert_eq!(clean(path.clone(), input.into()).await, expected, "{input}");
        }
        let time = "Hey, can we meet tomorrow at 5 pm? No, 6 pm.";
        assert_eq!(
            clean(path.clone(), time.into()).await,
            "Hey, can we meet tomorrow at 6 pm."
        );
        for hesitant in [
            "Hey, can we meet at 5 pm? Um no, 6 pm.",
            "Hey, can we meet at 5 pm? Uh no, 6 pm.",
            "Hey, can we meet at 5 p.m.? Um, um no, uh 6 pm.",
        ] {
            assert_eq!(
                clean(path.clone(), hesitant.into()).await,
                "Hey, can we meet at 6 pm."
            );
        }
        let mismatched = "Meet at 5 pm? Um no, 6 people.";
        assert_eq!(clean(path.clone(), mismatched.into()).await, mismatched);
        let protected = "I don't want to delete --force or port 8080.";
        assert_eq!(clean(path.clone(), protected.into()).await, protected);
        let long = "This is a test of the system. ".repeat(76)
            + "Let's meet on Tuesday, sorry, Wednesday.";
        assert!(clean(path, long)
            .await
            .ends_with("Let's meet on Wednesday."));
        Ok(())
    }
}
