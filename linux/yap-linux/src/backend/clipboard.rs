//! Wayland clipboard lease via `ext-data-control`.
//!
//! Saves the current clipboard, places the dictated text on it marked with Klipper's
//! `x-kde-passwordManagerHint=secret` (so clipboard history isn't polluted), waits for the
//! focused app to fetch it after `Ctrl+V`, and restores the original clipboard contents.
//! Reporting whether any app fetched the text also tells us if a text field was focused.

use std::{
    collections::HashMap,
    io::{ErrorKind, Read, Write},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use serde_json::json;
use smithay_client_toolkit::reexports::{
    client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
        backend::ObjectId,
        event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_registry,
            wl_seat::{self, WlSeat},
        },
    },
    protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
        ext_data_control_manager_v1::{self, ExtDataControlManagerV1},
        ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
        ext_data_control_source_v1::{self, ExtDataControlSourceV1},
    },
};

use crate::telemetry::{self, Fault};

const SECRET_HINT: &str = "x-kde-passwordManagerHint";
const TEXT_TYPES: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain",
    "UTF8_STRING",
    "STRING",
    "TEXT",
];
const SAVE_WAIT: Duration = Duration::from_millis(500);
const SETTLE: Duration = Duration::from_millis(40);
const PASTE_WAIT: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_millis(250);

type Contents = Arc<Vec<(String, Vec<u8>)>>;

/// What the last lease put back, so the next one needn't read it all back over Wayland.
/// Cleared once that clipboard is replaced, since it can hold a large image.
static RESTORED: Mutex<Option<Contents>> = Mutex::new(None);

/// Drops `contents`, including the copy kept in [`RESTORED`].
fn forget(contents: Contents) {
    let mut restored = RESTORED.lock().unwrap();
    if restored.as_ref().is_some_and(|c| Arc::ptr_eq(c, &contents)) {
        *restored = None;
    }
}

/// Text temporarily lent to the clipboard for a single paste.
pub struct Lease {
    queue: EventQueue<State>,
    state: State,
    lent: ExtDataControlSourceV1,
    saved: Option<Contents>,
}

/// Saves the clipboard and places `text` on it ready for `Ctrl+V`.
pub fn lend(text: &str) -> Result<Lease> {
    telemetry::check(Fault::ClipboardBusy)?;
    let conn = Connection::connect_to_env().context("connecting to Wayland")?;
    let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
    let qh = queue.handle();
    let manager: ExtDataControlManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .context("compositor does not support ext-data-control")?;
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).context("no wl_seat")?;
    let device = manager.get_data_device(&seat, &qh, ());
    let mut state = State {
        manager,
        device,
        selection: None,
        sources: HashMap::new(),
        fetched: None,
        first_fetched: None,
        finished: false,
    };
    queue.roundtrip(&mut state)?;

    let saved = state.selection.take().map(|offer| {
        let types = worth_saving(
            offer
                .data::<Mutex<Vec<String>>>()
                .map(|t| t.lock().unwrap().clone())
                .unwrap_or_default(),
        );
        let ours = RESTORED
            .lock()
            .unwrap()
            .clone()
            .filter(|c| c.iter().map(|(t, _)| t).eq(types.iter()));
        let contents = ours.unwrap_or_else(|| save(&conn, &offer, types));
        offer.destroy();
        contents
    });
    let saved = saved.filter(|c| !c.is_empty());

    let mut contents: Vec<(String, Vec<u8>)> = TEXT_TYPES
        .iter()
        .map(|t| (t.to_string(), text.as_bytes().to_vec()))
        .collect();
    contents.push((SECRET_HINT.into(), b"secret".to_vec()));
    let lent = state.offer(&qh, Arc::new(contents));
    dispatch_for(&mut queue, &mut state, SETTLE)?;
    state.fetched = None;
    state.first_fetched = None;
    Ok(Lease {
        queue,
        state,
        lent,
        saved,
    })
}

