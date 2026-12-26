use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};

use crate::audio_utils::encode_ima_adpcm_wav;
use crate::config::AppPaths;

/// One saved dictation entry (`<id>.txt` + `<id>.wav`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub text: String,
    pub audio_path: PathBuf,
    pub has_audio: bool,
}

/// Caches formatted day section labels per unique `YYYY-MM-DD` key so large
/// history lists compute `Local::now()` and date formatting once per unique day.
pub struct DayNameCache {
    today: NaiveDate,
    labels: HashMap<String, String>,
}

impl DayNameCache {
    pub fn new() -> Self {
        Self::with_today(Local::now().date_naive())
    }

    pub fn with_today(today: NaiveDate) -> Self {
        Self {
            today,
            labels: HashMap::with_capacity(64),
        }
    }

    pub fn get(&mut self, date_key: &str) -> &str {
        if !self.labels.contains_key(date_key) {
            let label = HistoryEntry::day_name_for_date_key(date_key, self.today);
            self.labels.insert(date_key.to_string(), label);
        }
        self.labels[date_key].as_str()
    }
}

impl Default for DayNameCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HistoryEntry {
    /// `2026-10-06`
    pub fn date_key(&self) -> &str {
        if self.id.len() >= 10 && self.id.is_char_boundary(10) {
            &self.id[..10]
        } else {
            &self.id
        }
    }

    /// `14:03`
    pub fn time_string(&self) -> String {
        if self.id.len() >= 16 && self.id.is_char_boundary(11) && self.id.is_char_boundary(16) {
            self.id[11..16].replace('-', ":")
        } else {
            String::new()
        }
    }

    /// Human section header: `"Today"`, `"Yesterday"`, or `"Monday, 5 October"` (with year if different).
    pub fn day_name(&self) -> String {
        Self::day_name_for_date_key(self.date_key(), Local::now().date_naive())
    }

    pub fn day_name_for_date_key(date_key: &str, today: NaiveDate) -> String {
        let Ok(day_date) = NaiveDate::parse_from_str(date_key, "%Y-%m-%d") else {
            return date_key.to_string();
        };
        let days_ago = (today - day_date).num_days();
        if days_ago == 0 {
            return "Today".to_string();
        }
        if days_ago == 1 {
            return "Yesterday".to_string();
        }
        if day_date.year() == today.year() {
            day_date.format("%A, %-d %B").to_string()
        } else {
            day_date.format("%A, %-d %B %Y").to_string()
        }
    }
}

pub struct HistoryStore;

impl HistoryStore {
    pub const SAMPLE_RATE: u32 = 16_000;

    /// Validates IDs like `2026-10-06_14-03-22` or `2026-10-06_14-03-22-2`.
    pub fn is_valid_id(id: &str) -> bool {
        let bytes = id.as_bytes();
        if bytes.len() < 19 {
            return false;
        }
        for (i, &c) in bytes[..19].iter().enumerate() {
            match i {
                4 | 7 | 13 | 16 => {
                    if c != b'-' {
                        return false;
                    }
                }
                10 => {
                    if c != b'_' {
                        return false;
                    }
                }
                _ => {
                    if !c.is_ascii_digit() {
                        return false;
                    }
                }
            }
        }
        if bytes.len() == 19 {
            return true;
        }
        bytes[19] == b'-' && bytes.len() > 20 && bytes[20..].iter().all(u8::is_ascii_digit)
    }

    pub fn make_id() -> String {
        Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
    }

    pub fn save(text: &str, samples: &[i16]) -> io::Result<HistoryEntry> {
        Self::save_in(text, samples, &AppPaths::history_dir())
    }

