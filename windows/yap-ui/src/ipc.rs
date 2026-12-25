//! Zero-dependency overlapped Win32 named-pipe JSON-lines client on a single background thread.

#![cfg(windows)]

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, HANDLE, HWND, LPARAM,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{
    CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::proto::{resolve_pipe_name, ClientMsg, ServerMessage, StateSnapshot};

pub const WM_IPC_EVENT: u32 = WM_APP + 0x51;

#[derive(Debug)]
pub enum IpcEvent {
    State(StateSnapshot),
    Navigate(String),
    Close,
    Disconnected,
}

struct Shared {
    inbox: Mutex<VecDeque<IpcEvent>>,
    outbox: Mutex<VecDeque<Vec<u8>>>,
    write_event: isize,
    stop_event: isize,
    notify_hwnd: Mutex<isize>,
}

impl Shared {
    fn push_event(&self, ev: IpcEvent) {
        if let Ok(mut q) = self.inbox.lock() {
            q.push_back(ev);
        }
        let hwnd = self.notify_hwnd.lock().map(|g| *g).unwrap_or(0);
        if hwnd != 0 {
            unsafe {
                let _ = PostMessageW(HWND(hwnd as *mut c_void), WM_IPC_EVENT, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub struct IpcClient {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl IpcClient {
    pub fn start() -> Self {
        let pipe_name = resolve_pipe_name(std::env::var("YAP_PIPE_NAME").ok().as_deref());
        let pipe_path = format!(r"\\.\pipe\{pipe_name}");
        let write_event = unsafe { CreateEventW(None, true, false, None).unwrap_or_default() };
        let stop_event = unsafe { CreateEventW(None, true, false, None).unwrap_or_default() };
        let shared = Arc::new(Shared {
            inbox: Mutex::new(VecDeque::new()),
            outbox: Mutex::new(VecDeque::new()),
            write_event: write_event.0 as isize,
            stop_event: stop_event.0 as isize,
            notify_hwnd: Mutex::new(0),
        });
        let worker_shared = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("yap-ui-ipc".into())
            .spawn(move || run_loop(&pipe_path, worker_shared))
            .ok();
        Self { shared, thread }
    }

    pub fn set_notify_hwnd(&self, hwnd: HWND) {
        if let Ok(mut g) = self.shared.notify_hwnd.lock() {
            *g = hwnd.0 as isize;
        }
    }

    pub fn drain_events(&self) -> Vec<IpcEvent> {
        let Ok(mut q) = self.shared.inbox.lock() else {
            return Vec::new();
        };
        q.drain(..).collect()
    }

    pub fn send(&self, msg: &ClientMsg<'_>) {
        let bytes = msg.to_json_line().into_bytes();
        if let Ok(mut q) = self.shared.outbox.lock() {
            q.push_back(bytes);
        }
        unsafe {
            let _ = SetEvent(HANDLE(self.shared.write_event as *mut c_void));
        }
    }
}

impl Drop for IpcClient {
    fn drop(&mut self) {
        unsafe {
            let _ = SetEvent(HANDLE(self.shared.stop_event as *mut c_void));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            if self.shared.write_event != 0 {
                let _ = CloseHandle(HANDLE(self.shared.write_event as *mut c_void));
            }
            if self.shared.stop_event != 0 {
                let _ = CloseHandle(HANDLE(self.shared.stop_event as *mut c_void));
            }
        }
    }
}

fn run_loop(pipe_path: &str, shared: Arc<Shared>) {
    let stop_event = HANDLE(shared.stop_event as *mut c_void);
    let write_event = HANDLE(shared.write_event as *mut c_void);
    let wide_path = HSTRING::from(pipe_path);

    loop {
        if wait_stop(stop_event, 0) {
            return;
        }
        // GENERIC_READ | GENERIC_WRITE = 0x8000_0000 | 0x4000_0000
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide_path.as_ptr()),
                0xC000_0000,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OVERLAPPED,
                None,
            )
        };
        let Ok(pipe) = handle else {
            if wait_stop(stop_event, 350) {
                return;
            }
            continue;
        };

        // Queue initial state request as soon as connected.
        if let Ok(mut out) = shared.outbox.lock() {
            out.push_front(ClientMsg::GetState.to_json_line().into_bytes());
        }
        unsafe {
            let _ = SetEvent(write_event);
        }

        let connected_ok = serve_connection(pipe, &shared, write_event, stop_event);
        unsafe {
            let _ = CloseHandle(pipe);
        }
        if connected_ok && !wait_stop(stop_event, 0) {
            shared.push_event(IpcEvent::Disconnected);
        }
        if wait_stop(stop_event, 700) {
            return;
        }
    }
}

fn serve_connection(
    pipe: HANDLE,
    shared: &Shared,
    write_event: HANDLE,
    stop_event: HANDLE,
) -> bool {
    let read_event = unsafe {
        match CreateEventW(None, true, false, None) {
            Ok(ev) => ev,
            Err(_) => return false,
        }
    };
    let mut read_buf = vec![0u8; 32 * 1024];
    let mut line_buf: Vec<u8> = Vec::with_capacity(4096);
    let mut ov_read = OVERLAPPED {
        hEvent: read_event,
        ..Default::default()
    };
    let mut read_pending = false;

    loop {
        if !read_pending {
            unsafe {
                let _ = ResetEvent(read_event);
                ov_read = OVERLAPPED {
                    hEvent: read_event,
                    ..Default::default()
                };
                let mut n = 0u32;
                match ReadFile(pipe, Some(&mut read_buf), Some(&mut n), Some(&mut ov_read)) {
                    Ok(()) => {
                        if n == 0 {
                            break;
                        }
                        feed_lines(&read_buf[..n as usize], &mut line_buf, shared);
                        continue;
                    }
                    Err(_) => {
                        let err = GetLastError();
                        if err == ERROR_IO_PENDING {
                            read_pending = true;
                        } else {
                            break;
                        }
                    }
                }
            }
        }

        // Flush any queued outbound writes before sleeping on handles.
        flush_outbox(pipe, shared, write_event, stop_event);

        let handles = [read_event, write_event, stop_event];
        let waited = unsafe { WaitForMultipleObjects(&handles, false, u32::MAX) };
        if waited == WAIT_OBJECT_0 {
            let mut n = 0u32;
            let ok = unsafe { GetOverlappedResult(pipe, &ov_read, &mut n, false) };
            read_pending = false;
            match ok {
                Ok(()) if n > 0 => feed_lines(&read_buf[..n as usize], &mut line_buf, shared),
                Ok(()) => break,
                Err(_) => {
                    let err = unsafe { GetLastError() };
                    if err == ERROR_BROKEN_PIPE {
                        break;
                    }
                    break;
                }
            }
        } else if waited.0 == WAIT_OBJECT_0.0 + 1 {
            flush_outbox(pipe, shared, write_event, stop_event);
        } else {
            // Stop event signaled (or wait error).
            break;
        }
    }

    if read_pending {
        unsafe {
            let _ = CancelIoEx(pipe, Some(&ov_read));
            let mut n = 0u32;
            let _ = GetOverlappedResult(pipe, &ov_read, &mut n, true);
        }
    }
    unsafe {
        let _ = CloseHandle(read_event);
    }
    true
}

fn flush_outbox(pipe: HANDLE, shared: &Shared, write_event: HANDLE, stop_event: HANDLE) {
    loop {
        let next = if let Ok(mut q) = shared.outbox.lock() {
            let item = q.pop_front();
            if q.is_empty() {
                unsafe {
                    let _ = ResetEvent(write_event);
                }
            }
            item
        } else {
            return;
        };
        let Some(bytes) = next else {
            return;
        };
        let ev = unsafe {
            match CreateEventW(None, true, false, None) {
                Ok(e) => e,
                Err(_) => return,
            }
        };
        let mut ov = OVERLAPPED {
            hEvent: ev,
            ..Default::default()
        };
        let mut written = 0u32;
        let res = unsafe { WriteFile(pipe, Some(&bytes), Some(&mut written), Some(&mut ov)) };
        if res.is_err() && unsafe { GetLastError() } == ERROR_IO_PENDING {
            let handles = [ev, stop_event];
            let waited = unsafe { WaitForMultipleObjects(&handles, false, 3000) };
            if waited != WAIT_OBJECT_0 {
                unsafe {
                    let _ = CancelIoEx(pipe, Some(&ov));
                    let _ = CloseHandle(ev);
                }
                return;
            }
            let mut n = 0u32;
            let _ = unsafe { GetOverlappedResult(pipe, &ov, &mut n, false) };
        }
        unsafe {
            let _ = CloseHandle(ev);
        }
    }
}

fn feed_lines(chunk: &[u8], line_buf: &mut Vec<u8>, shared: &Shared) {
    for &b in chunk {
        if b == b'\n' {
            if !line_buf.is_empty() {
                if let Ok(line) = std::str::from_utf8(line_buf) {
                    dispatch_json(line.trim(), shared);
                }
                line_buf.clear();
            }
        } else if b != b'\r' {
            line_buf.push(b);
        }
    }
}

fn dispatch_json(json: &str, shared: &Shared) {
    if json.is_empty() {
        return;
    }
    let Ok(msg) = serde_json::from_str::<ServerMessage>(json) else {
        return;
    };
    match msg.msg_type.as_deref() {
        Some("state") => shared.push_event(IpcEvent::State(msg.state)),
        Some("navigate") => {
            if let Some(target) = msg.target {
                shared.push_event(IpcEvent::Navigate(target));
            }
        }
        Some("close") => shared.push_event(IpcEvent::Close),
        _ => {}
    }
}

fn wait_stop(stop_event: HANDLE, timeout_ms: u32) -> bool {
    unsafe { WaitForMultipleObjects(&[stop_event], false, timeout_ms) == WAIT_OBJECT_0 }
}