impl Lease {
    /// Tells a test when the text was fetched, and what happens to the old clipboard. It isn't put
    /// back if something else was copied in the meantime.
    fn report(&self, restored: bool) {
        if let Some(first) = self.state.first_fetched {
            telemetry::note_landed(first);
        }
        telemetry::event("clipboard_restored", || {
            let saved = self.saved.as_deref().map_or(&[][..], Vec::as_slice);
            json!({
                "restored": restored,
                "preserved_bytes": saved.iter().map(|(_, data)| data.len()).sum::<usize>(),
                "preserved_types": saved.len(),
                "retries": 0,
            })
        });
    }

    /// Waits for an app to fetch the text after `Ctrl+V`, then restores the old clipboard.
    /// Returns `true` if any app fetched the text.
    pub fn give_back(mut self) -> bool {
        let start = Instant::now();
        loop {
            // Cancelled sources are removed, so a missing one means something else was copied.
            if !self.state.sources.contains_key(&self.lent.id()) || self.state.finished {
                self.report(false);
                return self.state.fetched.is_some();
            }
            let waited = match self.state.fetched {
                Some(last) => last.elapsed() >= QUIET,
                None => start.elapsed() >= PASTE_WAIT,
            };
            if waited
                || dispatch_for(&mut self.queue, &mut self.state, Duration::from_millis(20)).is_err()
            {
                break;
            }
        }
        let pasted = self.state.fetched.is_some();
        self.report(true);
        let qh = self.queue.handle();
        *RESTORED.lock().unwrap() = self.saved.clone();
        match self.saved.take() {
            Some(contents) => {
                self.state.offer(&qh, contents);
            }
            None => self.state.device.set_selection(None),
        }
        std::thread::spawn(move || {
            let Self {
                mut queue,
                mut state,
                ..
            } = self;
            while !state.sources.is_empty() && !state.finished {
                if queue.blocking_dispatch(&mut state).is_err() {
                    break;
                }
            }
            // Nothing serves these any more if the compositor went away.
            state.sources.into_values().for_each(forget);
            // glibc keeps freed blocks under 32 MB, which is most screenshots.
            #[cfg(target_env = "gnu")]
            unsafe {
                libc::malloc_trim(0);
            }
        });
        pasted
    }
}

struct State {
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    selection: Option<ExtDataControlOfferV1>,
    /// Sources still offered to the compositor. Cancelled ones are removed to free their data.
    sources: HashMap<ObjectId, Contents>,
    fetched: Option<Instant>,
    first_fetched: Option<Instant>,
    finished: bool,
}

impl State {
    fn offer(&mut self, qh: &QueueHandle<Self>, contents: Contents) -> ExtDataControlSourceV1 {
        let source = self.manager.create_data_source(qh, ());
        for (mime, _) in contents.iter() {
            source.offer(mime.clone());
        }
        self.device.set_selection(Some(&source));
        self.sources.insert(source.id(), contents);
        source
    }
}

fn worth_saving(mut types: Vec<String>) -> Vec<String> {
    let has_png = types.iter().any(|t| t == "image/png");
    let mut seen = std::collections::HashSet::new();
    types.retain(|t| {
        (!has_png || t == "image/png" || !t.starts_with("image/")) && seen.insert(t.clone())
    });
    types
}

fn save(conn: &Connection, offer: &ExtDataControlOfferV1, types: Vec<String>) -> Contents {
    let mut pending = Vec::new();
    for mime in types {
        let Ok((reader, writer)) = std::io::pipe() else {
            continue;
        };
        offer.receive(mime.clone(), writer.as_fd());
        drop(writer);
        let fd = reader.as_raw_fd();
        unsafe {
            libc::fcntl(
                fd,
                libc::F_SETFL,
                libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK,
            );
        }
        pending.push((mime, reader, Vec::new()));
    }
    let _ = conn.flush();

    let deadline = Instant::now() + SAVE_WAIT;
    let mut saved = Vec::new();
    while !pending.is_empty() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let late: Vec<&str> = pending.iter().map(|(mime, _, _)| mime.as_str()).collect();
            crate::config::log_line(&format!(
                "couldn't save clipboard types in time: {}",
                late.join(", ")
            ));
            break;
        }
        let mut fds: Vec<libc::pollfd> = pending
            .iter()
            .map(|(_, r, _)| libc::pollfd {
                fd: r.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, left.as_millis() as i32) }
            < 0
        {
            break;
        }
        let mut i = 0;
        for fd in fds {
            let (_, reader, data) = &mut pending[i];
            let mut done = false;
            if fd.revents != 0 {
                let mut chunk = [0; 65536];
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) => {
                            done = true;
                            break;
                        }
                        Ok(n) => data.extend_from_slice(&chunk[..n]),
                        Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                        Err(e) if e.kind() == ErrorKind::Interrupted => {}
                        Err(_) => {
                            done = true;
                            break;
                        }
                    }
                }
            }
            if done {
                let (mime, _, data) = pending.remove(i);
                saved.push((mime, data));
            } else {
                i += 1;
            }
        }
    }
    Arc::new(saved)
}

