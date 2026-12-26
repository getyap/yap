#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, GlobalFree, SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT,
    RPC_E_CHANGED_MODE, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardOwner, IsClipboardFormatAvailable, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationTextPattern, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, TextUnit_Character, UIA_TextPatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW,
    GetForegroundWindow, GetWindowLongPtrW, IsWindow, MsgWaitForMultipleObjects, PeekMessageW,
    RegisterClassW, SetWindowLongPtrW, TranslateMessage, GWLP_USERDATA, HWND_MESSAGE, MSG,
    PM_REMOVE, QS_ALLINPUT, WM_DESTROYCLIPBOARD, WM_NCDESTROY, WM_RENDERALLFORMATS,
    WM_RENDERFORMAT, WNDCLASSW,
};

use crate::test_seams::{self, Fault};

// Standard Win32 clipboard format identifiers (defined here so we don't require Win32_System_Ole).
const CF_TEXT: u32 = 1;
const CF_TIFF: u32 = 6;
const CF_OEMTEXT: u32 = 7;
const CF_DIB: u32 = 8;
const CF_RIFF: u32 = 11;
const CF_WAVE: u32 = 12;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_LOCALE: u32 = 16;
const CF_DIBV5: u32 = 17;

/// Maximum per-format byte size snapshotted when preserving the user's clipboard (32 MiB).
const MAX_SNAPSHOT_FORMAT_BYTES: usize = 32 * 1024 * 1024;

const LEASE_WND_CLASS: PCWSTR = w!("YapClipboardLeaseWindow");
static LEASE_WND_CLASS_INIT: OnceLock<Result<(), String>> = OnceLock::new();
static PASTE_LOCK: Mutex<()> = Mutex::new(());

// Per-thread hidden HWND so WM_RENDERFORMAT always arrives on the pumping thread and
// GWLP_USERDATA always points to this thread's stack. Destroyed automatically on thread exit.
struct ThreadLeaseWindow(Option<HWND>);

