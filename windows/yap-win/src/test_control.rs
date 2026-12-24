#![cfg(windows)]

//! Lets the tests in `testing/` drive a running test instance: one JSON command per connection on a
//! named pipe, answered with one JSON line. `yap.exe --test-cmd <json>` is a client for it.
//!
//! The server only starts if [`paths::instance`] names a control pipe, which takes a test
//! environment variable. `app_state/test_commands.rs` carries the commands out.

use std::ffi::c_void;
use std::io::{BufRead, BufReader, Write};
use std::mem::size_of;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use windows::Win32::Foundation::{CloseHandle, BOOL, FILETIME, HANDLE};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessHandleCount, GetProcessTimes,
};

use crate::app_state::{AppDispatcher, AppMsg};
use crate::paths;

/// Longest wait for the UI thread to carry a command out.
const REPLY_TIMEOUT: Duration = Duration::from_secs(20);
/// How long `--test-cmd` waits for the instance to start listening.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

pub struct TestRequest {
    pub command: Value,
    pub reply: oneshot::Sender<Value>,
}

pub fn failure(message: impl std::fmt::Display) -> Value {
    json!({ "ok": false, "error": message.to_string() })
}

/// Starts listening if a control pipe is configured.
pub fn start(rt: &Runtime, dispatcher: AppDispatcher) {
    let Some(pipe) = paths::instance().control_pipe.clone() else {
        return;
    };
    crate::yap_log!("test control: listening on {pipe}");
    rt.spawn(async move {
        let mut first = true;
        loop {
            let created = ServerOptions::new().first_pipe_instance(first).create(&pipe);
            let server = match created {
                Ok(server) => server,
                Err(err) => {
                    crate::yap_log!("test control: couldn't create the pipe: {err}");
                    tokio::time::sleep(Duration::from_millis(500)).await;
                    continue;
                }
            };
            first = false;
            if server.connect().await.is_ok() {
                // Served apart, so the next client finds a listening pipe right away.
                tokio::spawn(serve(server, dispatcher.clone()));
            }
        }
    });
}

async fn serve(pipe: NamedPipeServer, dispatcher: AppDispatcher) {
    let mut pipe = tokio::io::BufReader::new(pipe);
    let mut line = String::new();
    if !matches!(pipe.read_line(&mut line).await, Ok(n) if n > 0) {
        return;
    }
    let reply = match serde_json::from_str(line.trim()) {
        Ok(command) => {
            let (reply, answer) = oneshot::channel();
            dispatcher.send(AppMsg::Test(TestRequest { command, reply }));
            match tokio::time::timeout(REPLY_TIMEOUT, answer).await {
                Ok(Ok(value)) => value,
                _ => failure("the app didn't answer"),
            }
        }
        Err(err) => failure(format!("invalid JSON: {err}")),
    };
    let sent = pipe.write_all(format!("{reply}\n").as_bytes()).await;
    if sent.is_ok() {
        // Closing the pipe discards what the client hasn't read yet, so let it hang up first.
        line.clear();
        let _ = tokio::time::timeout(Duration::from_secs(2), pipe.read_line(&mut line)).await;
    }
}

/// Runs `yap.exe --test-cmd <json>` and returns its exit code.
pub fn run_client(command: Option<&str>) -> i32 {
    let reply = match (command, &paths::instance().control_pipe) {
        (None, _) => failure("usage: yap.exe --test-cmd <json>"),
        (_, None) => failure("set YAP_PIPE_NAME or YAP_TEST_CONTROL_PIPE to the instance's value"),
        (Some(command), Some(pipe)) => request(pipe, command).unwrap_or_else(failure),
    };
    println!("{reply}");
    i32::from(reply["ok"] != true)
}

fn request(pipe: &str, command: &str) -> Result<Value, String> {
    // Reformatted, because the server reads a single line.
    let command: Value =
        serde_json::from_str(command).map_err(|err| format!("invalid JSON: {err}"))?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    let mut stream = loop {
        let opened = std::fs::OpenOptions::new().read(true).write(true).open(pipe);
        match opened {
            Ok(stream) => break stream,
            Err(err) if Instant::now() >= deadline => return Err(format!("{pipe}: {err}")),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    stream
        .write_all(format!("{command}\n").as_bytes())
        .map_err(|err| err.to_string())?;
    let mut line = String::new();
    BufReader::new(&stream)
        .read_line(&mut line)
        .map_err(|err| err.to_string())?;
    serde_json::from_str(&line).map_err(|err| format!("bad reply: {err}"))
}

// Declared here because the `windows` features for these two APIs aren't enabled, and only tests
// need them.

#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

#[repr(C)]
#[derive(Default)]
struct ThreadEntry32 {
    dw_size: u32,
    cnt_usage: u32,
    thread_id: u32,
    owner_process_id: u32,
    base_priority: i32,
    delta_priority: i32,
    flags: u32,
}

const TH32CS_SNAPTHREAD: u32 = 0x4;

#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(
        process: *mut c_void,
        counters: *mut ProcessMemoryCounters,
        size: u32,
    ) -> BOOL;
    fn CreateToolhelp32Snapshot(flags: u32, process_id: u32) -> *mut c_void;
    fn Thread32First(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> BOOL;
    fn Thread32Next(snapshot: *mut c_void, entry: *mut ThreadEntry32) -> BOOL;
}

/// Working set of this process.
pub fn rss_kb() -> Option<u64> {
    let size = size_of::<ProcessMemoryCounters>() as u32;
    let mut counters = ProcessMemoryCounters {
        cb: size,
        ..Default::default()
    };
    // SAFETY: `counters` matches PROCESS_MEMORY_COUNTERS and `size` is its length.
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess().0, &mut counters, size) }
        .as_bool()
        .then_some(counters.working_set_size as u64 / 1024)
}

pub fn handle_count() -> Option<u32> {
    let mut count = 0;
    unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) }
        .ok()
        .map(|()| count)
}

pub fn thread_count() -> Option<usize> {
    let mut entry = ThreadEntry32 {
        dw_size: size_of::<ThreadEntry32>() as u32,
        ..Default::default()
    };
    // SAFETY: `entry` matches THREADENTRY32, and the snapshot is closed exactly once.
    unsafe {
        let pid = GetCurrentProcessId();
        let snapshot = HANDLE(CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0));
        if snapshot.is_invalid() {
            return None;
        }
        let mut count = 0;
        let mut more = Thread32First(snapshot.0, &mut entry).as_bool();
        while more {
            count += usize::from(entry.owner_process_id == pid);
            more = Thread32Next(snapshot.0, &mut entry).as_bool();
        }
        let _ = CloseHandle(snapshot);
        Some(count)
    }
}

/// Time since Windows created this process, so it includes loading the executable.
pub fn process_age() -> Option<Duration> {
    /// Between 1601, where FILETIME starts, and 1970.
    const UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) }
        .ok()?;
    let FILETIME {
        dwLowDateTime: low,
        dwHighDateTime: high,
    } = created;
    let created = (u64::from(high) << 32 | u64::from(low)).checked_sub(UNIX_EPOCH_100NS)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
    now.checked_sub(Duration::from_nanos(created * 100))
}