    /// Saves `<id>.wav` (IMA-ADPCM) and `<id>.txt` atomically. Returns the created entry.
    pub fn save_in(text: &str, samples: &[i16], directory: &Path) -> io::Result<HistoryEntry> {
        fs::create_dir_all(directory)?;
        let base = Self::make_id();
        let mut n = 1usize;
        let mut id = base.clone();
        while directory.join(format!("{id}.txt")).exists() {
            n += 1;
            id = format!("{base}-{n}");
        }

        let wav_path = directory.join(format!("{id}.wav"));
        let txt_path = directory.join(format!("{id}.txt"));
        let tmp_txt = directory.join(format!(".{id}.txt"));

        // Write audio first so an entry is only listed once its text exists.
        fs::write(&wav_path, encode_ima_adpcm_wav(samples, Self::SAMPLE_RATE))?;
        fs::write(&tmp_txt, text.as_bytes())?;
        fs::rename(&tmp_txt, &txt_path)?;

        Ok(HistoryEntry {
            id,
            text: text.to_string(),
            audio_path: wav_path,
            has_audio: true,
        })
    }

    /// Reads a single history entry by ID in O(1) without scanning the directory.
    pub fn get_in(id: &str, directory: &Path) -> Option<HistoryEntry> {
        if !Self::is_valid_id(id) {
            return None;
        }
        let txt_path = directory.join(format!("{id}.txt"));
        let text = fs::read_to_string(&txt_path).ok()?;
        let audio_path = directory.join(format!("{id}.wav"));
        let has_audio = audio_path.is_file();
        Some(HistoryEntry {
            id: id.to_string(),
            text,
            audio_path,
            has_audio,
        })
    }

    /// Lists every entry in the default history directory, newest first.
    pub fn list() -> Vec<HistoryEntry> {
        Self::list_in(&AppPaths::history_dir())
    }

    /// Lists every entry in `directory`, newest first.
    /// Collects `.wav` stems in the same `read_dir` pass so callers know `has_audio`
    /// without issuing per-row `stat` calls on the UI thread.
    pub fn list_in(directory: &Path) -> Vec<HistoryEntry> {
        let Ok(read_dir) = fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut txt_ids: Vec<String> = Vec::with_capacity(256);
        let mut wav_ids: Vec<String> = Vec::with_capacity(256);
        for item in read_dir.flatten() {
            let name = item.file_name();
            let Some((id, ext)) = name.to_str().and_then(|n| n.rsplit_once('.')) else {
                continue;
            };
            let ids = match ext {
                "txt" => &mut txt_ids,
                "wav" => &mut wav_ids,
                _ => continue,
            };
            if Self::is_valid_id(id) {
                ids.push(id.to_string());
            }
        }
        txt_ids.sort_unstable_by(|a, b| b.cmp(a));
        wav_ids.sort_unstable();

        // Each transcript is a separate file. Read large histories in bounded batches
        // so the filesystem can service multiple opens concurrently instead of serially.
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        {
            const PARALLEL_THRESHOLD: usize = if cfg!(target_os = "windows") { 256 } else { 512 };
            const MAX_WORKERS: usize = if cfg!(target_os = "windows") { 8 } else { 4 };
            if txt_ids.len() >= PARALLEL_THRESHOLD {
                let workers = std::thread::available_parallelism()
                    .map_or(1, |count| count.get().min(MAX_WORKERS));
                if workers > 1 {
                    let batch = txt_ids.len().div_ceil(workers);
                    let read = |ids: &[String]| {
                        Self::read_transcripts(ids.iter().cloned(), directory, &wav_ids)
                    };
                    let mut chunks = txt_ids.chunks(batch);
                    let tail = chunks.next_back().expect("nonempty history");
                    return std::thread::scope(|scope| {
                        let mut entries = Vec::with_capacity(txt_ids.len());
                        let mut reads = Vec::with_capacity(workers);
                        for ids in chunks {
                            reads.push(
                                std::thread::Builder::new()
                                    .spawn_scoped(scope, move || read(ids))
                                    .map_err(|_| read(ids)),
                            );
                        }
                        let tail = read(tail);
                        for read in reads {
                            entries.extend(match read {
                                Ok(thread) => thread.join().unwrap(),
                                Err(entries) => entries,
                            });
                        }
                        entries.extend(tail);
                        entries
                    });
                }
            }
        }
        Self::read_transcripts(txt_ids, directory, &wav_ids)
    }