impl Drop for ThreadLeaseWindow {
    fn drop(&mut self) {
        if let Some(hwnd) = self.0.take() {
            unsafe {
                if IsWindow(hwnd).as_bool() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }
}

thread_local! {
    static THREAD_LEASE_HWND: RefCell<ThreadLeaseWindow> =
        const { RefCell::new(ThreadLeaseWindow(None)) };
}

struct LeaseStateGuard(HWND);

impl Drop for LeaseStateGuard {
    fn drop(&mut self) {
        unsafe {
            SetWindowLongPtrW(self.0, GWLP_USERDATA, 0);
        }
    }
}

const VK_V: VIRTUAL_KEY = VIRTUAL_KEY(0x56);

const MODIFIER_POLL_VKS: [u16; 11] = [
    VK_CONTROL.0,
    VK_LCONTROL.0,
    VK_RCONTROL.0,
    VK_MENU.0,
    VK_LMENU.0,
    VK_RMENU.0,
    VK_SHIFT.0,
    VK_LSHIFT.0,
    VK_RSHIFT.0,
    VK_LWIN.0,
    VK_RWIN.0,
];

/// RAII guard that calls `CloseClipboard` on drop.
struct ClipboardGuard;

impl ClipboardGuard {
    fn open_with_retry(hwnd: HWND) -> Option<Self> {
        if test_seams::fault(Fault::ClipboardBusy) {
            return None;
        }
        for attempt in 0..12 {
            let ok = unsafe { OpenClipboard(hwnd).is_ok() };
            if ok {
                return Some(Self);
            }
            if attempt < 11 {
                thread::sleep(Duration::from_millis(10));
            }
        }
        None
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

/// RAII guard for per-thread COM initialization.
struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init_sta() -> Option<Self> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Some(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            // Already initialized (e.g. MTA) on this thread; UIA still works, do not uninitialize.
            Some(Self {
                should_uninit: false,
            })
        } else {
            None
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct SavedFormat {
    format: u32,
    bytes: Vec<u8>,
}

/// Per-paste delayed-rendering lease state attached to the temporary hidden message-only HWND.
struct LeaseState {
    utf16_bytes: Vec<u8>,
    fetched_at: Option<Instant>,
    lost_ownership: bool,
}

/// Pastes dictated text into the focused Windows app via delayed-rendering clipboard + `Ctrl+V`
/// while preserving the user's previous clipboard and hiding transient text from clipboard history.
pub struct ClipboardPaster;

impl ClipboardPaster {
    /// Pastes `text` into the currently focused application.
    /// Blocking call; intended to run on a background worker thread.
    /// Returns `true` if the focused app fetched the text, `false` otherwise (so the HUD shows Copy Offer).
    pub fn paste(text: &str, smart_context: bool) -> bool {
        // Concurrent Paste Last requests must not snapshot each other's transient text.
        let _paste = PASTE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        // 1. Wait up to 10s for physical modifier keys to be released so Ctrl+V isn't corrupted.
        if !wait_for_modifiers_released(Duration::from_secs(10)) {
            crate::yap_log!("paste: modifier keys still held after 10s, aborting");
            return false;
        }

        // Read the current caret because the user may have moved it during dictation.
        let (before, after) = if smart_context {
            read_cursor_context()
        } else {
            (None, None)
        };
        let text_to_paste =
            yap_core::text_context::format(text, before.as_deref(), after.as_deref());

        // The persistent message-only window owns and renders this paste on demand.
        let Some(hwnd) = acquire_lease_window() else {
            crate::yap_log!("paste: failed to create hidden clipboard lease window");
            return false;
        };

        let mut state = LeaseState {
            utf16_bytes: encode_utf16_nul_bytes(&text_to_paste),
            fetched_at: None,
            lost_ownership: false,
        };

        // Drain stale messages targeting this thread's cached HWND before binding stack state.
        unsafe {
            let mut stale = MSG::default();
            while PeekMessageW(&mut stale, hwnd, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&stale);
                DispatchMessageW(&stale);
            }
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &mut state as *mut LeaseState as isize,
            );
        }
        let _lease_guard = LeaseStateGuard(hwnd);

        let (saved, placed) = {
            let Some(_guard) = ClipboardGuard::open_with_retry(hwnd) else {
                crate::yap_log!("paste: OpenClipboard failed after retries");
                return false;
            };

            // Keep the clipboard open from snapshot through replacement so another owner
            // cannot change it between those operations.
            let saved = snapshot_open_clipboard();
            let placed = unsafe {
                if let Err(err) = EmptyClipboard() {
                    crate::yap_log!("paste: EmptyClipboard failed: {err}");
                    false
                } else {
                    // Passing NULL handle registers delayed rendering: Windows sends WM_RENDERFORMAT
                    // to `hwnd` at the exact moment the focused app fetches CF_UNICODETEXT.
                    // Note: Per Win32 docs, SetClipboardData(fmt, NULL) returns NULL on success,
                    // which windows-rs surfaces as Err with GetLastError() == ERROR_SUCCESS.
                    SetLastError(ERROR_SUCCESS);
                    let res = SetClipboardData(CF_UNICODETEXT, HANDLE::default());
                    let last_err = GetLastError();
                    let delayed_ok = res.is_ok()
                        || (last_err == ERROR_SUCCESS
                            && IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok());
                    if delayed_ok {
                        set_clipboard_exclusion_markers();
                    } else {
                        restore_open_clipboard(&saved);
                        crate::yap_log!(
                            "paste: delayed SetClipboardData failed (res={res:?}, last_err={last_err:?})"
                        );
                    }
                    delayed_ok
                }
            };
            (saved, placed)
        };

        if !placed {
            return false;
        }

        // CloseClipboard made the delayed format available. The reader will wake this window
        // with WM_RENDERFORMAT as soon as it handles Ctrl+V.
        let sent_events = send_ctrl_v();

        // Keep the lease alive for slow targets and readers requesting additional formats.
        let start = Instant::now();
        let max_wait = Duration::from_millis(650);
        let quiet_after_fetch = Duration::from_millis(180);

        if sent_events > 0 {
            loop {
                unsafe {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                if state.lost_ownership {
                    break;
                }
                let owner = unsafe { GetClipboardOwner() };
                if owner != Ok(hwnd) {
                    // Another application replaced the clipboard; stop waiting and leave it untouched.
                    state.lost_ownership = true;
                    break;
                }

                let remaining = if let Some(fetched_at) = state.fetched_at {
                    let elapsed = fetched_at.elapsed();
                    if elapsed >= quiet_after_fetch {
                        break;
                    }
                    quiet_after_fetch - elapsed
                } else {
                    let elapsed = start.elapsed();
                    if elapsed >= max_wait {
                        break;
                    }
                    max_wait - elapsed
                };

                let wait_ms = (remaining.as_millis() as u32).clamp(1, 15);
                unsafe {
                    let _ = MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
                }
            }
        }

        let fetched = state.fetched_at.is_some();
        if !state.lost_ownership && unsafe { GetClipboardOwner() == Ok(hwnd) } {
            let restored = restore_clipboard(hwnd, &saved);
            test_seams::emit(
                "clipboard_restored",
                || serde_json::json!({ "ok": restored, "formats": saved.len() }),
            );
        }

        // Detach stack-allocated LeaseState before releasing PASTE_LOCK; the thread-local HWND stays cached.
        drop(_lease_guard);

        crate::yap_log!(
            "paste: done (fetched={}, sent_events={sent_events}/4, elapsed_ms={}, fg_class={})",
            fetched,
            start.elapsed().as_millis(),
            foreground_window_class()
        );

        if let Some(fetched_at) = state.fetched_at {
            test_seams::paste_done(
                text,
                &text_to_paste,
                smart_context,
                before.as_deref(),
                after.as_deref(),
                fetched_at,
            );
        }
        fetched
    }

    /// Copies `text` directly to the system clipboard as `CF_UNICODETEXT`.
    pub fn copy_to_clipboard(text: &str) -> bool {
        let Some(_guard) = ClipboardGuard::open_with_retry(HWND::default()) else {
            return false;
        };
        unsafe {
            if EmptyClipboard().is_err() {
                return false;
            }
            let bytes = encode_utf16_nul_bytes(text);
            set_clipboard_bytes(CF_UNICODETEXT, &bytes)
        }
    }
}

// ---------------------------------------------------------------------------
// Modifier wait & SendInput(Ctrl+V)
// ---------------------------------------------------------------------------

fn wait_for_modifiers_released(timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let any_down = MODIFIER_POLL_VKS
            .iter()
            .any(|&vk| unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 });
        if !any_down {
            return true;
        }
        thread::sleep(Duration::from_millis(20));
    }
    false
}

fn make_key_input(vk: VIRTUAL_KEY, key_up: bool) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) as u16 };
    let flags = if key_up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_ctrl_v() -> u32 {
    if test_seams::fault(Fault::PasteUnavailable) {
        return 0;
    }
    let inputs = [
        make_key_input(VK_CONTROL, false),
        make_key_input(VK_V, false),
        make_key_input(VK_V, true),
        make_key_input(VK_CONTROL, true),
    ];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) }
}

