#![cfg(windows)]

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use chrono::Local;

const MAX_LOG_BYTES: u64 = 512 * 1024;

static LOG_FILE: OnceLock<Mutex<Option<File>>> = OnceLock::new();

pub fn log_path() -> PathBuf {
    yap_core::config::AppPaths::data_dir().join("yap.log")
}

pub fn init() {
    let _ = LOG_FILE.get_or_init(|| {
        let path = log_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(meta) = fs::metadata(&path) {
            if meta.len() >= MAX_LOG_BYTES {
                let prev = path.with_extension("log.prev");
                let _ = fs::remove_file(&prev);
                let _ = fs::rename(&path, &prev);
            }
        }
        let file = OpenOptions::new().create(true).append(true).open(&path).ok();
        Mutex::new(file)
    });
}

pub fn write_line(msg: &str) {
    let ts = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let line = format!("[{ts}] {msg}\n");
    eprint!("{line}");

    if let Some(lock) = LOG_FILE.get() {
        if let Ok(mut guard) = lock.lock() {
            if let Some(file) = guard.as_mut() {
                let _ = file.write_all(line.as_bytes());
                let _ = file.flush();
            }
        }
    }
}

#[macro_export]
macro_rules! yap_log {
    ($($arg:tt)*) => {{
        $crate::log::write_line(&format!($($arg)*));
    }};
}