/// Dispatches Wayland events for up to `timeout`.
pub fn dispatch_for<S>(queue: &mut EventQueue<S>, state: &mut S, timeout: Duration) -> Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        queue.dispatch_pending(state)?;
        queue.flush()?;
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let mut fd = libc::pollfd {
            fd: guard.connection_fd().as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, left.as_millis().max(1) as i32) } > 0 {
            guard.read()?;
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: wl_seat::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &ExtDataControlManagerV1,
        _: ext_data_control_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::Selection { id } => {
                if let Some(old) = std::mem::replace(&mut state.selection, id) {
                    old.destroy();
                }
            }
            ext_data_control_device_v1::Event::PrimarySelection { id: Some(offer) } => {
                offer.destroy();
            }
            ext_data_control_device_v1::Event::Finished => state.finished = true,
            _ => {}
        }
    }

    event_created_child!(State, ExtDataControlDeviceV1, [
        ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, Mutex::new(Vec::new())),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, Mutex<Vec<String>>> for State {
    fn event(
        _: &mut Self,
        _: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        types: &Mutex<Vec<String>>,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event {
            types.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                let Some(contents) = state.sources.get(&source.id()) else {
                    return;
                };
                if mime_type != SECRET_HINT {
                    let now = Instant::now();
                    state.fetched = Some(now);
                    state.first_fetched.get_or_insert(now);
                }
                let data = contents.clone();
                std::thread::spawn(move || write_type(fd, &data, &mime_type));
            }
            ext_data_control_source_v1::Event::Cancelled => {
                if let Some(contents) = state.sources.remove(&source.id()) {
                    forget(contents);
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

fn write_type(fd: OwnedFd, contents: &[(String, Vec<u8>)], mime: &str) {
    if let Some((_, data)) = contents.iter().find(|(m, _)| m == mime) {
        let _ = std::fs::File::from(fd).write_all(data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    #[test]
    fn forgetting_the_restored_clipboard_frees_it() {
        let image = || Arc::new(vec![("image/png".to_string(), vec![0u8; 1 << 20])]);
        let restored: Contents = image();
        let freed = Arc::downgrade(&restored);
        *RESTORED.lock().unwrap() = Some(restored.clone());

        // An equal but separate clipboard, such as the lent text, leaves it alone.
        forget(image());
        assert!(RESTORED.lock().unwrap().is_some());

        forget(restored);
        assert!(RESTORED.lock().unwrap().is_none());
        assert!(freed.upgrade().is_none());
    }

    #[test]
    fn keeps_only_png_of_an_image() {
        let offered = types(&[
            "application/x-kde-suggestedfilename",
            "image/png",
            "application/x-qt-image",
            "image/bmp",
            "image/heic",
            "image/jpeg",
        ]);
        assert_eq!(
            worth_saving(offered),
            types(&[
                "application/x-kde-suggestedfilename",
                "image/png",
                "application/x-qt-image",
            ])
        );
    }

    #[test]
    fn keeps_other_image_formats_without_png() {
        assert_eq!(
            worth_saving(types(&["image/jpeg", "image/webp"])),
            types(&["image/jpeg", "image/webp"])
        );
    }

    #[test]
    fn asks_for_each_type_once() {
        let offered = types(&[
            "text/plain",
            "text/plain",
            "text/plain;charset=utf-8",
            "TEXT",
            "STRING",
            "UTF8_STRING",
        ]);
        assert_eq!(
            worth_saving(offered),
            types(&[
                "text/plain",
                "text/plain;charset=utf-8",
                "TEXT",
                "STRING",
                "UTF8_STRING",
            ])
        );
    }
}