fn foreground_window_class() -> String {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return "<none>".to_string();
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf) as usize;
        if len == 0 {
            "<unknown>".to_string()
        } else {
            String::from_utf16_lossy(&buf[..len])
        }
    }
}

// ---------------------------------------------------------------------------
// UI Automation smart cursor context
// ---------------------------------------------------------------------------

fn read_cursor_context() -> (Option<String>, Option<String>) {
    let Some(_com) = ComGuard::init_sta() else {
        return (None, None);
    };

    read_cursor_context_uia().unwrap_or((None, None))
}

fn read_cursor_context_uia() -> windows::core::Result<(Option<String>, Option<String>)> {
    unsafe {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
        let focused = automation.GetFocusedElement()?;
        let pattern: IUIAutomationTextPattern =
            focused.GetCurrentPatternAs(UIA_TextPatternId)?;
        let selection = pattern.GetSelection()?;
        let count = selection.Length()?;
        if count <= 0 {
            return Ok((None, None));
        }

        let caret = selection.GetElement(0)?;

        // Text before the paste insertion point (up to 40 chars before selection start).
        let before = (|| -> windows::core::Result<String> {
            let range = caret.Clone()?;
            range.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &caret,
                TextPatternRangeEndpoint_Start,
            )?;
            let moved = range.MoveEndpointByUnit(
                TextPatternRangeEndpoint_Start,
                TextUnit_Character,
                -40,
            )?;
            if moved == 0 {
                Ok(String::new())
            } else {
                Ok(range.GetText(40)?.to_string())
            }
        })()
        .ok();

        // Text after the paste insertion point (up to 20 chars after selection end).
        let after = (|| -> windows::core::Result<String> {
            let range = caret.Clone()?;
            range.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                &caret,
                TextPatternRangeEndpoint_End,
            )?;
            let moved = range.MoveEndpointByUnit(
                TextPatternRangeEndpoint_End,
                TextUnit_Character,
                20,
            )?;
            if moved == 0 {
                Ok(String::new())
            } else {
                Ok(range.GetText(20)?.to_string())
            }
        })()
        .ok();

        Ok((before, after))
    }
}

