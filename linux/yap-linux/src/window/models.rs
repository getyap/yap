//! `Models` QObject behind the Models page: on-device speech models, the offline fallback and
//! transcript cleanup. Downloads report from their own threads, so nothing polls.
//!
//! `Main.qml` owns the only instance, which keeps downloads going while other pages show.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use yap_core::cleanup;
use yap_core::local_asr::{self, AsrError, TranscriptionModelId};

use super::model::notify_daemon_reload;
use crate::backend::desktop;
use crate::config::{self, LinuxConfig};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        // JSON list of on-device models. Never changes.
        #[qproperty(QString, catalog, READ, CONSTANT)]
        // JSON object with the download state of each model, and of "cleanup".
        #[qproperty(QString, state)]
        #[qproperty(QString, selected)]
        // Empty when Yap shows an error instead of falling back.
        #[qproperty(QString, fallback)]
        #[qproperty(bool, cleanup_enabled, cxx_name = "cleanupEnabled")]
        // Something is downloading.
        #[qproperty(bool, busy)]
        type Models = super::ModelsRust;

        #[qinvokable]
        fn refresh(self: Pin<&mut Models>);

        // Uses a model, downloading it first if needed.
        #[qinvokable]
        fn select(self: Pin<&mut Models>, id: &QString);

        #[qinvokable]
        fn download(self: Pin<&mut Models>, id: &QString);

        #[qinvokable]
        fn cancel(self: Pin<&mut Models>, id: &QString);

        #[qinvokable]
        fn remove(self: Pin<&mut Models>, id: &QString);

        #[qinvokable]
        #[cxx_name = "saveFallback"]
        fn save_fallback(self: Pin<&mut Models>, id: &QString);

        #[qinvokable]
        #[cxx_name = "saveCleanup"]
        fn save_cleanup(self: Pin<&mut Models>, enabled: bool);

        #[qinvokable]
        #[cxx_name = "openFolder"]
        fn open_folder(self: &Models, id: &QString);

        #[qinvokable]
        #[cxx_name = "openUrl"]
        fn open_url(self: &Models, url: &QString);
    }

    impl cxx_qt::Threading for Models {}
}

/// Stands for the cleanup model wherever a model ID is expected.
const CLEANUP: &str = "cleanup";

struct Download {
    cancel: Arc<AtomicBool>,
    progress: f32,
    status: String,
}

pub struct ModelsRust {
    catalog: QString,
    state: QString,
    selected: QString,
    fallback: QString,
    cleanup_enabled: bool,
    busy: bool,
    downloads: HashMap<String, Download>,
    errors: HashMap<String, String>,
    /// Model to use once its download is done, unless the user picks another one first.
    select_when_ready: Option<TranscriptionModelId>,
}

impl Default for ModelsRust {
    fn default() -> Self {
        let mut models = Self {
            catalog: QString::from(&catalog_json()),
            state: QString::default(),
            selected: QString::default(),
            fallback: QString::default(),
            cleanup_enabled: false,
            busy: false,
            downloads: HashMap::new(),
            errors: HashMap::new(),
            select_when_ready: None,
        };
        let cfg = config::load();
        models.selected = QString::from(cfg.transcription_model.as_str());
        models.fallback = QString::from(shown_fallback(&cfg));
        models.cleanup_enabled = cfg.cleanup_enabled && is_installed(CLEANUP);
        models.state = QString::from(&models.state_json());
        models
    }
}

fn catalog_json() -> String {
    let models: Vec<_> = local_asr::MODELS
        .iter()
        .map(|model| {
            serde_json::json!({
                "id": model.id.as_str(),
                "name": model.name,
                "tagline": model.tagline,
                "description": model.description,
                "size": model.size_label,
                "license": model.license,
                "repo": model.repo_url,
                "recommended": model.recommended,
            })
        })
        .collect();
    serde_json::Value::from(models).to_string()
}

