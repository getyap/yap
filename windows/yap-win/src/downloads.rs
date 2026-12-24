//! Progress of the opt-in model downloads, and which model transcribes a finished recording.
//!
//! Free of Win32 calls, so the rules can be tested on any platform.

#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use yap_core::local_asr::TranscriptionModelId;

/// Shortest time between two progress updates of one download.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
/// Smallest progress worth an update. Each one resends the whole state to the companion.
const PROGRESS_STEP: f32 = 0.01;
/// After this long, any progress is worth an update, so slow downloads don't look stuck.
const SLOW_PROGRESS_INTERVAL: Duration = Duration::from_secs(1);

/// How a download ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    /// With a message for the user.
    Failed(String),
}

#[derive(Debug)]
struct Active {
    progress: f32,
    preparing: bool,
    cancel: Arc<AtomicBool>,
    select_when_ready: bool,
}

/// One thing that can be downloaded: the running download, or why the last action failed.
#[derive(Debug, Default)]
pub struct Download {
    active: Option<Active>,
    error: Option<String>,
}

impl Download {
    /// Returns the cancel flag for the new download, or `None` if one is already running.
    pub fn start(&mut self, select_when_ready: bool) -> Option<Arc<AtomicBool>> {
        if let Some(active) = &mut self.active {
            active.select_when_ready |= select_when_ready;
            return None;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.active = Some(Active {
            progress: 0.0,
            preparing: false,
            cancel: Arc::clone(&cancel),
            select_when_ready,
        });
        self.error = None;
        Some(cancel)
    }

    pub fn set_progress(&mut self, progress: f32, preparing: bool) {
        if let Some(active) = &mut self.active {
            active.progress = progress.clamp(0.0, 1.0);
            active.preparing = preparing;
        }
    }

    /// Asks the worker to stop. The download stays active until it reports back, because it still
    /// holds the files. Returns `false` if nothing was running.
    pub fn cancel(&self) -> bool {
        if let Some(active) = &self.active {
            active.cancel.store(true, Ordering::Relaxed);
        }
        self.active.is_some()
    }

    /// Ends the download. Returns `true` if it succeeded and should now be put to use, which a
    /// cancel that came too late to stop it still prevents.
    pub fn finish(&mut self, outcome: Outcome) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        let cancelled = active.cancel.load(Ordering::Relaxed);
        match outcome {
            Outcome::Done => active.select_when_ready && !cancelled,
            Outcome::Failed(message) if !cancelled => {
                self.error = Some(message);
                false
            }
            Outcome::Failed(_) | Outcome::Cancelled => false,
        }
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.error = error;
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    pub fn progress(&self) -> f32 {
        self.active.as_ref().map_or(0.0, |active| active.progress)
    }

    /// Status as sent to the companion.
    pub fn status(&self, installed: bool) -> &'static str {
        match &self.active {
            Some(active) if active.preparing => "preparing",
            Some(_) => "downloading",
            None if installed => "downloaded",
            None if self.error.is_some() => "failed",
            None => "not_downloaded",
        }
    }
}

/// Downloads of the transcription models.
#[derive(Debug, Default)]
pub struct ModelDownloads(HashMap<TranscriptionModelId, Download>);

impl ModelDownloads {
    pub fn get(&self, id: TranscriptionModelId) -> Option<&Download> {
        self.0.get(&id)
    }

    pub fn entry(&mut self, id: TranscriptionModelId) -> &mut Download {
        self.0.entry(id).or_default()
    }

    pub fn cancel_all(&self) {
        for download in self.0.values() {
            download.cancel();
        }
    }
}

/// Thins out progress reports. A new phase and completion always get through.
#[derive(Debug, Default)]
pub struct ProgressThrottle {
    last: Option<(Instant, f32, bool)>,
}

impl ProgressThrottle {
    pub fn allows(&mut self, now: Instant, progress: f32, preparing: bool) -> bool {
        let allowed = match self.last {
            None => true,
            Some((_, last, was_preparing)) if preparing != was_preparing || last > progress => true,
            Some((_, last, _)) if progress >= 1.0 => last < 1.0,
            Some((at, last, _)) => {
                let elapsed = now.duration_since(at);
                (elapsed >= PROGRESS_INTERVAL && progress - last >= PROGRESS_STEP)
                    || (elapsed >= SLOW_PROGRESS_INTERVAL && progress > last)
            }
        };
        if allowed {
            self.last = Some((now, progress, preparing));
        }
        allowed
    }
}