// ---------------------------------------------------------------------------
// Clipboard snapshot / restore & HGLOBAL helpers
// ---------------------------------------------------------------------------

fn is_safe_snapshot_format(fmt: u32) -> bool {
    match fmt {
        CF_TEXT | CF_OEMTEXT | CF_UNICODETEXT | CF_DIB | CF_DIBV5 | CF_HDROP | CF_LOCALE
        | CF_RIFF | CF_WAVE | CF_TIFF => true,
        // Registered application formats (HTML Format, RTF, PNG, Preferred DropEffect, etc.).
        // Skip GDI/metafile/palette/owner-display/private handle formats below 0xC000.
        0xC000..=0xFFFF => {
            let Some(name) = get_registered_format_name(fmt) else {
                return false;
            };
            // Skip clipboard-history exclusion markers and internal OLE pointer formats.
            !matches!(
                name.as_str(),
                "ExcludeClipboardContentFromMonitorProcessing"
                    | "CanIncludeInClipboardHistory"
                    | "CanUploadToCloudClipboard"
                    | "Clipboard Viewer Ignore"
                    | "DataObject"
                    | "Ole Private Data"
            )
        }
        _ => false,
    }
}

fn get_registered_format_name(fmt: u32) -> Option<String> {
    let mut buf = [0u16; 256];
    let len = unsafe { GetClipboardFormatNameW(fmt, &mut buf) };
    if len <= 0 {
        return None;
    }
    String::from_utf16(&buf[..len as usize]).ok()
}

/// Called with the clipboard open.
fn snapshot_open_clipboard() -> Vec<SavedFormat> {
    let mut saved = Vec::new();
    let mut fmt = 0u32;

    loop {
        fmt = unsafe { EnumClipboardFormats(fmt) };
        if fmt == 0 {
            break;
        }
        if !is_safe_snapshot_format(fmt) {
            continue;
        }
        unsafe {
            let Ok(handle) = GetClipboardData(fmt) else {
                continue;
            };
            if handle.is_invalid() {
                continue;
            }
            let hglobal = HGLOBAL(handle.0);
            let size = GlobalSize(hglobal);
            if size == 0 || size > MAX_SNAPSHOT_FORMAT_BYTES {
                continue;
            }
            let ptr = GlobalLock(hglobal);
            if ptr.is_null() {
                continue;
            }
            let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
            let _ = GlobalUnlock(hglobal);
            saved.push(SavedFormat { format: fmt, bytes });
        }
    }

    saved
}

/// Returns whether every saved format is back on the clipboard.
fn restore_clipboard(owner: HWND, saved: &[SavedFormat]) -> bool {
    let Some(_guard) = ClipboardGuard::open_with_retry(HWND::default()) else {
        return false;
    };
    unsafe {
        // A new owner can win the race before OpenClipboard succeeds.
        GetClipboardOwner() == Ok(owner)
            && EmptyClipboard().is_ok()
            && restore_open_clipboard(saved)
    }
}

fn restore_open_clipboard(saved: &[SavedFormat]) -> bool {
    let mut all = true;
    for item in saved {
        all &= unsafe { set_clipboard_bytes(item.format, &item.bytes) };
    }
    all
}

fn set_clipboard_exclusion_markers() {
    static FORMATS: OnceLock<[u32; 3]> = OnceLock::new();
    let formats = FORMATS.get_or_init(|| {
        [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ]
        .map(|name| unsafe { RegisterClipboardFormatW(name) })
    });
    let zero_dword = 0u32.to_le_bytes();
    for &fmt in formats {
        if fmt != 0 {
            unsafe {
                let _ = set_clipboard_bytes(fmt, &zero_dword);
            }
        }
    }
}

fn encode_utf16_nul_bytes(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0u16)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

