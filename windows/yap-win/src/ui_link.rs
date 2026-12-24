//! Decides how a click that opens a companion window reaches `YapUI.exe`.
//!
//! `YapUI.exe` exits when its last window closes, so a click can land while it is starting,
//! running or halfway out. The rules live here, free of Win32 calls, so they can be tested on
//! any platform.

use std::time::{Duration, Instant};

/// A launched `YapUI.exe` that is still alive but hasn't connected after this long is stuck.
/// Generous because the first WinUI 3 start after boot can take several seconds, and replacing
/// a slow but healthy process would throw its progress away.
const STUCK_LAUNCH: Duration = Duration::from_secs(10);

/// A navigate sent this shortly before the pipe closed went to a process that was already
/// exiting, so nobody saw a window. Too short for a person to close one that did appear.
const LOST_NAVIGATE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAction {
    /// Sent to the running companion.
    Sent,
    /// The companion is starting. It gets the target as soon as it connects.
    Queued,
    /// The caller must start a new companion on this target.
    Launch,
}

#[derive(Debug)]
pub struct UiLink<T> {
    connected: bool,
    launched_at: Option<Instant>,
    queued: Option<T>,
    last_sent: Option<(T, Instant)>,
}

impl<T> Default for UiLink<T> {
    fn default() -> Self {
        Self {
            connected: false,
            launched_at: None,
            queued: None,
            last_sent: None,
        }
    }
}

impl<T: Copy> UiLink<T> {
    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// Routes one open request. `process_alive` says whether the last launched process still
    /// runs. `send` delivers the target over the pipe and returns `false` if nobody listens.
    pub fn open(
        &mut self,
        target: T,
        now: Instant,
        process_alive: bool,
        send: impl FnOnce() -> bool,
    ) -> OpenAction {
        if self.connected {
            if send() {
                self.last_sent = Some((target, now));
                return OpenAction::Sent;
            }
            // The pipe task dropped its receiver and is about to report the disconnect.
            self.connected = false;
        }
        if let Some(at) = self.launched_at {
            if process_alive && now.duration_since(at) < STUCK_LAUNCH {
                self.queued = Some(target);
                return OpenAction::Queued;
            }
        }
        self.launched_at = Some(now);
        self.queued = None;
        self.last_sent = None;
        OpenAction::Launch
    }

    /// The process requested by [`OpenAction::Launch`] couldn't be started.
    pub fn launch_failed(&mut self) {
        self.launched_at = None;
    }

    /// Returns the target clicked while the companion was starting, if any.
    pub fn on_connect(&mut self) -> Option<T> {
        self.connected = true;
        self.launched_at = None;
        self.last_sent = None;
        self.queued.take()
    }

    /// Returns a target that was sent to a process already on its way out and must be reopened.
    pub fn on_disconnect(&mut self, now: Instant) -> Option<T> {
        self.connected = false;
        self.last_sent
            .take()
            .filter(|(_, at)| now.duration_since(*at) < LOST_NAVIGATE)
            .map(|(target, _)| target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn never() -> bool {
        panic!("nothing may be sent while disconnected")
    }

    #[test]
    fn clicks_while_starting_queue_the_latest_target() {
        let t = Instant::now();
        let mut link = UiLink::default();
        assert_eq!(link.open("history", t, false, never), OpenAction::Launch);
        assert_eq!(link.open("about", t + ms(100), true, never), OpenAction::Queued);
        assert_eq!(link.open("settings", t + ms(200), true, never), OpenAction::Queued);
        assert_eq!(link.on_connect(), Some("settings"));
        assert!(link.is_connected());
        assert_eq!(link.open("about", t + ms(900), false, || true), OpenAction::Sent);
    }

    #[test]
    fn crashed_or_stuck_launch_is_replaced() {
        let t = Instant::now();
        let mut link = UiLink::default();
        assert_eq!(link.open("history", t, false, never), OpenAction::Launch);
        // Crashed: replaced at once.
        assert_eq!(link.open("history", t + ms(50), false, never), OpenAction::Launch);
        // Slow but alive: left alone, then replaced once it counts as stuck.
        assert_eq!(link.open("about", t + ms(5_000), true, never), OpenAction::Queued);
        assert_eq!(link.open("history", t + ms(10_050), true, never), OpenAction::Launch);
        // The queued target belonged to the replaced process.
        assert_eq!(link.on_connect(), None);
    }

    #[test]
    fn failed_launch_does_not_block_the_next_click() {
        let t = Instant::now();
        let mut link = UiLink::default();
        assert_eq!(link.open("history", t, false, never), OpenAction::Launch);
        link.launch_failed();
        assert_eq!(link.open("history", t, true, never), OpenAction::Launch);
    }

    #[test]
    fn click_during_exit_is_never_dropped() {
        let t = Instant::now();

        // The receiver is already gone: launch right away, and the late disconnect report
        // neither reopens a second time nor forgets the launch in progress.
        let mut link = UiLink::default();
        link.on_connect();
        assert_eq!(link.open("history", t, false, || false), OpenAction::Launch);
        assert_eq!(link.on_disconnect(t + ms(5)), None);
        assert_eq!(link.open("history", t + ms(10), true, never), OpenAction::Queued);

        // The pipe took the message, but the process was exiting: reopen on disconnect.
        let mut link = UiLink::default();
        link.on_connect();
        assert_eq!(link.open("settings", t, false, || true), OpenAction::Sent);
        assert_eq!(link.on_disconnect(t + ms(60)), Some("settings"));
        assert_eq!(link.on_disconnect(t + ms(61)), None);
    }

    #[test]
    fn closing_a_window_normally_does_not_reopen_it() {
        let t = Instant::now();
        let mut link = UiLink::default();
        link.on_connect();
        assert_eq!(link.on_disconnect(t), None);

        link.on_connect();
        assert_eq!(link.open("history", t, false, || true), OpenAction::Sent);
        assert_eq!(link.on_disconnect(t + ms(2_000)), None);
        assert!(!link.is_connected());
    }
}