fn is_installed(id: &str) -> bool {
    config::data_dir().is_ok_and(|dir| match TranscriptionModelId::from_id(id) {
        Some(model) => local_asr::is_downloaded(&dir, model),
        None => id == CLEANUP && cleanup::installed(&dir),
    })
}

fn shown_fallback(cfg: &LinuxConfig) -> &'static str {
    cfg.fallback_model
        .filter(|model| cfg.offline_fallback_enabled && is_installed(model.as_str()))
        .map_or("", TranscriptionModelId::as_str)
}

/// Settings to change after `model` was downloaded.
fn use_downloaded(cfg: &mut LinuxConfig, model: TranscriptionModelId, select: bool) {
    if select {
        cfg.transcription_model = model;
    }
    // The fallback is on by default, but has nothing to use until the first download.
    if cfg.offline_fallback_enabled && cfg.fallback_model.is_none() {
        cfg.fallback_model = Some(model);
    }
}

/// Settings to change before `model` is deleted.
fn forget_model(cfg: &mut LinuxConfig, model: TranscriptionModelId) {
    if cfg.transcription_model == model {
        cfg.transcription_model = TranscriptionModelId::Cloud;
    }
    if cfg.fallback_model == Some(model) {
        cfg.fallback_model = None;
    }
}

impl ModelsRust {
    fn state_json(&self) -> String {
        let ids = local_asr::MODELS.iter().map(|model| model.id.as_str());
        let state: serde_json::Map<_, _> = ids
            .chain([CLEANUP])
            .map(|id| {
                let download = self.downloads.get(id);
                let state = serde_json::json!({
                    // Files are still missing or unchecked while downloading.
                    "downloaded": download.is_none() && is_installed(id),
                    "downloading": download.is_some(),
                    "progress": download.map_or(0.0, |d| d.progress),
                    "status": download.map_or("", |d| d.status.as_str()),
                    "error": self.errors.get(id).map_or("", String::as_str),
                });
                (id.to_owned(), state)
            })
            .collect();
        serde_json::Value::from(state).to_string()
    }
}

impl qobject::Models {
    fn publish_state(mut self: Pin<&mut Self>) {
        let state = QString::from(&self.state_json());
        self.as_mut().set_state(state);
        let busy = !self.downloads.is_empty();
        self.as_mut().set_busy(busy);
    }

    fn show_config(mut self: Pin<&mut Self>, cfg: &LinuxConfig) {
        self.as_mut()
            .set_selected(QString::from(cfg.transcription_model.as_str()));
        self.as_mut()
            .set_fallback(QString::from(shown_fallback(cfg)));
        self.as_mut()
            .set_cleanup_enabled(cfg.cleanup_enabled && is_installed(CLEANUP));
    }

    fn update_config(self: Pin<&mut Self>, change: impl FnOnce(&mut LinuxConfig)) {
        match config::update(change) {
            Ok(cfg) => {
                self.show_config(&cfg);
                notify_daemon_reload();
            }
            Err(e) => config::log_line(&format!("couldn't save settings: {e:#}")),
        }
    }

    fn refresh(mut self: Pin<&mut Self>) {
        self.as_mut().show_config(&config::load());
        self.publish_state();
    }

    fn select(mut self: Pin<&mut Self>, id: &QString) {
        let Some(model) = TranscriptionModelId::from_id(&id.to_string()) else {
            return;
        };
        if is_installed(model.as_str()) && !self.downloads.contains_key(model.as_str()) {
            self.as_mut().rust_mut().select_when_ready = None;
            self.update_config(|cfg| cfg.transcription_model = model);
        } else {
            self.as_mut().rust_mut().select_when_ready = Some(model);
            self.download(id);
        }
    }