/// The model for a recording that began with `started`, if the settings now say `current`.
///
/// Switching to an on-device model takes effect at once, even mid-recording or before a retry.
/// Switching to the cloud doesn't: that audio was recorded on the promise that it stays on this
/// computer.
pub fn model_for_recording(
    started: TranscriptionModelId,
    current: TranscriptionModelId,
) -> TranscriptionModelId {
    if started.is_on_device() && !current.is_on_device() {
        started
    } else {
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use yap_core::local_asr::TranscriptionPlan;
    use TranscriptionModelId::{Cloud, CohereTranscribe2Nano, ParakeetV2, ParakeetV3};

    #[test]
    fn a_download_runs_through_its_states() {
        let mut d = Download::default();
        assert_eq!(d.status(false), "not_downloaded");
        assert!(d.start(false).is_some());
        assert_eq!(d.status(false), "downloading");
        assert!(d.start(true).is_none(), "only one at a time");
        d.set_progress(0.5, false);
        assert_eq!((d.status(false), d.progress()), ("downloading", 0.5));
        d.set_progress(0.95, true);
        assert_eq!(d.status(false), "preparing");
        assert!(d.finish(Outcome::Done), "the second click asked to select it");
        assert_eq!((d.status(true), d.progress()), ("downloaded", 0.0));
    }

    #[test]
    fn cancelling_is_not_a_failure() {
        for outcome in [
            Outcome::Cancelled,
            Outcome::Failed("cleanup download cancelled".into()),
        ] {
            let mut d = Download::default();
            assert!(!d.cancel(), "nothing to cancel");
            let flag = d.start(true).unwrap();
            assert!(d.cancel());
            assert!(flag.load(Ordering::Relaxed));
            assert!(!d.finish(outcome));
            assert_eq!((d.status(false), d.error()), ("not_downloaded", None));
            assert!(!d.start(true).unwrap().load(Ordering::Relaxed), "fresh flag");
        }
    }

    #[test]
    fn a_late_cancel_keeps_the_model_but_does_not_select_it() {
        let mut d = Download::default();
        d.start(true);
        d.cancel();
        assert!(!d.finish(Outcome::Done));
        assert_eq!(d.status(true), "downloaded");
    }

    #[test]
    fn a_failure_shows_until_the_next_try() {
        let mut d = Download::default();
        d.start(true);
        assert!(!d.finish(Outcome::Failed("No connection".into())));
        assert_eq!((d.status(false), d.error()), ("failed", Some("No connection")));
        // The files of an earlier download still work.
        assert_eq!(d.status(true), "downloaded");
        d.start(true);
        assert_eq!((d.status(false), d.error()), ("downloading", None));
    }

    #[test]
    fn shutdown_cancels_every_model_download() {
        let mut all = ModelDownloads::default();
        let a = all.entry(ParakeetV3).start(false).unwrap();
        let b = all.entry(ParakeetV2).start(false).unwrap();
        all.cancel_all();
        assert!(a.load(Ordering::Relaxed) && b.load(Ordering::Relaxed));
        assert!(all.get(CohereTranscribe2Nano).is_none());
    }

    #[test]
    fn progress_is_throttled_except_for_phases_and_completion() {
        let t = Instant::now();
        let ms = |n| t + Duration::from_millis(n);
        let mut throttle = ProgressThrottle::default();
        assert!(throttle.allows(t, 0.0, false));
        assert!(!throttle.allows(ms(50), 0.5, false), "too soon");
        assert!(!throttle.allows(ms(200), 0.005, false), "too little");
        assert!(throttle.allows(ms(1_000), 0.005, false), "slow download");
        assert!(!throttle.allows(ms(9_000), 0.005, false), "no change");
        assert!(throttle.allows(ms(9_000), 0.5, false));
        assert!(throttle.allows(ms(9_001), 0.5, true), "new phase");
        assert!(throttle.allows(ms(9_002), 1.0, true), "done");
        assert!(!throttle.allows(ms(19_000), 1.0, true), "done is sent once");
    }

    #[test]
    fn audio_recorded_for_an_on_device_model_never_goes_to_the_cloud() {
        assert_eq!(model_for_recording(ParakeetV3, Cloud), ParakeetV3);
        assert_eq!(model_for_recording(Cloud, ParakeetV3), ParakeetV3);
        assert_eq!(model_for_recording(ParakeetV2, ParakeetV3), ParakeetV3);
        assert_eq!(model_for_recording(Cloud, Cloud), Cloud);

        // Deleting the model mid-recording resets the setting to the cloud, but not this recording.
        let model = model_for_recording(ParakeetV3, Cloud);
        let plan = TranscriptionPlan::resolve(model, true, Some(ParakeetV2), |id| id == ParakeetV2);
        assert!(!plan.uses_cloud());
        assert_eq!((plan.fallback, plan.missing_primary), (None, Some(ParakeetV3)));
    }
}