unsafe fn alloc_hglobal_bytes(bytes: &[u8]) -> Option<HGLOBAL> {
    let hglobal = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
    let dst = GlobalLock(hglobal);
    if dst.is_null() {
        let _ = GlobalFree(hglobal);
        return None;
    }
    ptr::copy_nonoverlapping(bytes.as_ptr(), dst as *mut u8, bytes.len());
    let _ = GlobalUnlock(hglobal);
    Some(hglobal)
}

/// Allocates a moveable HGLOBAL from `bytes` and hands ownership to the clipboard via `SetClipboardData`.
/// Frees the HGLOBAL if `SetClipboardData` fails.
unsafe fn set_clipboard_bytes(format: u32, bytes: &[u8]) -> bool {
    let Some(hglobal) = alloc_hglobal_bytes(bytes) else {
        return false;
    };
    if SetClipboardData(format, HANDLE(hglobal.0)).is_ok() {
        true
    } else {
        let _ = GlobalFree(hglobal);
        false
    }
}

// ---------------------------------------------------------------------------
// Hidden message-only HWND for delayed rendering
// ---------------------------------------------------------------------------

fn ensure_lease_window_class() -> Result<(), String> {
    LEASE_WND_CLASS_INIT
        .get_or_init(|| unsafe {
            let hinstance = GetModuleHandleW(None)
                .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
            let wc = WNDCLASSW {
                lpfnWndProc: Some(clipboard_wnd_proc),
                hInstance: hinstance.into(),
                lpszClassName: LEASE_WND_CLASS,
                ..Default::default()
            };
            // RegisterClassW returns 0 if class is already registered; safe to ignore when already present.
            let _ = RegisterClassW(&wc);
            Ok(())
        })
        .clone()
}

fn acquire_lease_window() -> Option<HWND> {
    THREAD_LEASE_HWND.with(|cell| {
        let mut slot = cell.borrow_mut();
        if let Some(hwnd) = slot.0 {
            if unsafe { IsWindow(hwnd).as_bool() } {
                return Some(hwnd);
            }
            slot.0 = None;
        }
        let hwnd = create_lease_window()?;
        slot.0 = Some(hwnd);
        Some(hwnd)
    })
}

fn create_lease_window() -> Option<HWND> {
    ensure_lease_window_class().ok()?;
    unsafe {
        let hinstance = GetModuleHandleW(None).ok()?;
        CreateWindowExW(
            Default::default(),
            LEASE_WND_CLASS,
            w!("YapClipboardLease"),
            Default::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            hinstance,
            None::<*const c_void>,
        )
        .ok()
    }
}