    fn download(mut self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        let Ok(dir) = config::data_dir() else {
            return;
        };
        let model = TranscriptionModelId::from_id(&id).filter(|model| model.is_on_device());
        if self.downloads.contains_key(&id) || (model.is_none() && id != CLEANUP) {
            return;
        }
        let cancel = Arc::<AtomicBool>::default();
        self.as_mut().rust_mut().errors.remove(&id);
        self.as_mut().rust_mut().downloads.insert(
            id.clone(),
            Download {
                cancel: Arc::clone(&cancel),
                progress: 0.0,
                status: "Downloading".into(),
            },
        );
        self.as_mut().publish_state();

        let thread = self.qt_thread();
        super::runtime().spawn_blocking(move || {
            let on_progress = {
                let (thread, id) = (thread.clone(), id.clone());
                let gate = std::sync::Mutex::new((
                    std::time::Instant::now() - std::time::Duration::from_secs(1),
                    -1.0f32,
                    String::new(),
                ));
                move |progress: f32, status: &str| {
                    {
                        let mut last = gate.lock().unwrap_or_else(|e| e.into_inner());
                        let phase_changed = last.2 != status;
                        let moved = (progress - last.1).abs() >= 0.01
                            && last.0.elapsed() >= std::time::Duration::from_millis(100);
                        if !phase_changed && !moved && progress < 1.0 {
                            return;
                        }
                        last.0 = std::time::Instant::now();
                        last.1 = progress;
                        last.2.clear();
                        last.2.push_str(status);
                    }
                    let (id, status) = (id.clone(), status.to_owned());
                    let _ = thread.queue(move |mut models| {
                        if let Some(download) = models.as_mut().rust_mut().downloads.get_mut(&id) {
                            download.progress = progress;
                            download.status = status;
                            models.publish_state();
                        }
                    });
                }
            };
            let result = match model {
                Some(model) => {
                    local_asr::download_model(&dir, model, Arc::clone(&cancel), on_progress)
                        .map_err(|e| match e {
                            AsrError::Network(_) => {
                                "Download failed. Check your connection and try again.".into()
                            }
                            e => e.to_string(),
                        })
                }
                None => cleanup::ensure_downloaded_with_progress(
                    &dir,
                    Arc::clone(&cancel),
                    move |progress| on_progress(progress, "Downloading"),
                )
                .map(drop)
                .map_err(|_| "Download failed. Check your connection and try again.".into()),
            };
            let cancel_requested = cancel.load(Ordering::Relaxed);
            let cancelled = result.is_err() && cancel_requested;
            let _ = thread.queue(move |models| {
                models.finish_download(
                    &id,
                    if cancelled { None } else { Some(result) },
                    cancel_requested,
                );
            });
        });
    }

    /// `result` is `None` if the user cancelled.
    fn finish_download(
        mut self: Pin<&mut Self>,
        id: &str,
        result: Option<Result<(), String>>,
        cancel_requested: bool,
    ) {
        self.as_mut().rust_mut().downloads.remove(id);
        let model = TranscriptionModelId::from_id(id);
        let wants_select = model.is_some() && self.select_when_ready == model;
        if wants_select {
            self.as_mut().rust_mut().select_when_ready = None;
        }
        let select = wants_select && !cancel_requested;
        match result {
            Some(Ok(())) => self.as_mut().update_config(|cfg| match model {
                Some(model) => use_downloaded(cfg, model, select),
                None => {
                    if !cancel_requested {
                        cfg.cleanup_enabled = true;
                    }
                }
            }),
            Some(Err(error)) => {
                config::log_line(&format!("downloading {id}: {error}"));
                self.as_mut().rust_mut().errors.insert(id.to_owned(), error);
            }
            None => {}
        }
        self.publish_state();
    }

