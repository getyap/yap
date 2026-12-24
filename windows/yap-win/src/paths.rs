//! Where this instance keeps its files, and the names it shares with other processes.
//!
//! `YAP_DATA_DIR` moves everything Yap stores into one folder and gives the instance its own mutex,
//! pipe and window class. A test instance therefore never reads, changes or messages the Yap that
//! the user is running. Every file access in this crate must go through here instead of
//! `yap_core::config::AppPaths`, or a test run would touch the user's real history.

#![cfg_attr(not(windows), allow(dead_code))]

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use yap_core::config::AppPaths;

const PIPE_PREFIX: &str = r"\\.\pipe\";
const DEFAULT_PIPE: &str = r"\\.\pipe\io.github.mohiwalla.yap.ui";
const DEFAULT_MUTEX: &str = r"Local\io.github.mohiwalla.yap.single_instance";
const DEFAULT_COORDINATOR_CLASS: &str = "YapSingleInstanceMsgWnd";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// `None` for the normal per-user folder.
    data_dir: Option<PathBuf>,
    pub mutex_name: String,
    /// Full path of the pipe shared with `YapUI.exe`.
    pub pipe_name: String,
    /// Class of the hidden window a second launch messages. Unique per mutex name, because a
    /// window lookup by a shared class name could reach another instance.
    pub coordinator_class: String,
    /// Pipe for test commands. `None` unless a test environment variable asked for it.
    pub control_pipe: Option<String>,
}

impl Instance {
    fn resolve(env: impl Fn(&str) -> Option<String>) -> Self {
        let env = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        let data_dir = env("YAP_DATA_DIR").map(|dir| {
            let dir = PathBuf::from(dir);
            std::path::absolute(&dir).unwrap_or(dir)
        });
        // Isolated data with shared names would still hand this launch to the user's instance.
        let suffix = data_dir
            .as_ref()
            .map(|dir| format!(".{:016x}", fnv1a(dir.to_string_lossy().as_bytes())))
            .unwrap_or_default();

        let named_mutex = env("YAP_MUTEX_NAME");
        let mutex_name = named_mutex.map_or_else(
            || format!("{DEFAULT_MUTEX}{suffix}"),
            |name| {
                if name.starts_with(r"Local\") || name.starts_with(r"Global\") {
                    name
                } else {
                    format!(r"Local\{name}")
                }
            },
        );
        let coordinator_class = if mutex_name == DEFAULT_MUTEX {
            DEFAULT_COORDINATOR_CLASS.to_string()
        } else {
            format!(
                "{DEFAULT_COORDINATOR_CLASS}.{:016x}",
                fnv1a(mutex_name.as_bytes())
            )
        };

        let named_pipe = env("YAP_PIPE_NAME").map(|name| pipe_path(&name));
        let control_pipe = env("YAP_TEST_CONTROL_PIPE")
            .map(|name| pipe_path(&name))
            .or_else(|| named_pipe.as_ref().map(|pipe| format!("{pipe}.control")));
        Self {
            data_dir,
            mutex_name,
            pipe_name: named_pipe.unwrap_or_else(|| format!("{DEFAULT_PIPE}{suffix}")),
            coordinator_class,
            control_pipe,
        }
    }

    /// The pipe name to hand to `YapUI.exe`, if it differs from the one it uses by default.
    pub fn custom_pipe_name(&self) -> Option<&str> {
        (self.pipe_name != DEFAULT_PIPE)
            .then(|| self.pipe_name.strip_prefix(PIPE_PREFIX))
            .flatten()
    }
}

fn pipe_path(name: &str) -> String {
    let bare = name.trim().strip_prefix(PIPE_PREFIX).unwrap_or(name.trim());
    format!("{PIPE_PREFIX}{bare}")
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

pub fn instance() -> &'static Instance {
    static INSTANCE: OnceLock<Instance> = OnceLock::new();
    INSTANCE.get_or_init(|| Instance::resolve(|name| std::env::var(name).ok()))
}

/// Whether this is a test instance with its own data folder.
pub fn is_isolated() -> bool {
    instance().data_dir.is_some()
}

pub fn data_dir() -> PathBuf {
    match &instance().data_dir {
        Some(dir) => dir.clone(),
        None => AppPaths::data_dir(),
    }
}

pub fn config_file() -> PathBuf {
    data_dir().join("config.json")
}

pub fn history_dir() -> PathBuf {
    data_dir().join("history")
}

pub fn models_dir() -> PathBuf {
    yap_core::local_asr::models_dir(&data_dir())
}

/// Audio file of a saved dictation. The caller checks that `id` is valid.
pub fn recording(history_dir: &Path, id: &str) -> PathBuf {
    history_dir.join(format!("{id}.wav"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve(vars: &[(&str, &str)]) -> Instance {
        Instance::resolve(|name| {
            vars.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn nothing_changes_without_test_variables() {
        for vars in [
            &[][..],
            &[("YAP_DATA_DIR", ""), ("YAP_PIPE_NAME", " "), ("YAP_MUTEX_NAME", "")],
        ] {
            let instance = resolve(vars);
            assert_eq!(instance.data_dir, None);
            assert_eq!(instance.mutex_name, r"Local\io.github.mohiwalla.yap.single_instance");
            assert_eq!(instance.pipe_name, r"\\.\pipe\io.github.mohiwalla.yap.ui");
            assert_eq!(instance.coordinator_class, "YapSingleInstanceMsgWnd");
            assert_eq!(instance.control_pipe, None);
            assert_eq!(instance.custom_pipe_name(), None);
        }
    }

    #[test]
    fn a_separate_data_folder_never_shares_names_with_the_users_instance() {
        let real = resolve(&[]);
        let a = resolve(&[("YAP_DATA_DIR", "/tmp/a")]);
        let b = resolve(&[("YAP_DATA_DIR", "/tmp/b")]);
        for (x, y) in [(&real, &a), (&real, &b), (&a, &b)] {
            assert_ne!(x.mutex_name, y.mutex_name);
            assert_ne!(x.pipe_name, y.pipe_name);
            assert_ne!(x.coordinator_class, y.coordinator_class);
        }
        assert_eq!(a.control_pipe, None, "commands need their own opt-in");
        assert!(a.custom_pipe_name().is_some(), "YapUI.exe must be told");
        assert!(a.data_dir.as_ref().unwrap().is_absolute());
    }

    #[test]
    fn names_can_be_chosen() {
        let instance = resolve(&[
            ("YAP_DATA_DIR", "/tmp/a"),
            ("YAP_MUTEX_NAME", "yap-test-1"),
            ("YAP_PIPE_NAME", "yap-test-1"),
        ]);
        assert_eq!(instance.mutex_name, r"Local\yap-test-1");
        assert_eq!(instance.pipe_name, r"\\.\pipe\yap-test-1");
        assert_eq!(instance.custom_pipe_name(), Some("yap-test-1"));
        assert_eq!(instance.control_pipe.as_deref(), Some(r"\\.\pipe\yap-test-1.control"));
        assert_ne!(instance.coordinator_class, DEFAULT_COORDINATOR_CLASS);

        let full = resolve(&[
            ("YAP_MUTEX_NAME", r"Global\yap"),
            ("YAP_PIPE_NAME", r"\\.\pipe\x"),
            ("YAP_TEST_CONTROL_PIPE", "ctl"),
        ]);
        assert_eq!(full.mutex_name, r"Global\yap");
        assert_eq!(full.pipe_name, r"\\.\pipe\x");
        assert_eq!(full.control_pipe.as_deref(), Some(r"\\.\pipe\ctl"));
    }
}