unsafe extern "system" fn clipboard_wnd_proc(
    hwnd: HWND,
    msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut LeaseState;

    match msg {
        WM_RENDERFORMAT => {
            if !ptr.is_null() && (w_param.0 as u32) == CF_UNICODETEXT {
                let state = &mut *ptr;
                if set_clipboard_bytes(CF_UNICODETEXT, &state.utf16_bytes) {
                    state.fetched_at = Some(Instant::now());
                }
            }
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if OpenClipboard(hwnd).is_ok() {
                    if GetClipboardOwner() == Ok(hwnd) {
                        let _ = set_clipboard_bytes(CF_UNICODETEXT, &state.utf16_bytes);
                    }
                    let _ = CloseClipboard();
                }
            }
            LRESULT(0)
        }
        WM_DESTROYCLIPBOARD => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                state.lost_ownership = true;
            }
            LRESULT(0)
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
        _ => DefWindowProcW(hwnd, msg, w_param, l_param),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_clipboard_text() -> Option<String> {
        let _guard = ClipboardGuard::open_with_retry(HWND::default())?;
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(hglobal);
            Some(s)
        }
    }

    #[test]
    fn delayed_rendering_registers_renders_and_restores_clipboard() {
        let _paste = PASTE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        // Seed clipboard with prior content that should be restored afterward.
        assert!(ClipboardPaster::copy_to_clipboard(
            "prior-clipboard-content"
        ));
        let saved = {
            let _guard = ClipboardGuard::open_with_retry(HWND::default()).expect("open clipboard");
            snapshot_open_clipboard()
        };
        assert!(!saved.is_empty(), "snapshot should capture CF_UNICODETEXT");

        let hwnd = create_lease_window().expect("create hidden lease HWND");
        let mut state = LeaseState {
            utf16_bytes: encode_utf16_nul_bytes("dictated hello world"),
            fetched_at: None,
            lost_ownership: false,
        };
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut state as *mut LeaseState as isize);
        }

        // Register delayed rendering via NULL handle and verify ERROR_SUCCESS + format available.
        let placed = {
            let _guard = ClipboardGuard::open_with_retry(hwnd).expect("open clipboard");
            unsafe {
                EmptyClipboard().expect("empty clipboard");
                SetLastError(ERROR_SUCCESS);
                let res = SetClipboardData(CF_UNICODETEXT, HANDLE::default());
                let last_err = GetLastError();
                let ok = res.is_ok()
                    || (last_err == ERROR_SUCCESS
                        && IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok());
                if ok {
                    set_clipboard_exclusion_markers();
                }
                ok
            }
        };
        assert!(placed, "delayed SetClipboardData(CF_UNICODETEXT, NULL) must succeed");

        // Spawn a simulated target app thread that fetches CF_UNICODETEXT (triggering WM_RENDERFORMAT).
        let reader = thread::spawn(|| {
            thread::sleep(Duration::from_millis(30));
            read_clipboard_text()
        });

        let start = Instant::now();
        while state.fetched_at.is_none() && start.elapsed() < Duration::from_secs(2) {
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
            }
        }

        let fetched_text = reader.join().expect("reader thread");
        assert_eq!(fetched_text.as_deref(), Some("dictated hello world"));
        assert!(state.fetched_at.is_some(), "WM_RENDERFORMAT must fire");
        assert!(!state.lost_ownership);
        assert_eq!(unsafe { GetClipboardOwner() }, Ok(hwnd));

        // Restore previous clipboard and verify it matches prior content.
        assert!(restore_clipboard(hwnd, &saved));
        assert_eq!(
            read_clipboard_text().as_deref(),
            Some("prior-clipboard-content")
        );

        // A lease that has lost ownership must leave subsequent clipboard data alone.
        assert!(ClipboardPaster::copy_to_clipboard("new-clipboard-content"));
        assert!(!restore_clipboard(hwnd, &saved));
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
        assert_eq!(
            read_clipboard_text().as_deref(),
            Some("new-clipboard-content")
        );
    }

    #[test]
    fn thread_local_lease_window_works_across_distinct_threads() {
        let _paste = PASTE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
        let run_delayed_render = |payload: &'static str| {
            let hwnd = acquire_lease_window().expect("acquire thread-local lease HWND");
            let mut state = LeaseState {
                utf16_bytes: encode_utf16_nul_bytes(payload),
                fetched_at: None,
                lost_ownership: false,
            };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, &mut state as *mut LeaseState as isize);
            }
            let _guard = LeaseStateGuard(hwnd);
            {
                let _cb = ClipboardGuard::open_with_retry(hwnd).expect("open clipboard");
                unsafe {
                    EmptyClipboard().expect("empty clipboard");
                    SetLastError(ERROR_SUCCESS);
                    let res = SetClipboardData(CF_UNICODETEXT, HANDLE::default());
                    let last_err = GetLastError();
                    assert!(
                        res.is_ok()
                            || (last_err == ERROR_SUCCESS
                                && IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok())
                    );
                }
            }
            let reader = thread::spawn(|| {
                thread::sleep(Duration::from_millis(20));
                read_clipboard_text()
            });
            let start = Instant::now();
            while state.fetched_at.is_none() && start.elapsed() < Duration::from_secs(2) {
                unsafe {
                    let mut msg = MSG::default();
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    let _ = MsgWaitForMultipleObjects(None, false, 15, QS_ALLINPUT);
                }
            }
            let got = reader.join().expect("reader thread");
            assert_eq!(got.as_deref(), Some(payload));
            assert!(state.fetched_at.is_some());
            hwnd.0 as usize
        };

        let h1 = thread::spawn(move || run_delayed_render("first thread"))
            .join()
            .expect("thread 1");
        let h2 = thread::spawn(move || run_delayed_render("second thread"))
            .join()
            .expect("thread 2");
        assert_ne!(h1, h2, "each worker thread must own its own lease HWND");
    }
}
