use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Datelike, Local, NaiveDate};

use crate::audio_utils::encode_wav;
use crate::config::AppPaths;

/// One saved dictation entry (`<id>.txt` + `<id>.wav`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub id: String,
    pub text: String,
    pub audio_path: PathBuf,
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

    /// Saves `<id>.wav` and `<id>.txt` atomically. Returns the created entry.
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
        fs::write(&wav_path, encode_wav(samples, Self::SAMPLE_RATE))?;
        fs::write(&tmp_txt, text.as_bytes())?;
        fs::rename(&tmp_txt, &txt_path)?;

        Ok(HistoryEntry {
            id,
            text: text.to_string(),
            audio_path: wav_path,
        })
    }

    /// Lists every entry in the default history directory, newest first.
    pub fn list() -> Vec<HistoryEntry> {
        Self::list_in(&AppPaths::history_dir())
    }

    /// Lists every entry in `directory`, newest first.
    pub fn list_in(directory: &Path) -> Vec<HistoryEntry> {
        let Ok(read_dir) = fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut entries = Vec::new();
        for item in read_dir.flatten() {
            let path = item.path();
            if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if !Self::is_valid_id(id) {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let audio_path = directory.join(format!("{id}.wav"));
            entries.push(HistoryEntry {
                id: id.to_string(),
                text,
                audio_path,
            });
        }
        entries.sort_by(|a, b| b.id.cmp(&a.id));
        entries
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
        };
        assert_eq!(entry.date_key(), "2026-10-06");
        assert_eq!(entry.time_string(), "14:03");

        let today = NaiveDate::from_ymd_opt(2026, 10, 6).unwrap();
        assert_eq!(HistoryEntry::day_name_for_date_key("2026-10-06", today), "Today");
        assert_eq!(
            HistoryEntry::day_name_for_date_key("2026-10-05", today),
            "Yesterday"
        );
        assert_eq!(
            HistoryEntry::day_name_for_date_key("2026-10-01", today),
            "Thursday, 1 October"
        );
        assert_eq!(
            HistoryEntry::day_name_for_date_key("2025-10-01", today),
            "Wednesday, 1 October 2025"
        );
    }
}