    fn cancel(mut self: Pin<&mut Self>, id: &QString) {
        let id_str = id.to_string();
        if TranscriptionModelId::from_id(&id_str).is_some()
            && self.select_when_ready == TranscriptionModelId::from_id(&id_str)
        {
            self.as_mut().rust_mut().select_when_ready = None;
        }
        if let Some(download) = self.downloads.get(&id_str) {
            download.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn remove(mut self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        let Ok(dir) = config::data_dir() else {
            return;
        };
        let model = TranscriptionModelId::from_id(&id);
        // First, so that the daemon stops using the files before they are gone.
        self.as_mut().update_config(|cfg| match model {
            Some(model) => forget_model(cfg, model),
            None => cfg.cleanup_enabled = false,
        });
        let thread = self.qt_thread();
        super::runtime().spawn_blocking(move || {
            let result = match model {
                Some(model) => local_asr::delete_model(&dir, model),
                None => cleanup::delete(&dir),
            };
            let _ = thread.queue(move |mut models| {
                let errors = &mut models.as_mut().rust_mut().errors;
                match result {
                    Ok(()) => errors.remove(&id),
                    Err(e) => errors.insert(id, format!("Couldn't delete the model: {e}")),
                };
                models.publish_state();
            });
        });
    }

    fn save_fallback(self: Pin<&mut Self>, id: &QString) {
        let model = TranscriptionModelId::from_id(&id.to_string()).filter(|m| m.is_on_device());
        self.update_config(|cfg| {
            cfg.offline_fallback_enabled = model.is_some();
            if model.is_some() {
                cfg.fallback_model = model;
            }
        });
    }

    fn save_cleanup(self: Pin<&mut Self>, enabled: bool) {
        if enabled && !is_installed(CLEANUP) {
            self.download(&QString::from(CLEANUP));
        } else {
            self.update_config(|cfg| cfg.cleanup_enabled = enabled);
        }
    }

    fn open_folder(&self, id: &QString) {
        let model = TranscriptionModelId::from_id(&id.to_string());
        if let (Ok(dir), Some(model)) = (config::data_dir(), model) {
            desktop::open_url(&local_asr::model_dir(&dir, model).to_string_lossy());
        }
    }

    fn open_url(&self, url: &QString) {
        desktop::open_url(&url.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use TranscriptionModelId::{Cloud, CohereTranscribe2Nano, ParakeetV2, ParakeetV3};

    #[test]
    fn catalog_lists_every_model_with_one_recommendation() {
        let catalog: Vec<serde_json::Value> = serde_json::from_str(&catalog_json()).unwrap();
        let ids: Vec<_> = catalog.iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(
            ids,
            ["parakeet-ultra", "cohere-transcribe-2-nano", "parakeet-v3", "parakeet-v2"]
        );
        let recommended = catalog.iter().filter(|m| m["recommended"] == true);
        assert_eq!(recommended.count(), 1);
    }

    #[test]
    fn first_download_becomes_the_offline_fallback() {
        let mut cfg = LinuxConfig::default();
        use_downloaded(&mut cfg, ParakeetV3, false);
        assert_eq!((cfg.transcription_model, cfg.fallback_model), (Cloud, Some(ParakeetV3)));
        // Later ones don't replace it.
        use_downloaded(&mut cfg, ParakeetV2, true);
        assert_eq!(
            (cfg.transcription_model, cfg.fallback_model),
            (ParakeetV2, Some(ParakeetV3))
        );

        let mut off = LinuxConfig {
            offline_fallback_enabled: false,
            ..LinuxConfig::default()
        };
        use_downloaded(&mut off, ParakeetV3, false);
        assert_eq!(off.fallback_model, None);
    }

    #[test]
    fn deleting_a_model_stops_using_it() {
        let mut cfg = LinuxConfig {
            transcription_model: ParakeetV3,
            fallback_model: Some(ParakeetV3),
            ..LinuxConfig::default()
        };
        forget_model(&mut cfg, CohereTranscribe2Nano);
        assert_eq!(cfg.transcription_model, ParakeetV3);
        forget_model(&mut cfg, ParakeetV3);
        assert_eq!((cfg.transcription_model, cfg.fallback_model), (Cloud, None));
    }
}