    fn read_transcripts(
        ids: impl IntoIterator<Item = String>,
        directory: &Path,
        wav_ids: &[String],
    ) -> Vec<HistoryEntry> {
        let mut path = directory.to_path_buf();
        ids.into_iter()
            .filter_map(|id| {
                path.push(&id);
                path.set_extension("txt");
                let text = fs::read_to_string(&path);
                path.set_extension("wav");
                let audio_path = path.clone();
                path.pop();
                Some(HistoryEntry {
                    has_audio: wav_ids.binary_search(&id).is_ok(),
                    audio_path,
                    id,
                    text: text.ok()?,
                })
            })
            .collect()
    }

    /// Newest entry in the default history directory.
    pub fn latest() -> Option<HistoryEntry> {
        Self::latest_in(&AppPaths::history_dir())
    }

    /// Newest entry in `directory`, the same one `list_in` puts first. Reads only that entry's
    /// text, so the cost doesn't grow with the amount of saved text.
    pub fn latest_in(directory: &Path) -> Option<HistoryEntry> {
        let mut newest = String::new();
        for item in fs::read_dir(directory).ok()?.flatten() {
            let name = item.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".txt")) else {
                continue;
            };
            if id > newest.as_str() && Self::is_valid_id(id) {
                id.clone_into(&mut newest);
            }
        }
        // An unreadable newest file is rare; fall back so older entries still count.
        if newest.is_empty() {
            return None;
        }
        Self::get_in(&newest, directory).or_else(|| Self::list_in(directory).into_iter().next())
    }

    pub fn delete(id: &str) -> io::Result<()> {
        Self::delete_in(id, &AppPaths::history_dir())
    }

    pub fn delete_in(id: &str, directory: &Path) -> io::Result<()> {
        if !Self::is_valid_id(id) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Invalid history entry ID: {id}"),
            ));
        }
        fs::remove_file(directory.join(format!("{id}.txt")))?;
        let _ = fs::remove_file(directory.join(format!("{id}.wav")));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn large_history_keeps_newest_first_and_skips_invalid_text() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..600 {
            let id = format!("2026-10-06_14-03-{:02}-{}", i % 60, i / 60 + 2);
            fs::write(dir.path().join(format!("{id}.txt")), &id).unwrap();
            if i % 2 == 0 {
                fs::write(dir.path().join(format!("{id}.wav")), b"RIFF").unwrap();
            }
        }
        fs::write(dir.path().join("2026-10-07_14-03-00.txt"), [0xff]).unwrap();
        let entries = HistoryStore::list_in(dir.path());
        assert_eq!(entries.len(), 600);
        assert!(entries.windows(2).all(|pair| pair[0].id > pair[1].id));
        assert!(entries
            .iter()
            .all(|entry| entry.text == entry.id && entry.has_audio == entry.audio_path.is_file()));
        assert_eq!(
            HistoryStore::latest_in(dir.path()).as_ref(),
            entries.first()
        );
    }

    #[test]
    fn history_save_list_delete_and_id_validation() {
        assert!(HistoryStore::is_valid_id("2026-10-06_14-03-22"));
        assert!(HistoryStore::is_valid_id("2026-10-06_14-03-22-2"));
        assert!(!HistoryStore::is_valid_id("2026-10-06_14-03-22-"));
        assert!(!HistoryStore::is_valid_id("../etc/passwd"));

        let tmp = tempfile::tempdir().unwrap();
        let e1 = HistoryStore::save_in("First note", &[0, 100, -100, 0], tmp.path()).unwrap();
        let e2 = HistoryStore::save_in("Second note", &[0, 200, -200, 0], tmp.path()).unwrap();

        let listed = HistoryStore::list_in(tmp.path());
        assert_eq!(listed.len(), 2);
        let texts: HashSet<&str> = listed.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, HashSet::from(["First note", "Second note"]));
        assert!(e1.audio_path.exists());
        assert!(e2.audio_path.exists());

        HistoryStore::delete_in(&e1.id, tmp.path()).unwrap();
        assert_eq!(HistoryStore::list_in(tmp.path()).len(), 1);
        assert!(!e1.audio_path.exists());

        assert!(HistoryStore::delete_in("../bad", tmp.path()).is_err());
    }

    #[test]
    fn history_entry_date_and_time_helpers() {
        let entry = HistoryEntry {
            id: "2026-10-06_14-03-22".to_string(),
            text: "Hello".to_string(),
            audio_path: PathBuf::from("2026-10-06_14-03-22.wav"),
            has_audio: true,
        };
        assert_eq!(entry.date_key(), "2026-10-06");
        assert_eq!(entry.time_string(), "14:03");

        let today = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        let mut cache = DayNameCache::with_today(today);
        assert_eq!(cache.get("2026-10-06"), "Today");
        assert_eq!(cache.get("2026-10-05"), "Yesterday");
        assert_eq!(cache.get("2026-10-01"), "Thursday, 1 October");
        assert_eq!(cache.get("2026-10-01"), "Thursday, 1 October");
        assert_eq!(cache.get("2025-10-01"), "Wednesday, 1 October 2025");

        let tmp = tempfile::tempdir().unwrap();
        let saved = HistoryStore::save_in("Single lookup", &[0, 1, 2], tmp.path()).unwrap();
        let fetched = HistoryStore::get_in(&saved.id, tmp.path()).unwrap();
        assert_eq!(fetched.text, "Single lookup");
        assert!(fetched.has_audio);
        assert!(HistoryStore::get_in("../bad", tmp.path()).is_none());
    }

    #[test]
    fn saved_audio_is_compressed_and_decodes_to_the_same_length() {
        let tmp = tempfile::tempdir().unwrap();
        let samples: Vec<i16> = (0..48_000)
            .map(|i| ((f64::from(i) * 0.15).sin() * 8_000.0) as i16)
            .collect();
        let entry = HistoryStore::save_in("Compressed", &samples, tmp.path()).unwrap();
        let bytes = fs::read(&entry.audio_path).unwrap();
        assert!(bytes.len() * 38 < samples.len() * 2 * 10, "{}", bytes.len()); // over 3.8x
        let (decoded, rate) = crate::audio_utils::decode_ima_adpcm_wav(&bytes).unwrap();
        assert_eq!((decoded.len(), rate), (samples.len(), 16_000));
    }

    #[test]
    fn latest_matches_the_first_listed_entry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert!(HistoryStore::latest_in(dir).is_none());
        assert!(HistoryStore::latest_in(&dir.join("missing")).is_none());

        for (name, text) in [
            ("2026-10-06_14-03-22.txt", "older"),
            ("2026-10-06_14-03-22-2.txt", "newest"),
            ("2025-12-31_23-59-59.txt", "oldest"),
            (".2027-01-01_00-00-00.txt", "temp file"),
            ("9999-notes.txt", "not an entry"),
            ("2027-01-01_00-00-00.wav", "audio without text"),
        ] {
            fs::write(dir.join(name), text).unwrap();
        }
        let latest = HistoryStore::latest_in(dir).unwrap();
        assert_eq!(latest.text, "newest");
        assert!(!latest.has_audio);
        assert_eq!(latest, HistoryStore::list_in(dir)[0]);

        fs::write(dir.join("2026-10-06_14-03-22-2.wav"), "x").unwrap();
        let latest = HistoryStore::latest_in(dir).unwrap();
        assert!(latest.has_audio);
        assert_eq!(latest, HistoryStore::list_in(dir)[0]);

        // Invalid UTF-8 can't be read as text, so the next entry wins, as in `list_in`.
        fs::write(dir.join("2026-12-01_00-00-00.txt"), [0xff, 0xfe]).unwrap();
        assert_eq!(HistoryStore::latest_in(dir).unwrap().text, "newest");
    }
}
