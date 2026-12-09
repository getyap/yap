#![cfg(windows)]

use std::ffi::c_void;
use std::ptr;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, RPC_E_CHANGED_MODE, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetWindowLongPtrW,
    MsgWaitForMultipleObjects, PeekMessageW, RegisterClassW, SetWindowLongPtrW, TranslateMessage,
    GWLP_USERDATA, HWND_MESSAGE, MSG, PM_REMOVE, QS_ALLINPUT, WM_DESTROYCLIPBOARD, WM_NCDESTROY,
    WM_RENDERALLFORMATS, WM_RENDERFORMAT, WNDCLASSW,
};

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
    expected_seq: u32,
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
        // 1. Wait up to 10s for physical modifier keys to be released so Ctrl+V isn't corrupted.
        if !wait_for_modifiers_released(Duration::from_secs(10)) {
            eprintln!("yap: modifier keys still held, not pasting");
            return false;
        }

        // 2. Optionally inspect surrounding text around the focused caret via UI Automation.
        let text_to_paste = if smart_context {
            let (before, after) = read_cursor_context();
            yap_core::text_context::format(text, before.as_deref(), after.as_deref())
        } else {
            text.to_string()
        };

        // 3. Snapshot the current clipboard formats (safe HGLOBAL formats only).
        let saved = snapshot_clipboard();

        // 4. Create a temporary hidden message-only HWND to own the clipboard with delayed rendering.
        let Some(hwnd) = create_lease_window() else {
            eprintln!("yap: failed to create hidden clipboard lease window");
            return false;
        };

        let mut state = LeaseState {
            utf16_bytes: encode_utf16_nul_bytes(&text_to_paste),
            fetched_at: None,
            expected_seq: 0,
            lost_ownership: false,
        };

        unsafe {
            SetWindowLongPtrW(
                hwnd,
                GWLP_USERDATA,
                &mut state as *mut LeaseState as isize,
            );
        }

        let placed = {
            let Some(_guard) = ClipboardGuard::open_with_retry(hwnd) else {
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    let _ = DestroyWindow(hwnd);
                }
                return false;
            };

            unsafe {
                if EmptyClipboard().is_err() {
                    false
                } else {
                    // Passing NULL handle registers delayed rendering: Windows sends WM_RENDERFORMAT
                    // to `hwnd` at the exact moment the focused app fetches CF_UNICODETEXT.
                    let delayed_ok = SetClipboardData(CF_UNICODETEXT, HANDLE::default()).is_ok();
                    if delayed_ok {
                        set_clipboard_exclusion_markers();
                    }
                    delayed_ok
                }
            }
        };

        if !placed {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
            }
            return false;
        }

        state.expected_seq = unsafe { GetClipboardSequenceNumber() };

        // 5. Brief 35ms settle + synthesize Ctrl+V using SendInput.
        thread::sleep(Duration::from_millis(35));
        send_ctrl_v();

        // 6. Pump messages on the hidden HWND for up to 650ms (or 180ms quiet after WM_RENDERFORMAT).
        let start = Instant::now();
        let max_wait = Duration::from_millis(650);
        let quiet_after_fetch = Duration::from_millis(180);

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
            let curr_seq = unsafe { GetClipboardSequenceNumber() };
            if curr_seq != state.expected_seq {
                // Another application replaced the clipboard; stop waiting and leave it untouched.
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

        let fetched = state.fetched_at.is_some();

        // 7. Restore the saved clipboard snapshot if nobody else replaced the clipboard.
        let curr_seq = unsafe { GetClipboardSequenceNumber() };
        if !state.lost_ownership && curr_seq == state.expected_seq {
            restore_clipboard(&saved);
        }

        // 8. Destroy the hidden HWND (state stays alive on stack until DestroyWindow returns).
        unsafe {
            let _ = DestroyWindow(hwnd);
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

fn send_ctrl_v() {
    let inputs = [
        make_key_input(VK_CONTROL, false),
        make_key_input(VK_V, false),
        make_key_input(VK_V, true),
        make_key_input(VK_CONTROL, true),
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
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

fn snapshot_clipboard() -> Vec<SavedFormat> {
    let Some(_guard) = ClipboardGuard::open_with_retry(HWND::default()) else {
        return Vec::new();
    };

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

fn restore_clipboard(saved: &[SavedFormat]) {
    let Some(_guard) = ClipboardGuard::open_with_retry(HWND::default()) else {
        return;
    };
    unsafe {
        if EmptyClipboard().is_err() {
            return;
        }
        for item in saved {
            let _ = set_clipboard_bytes(item.format, &item.bytes);
        }
    }
}

fn set_clipboard_exclusion_markers() {
    let zero_dword = 0u32.to_le_bytes();
    let marker_names = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];
    for name in marker_names {
        let fmt = unsafe { RegisterClipboardFormatW(name) };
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
                    // Rendering delayed data increments the clipboard sequence number;
                    // record the new sequence number so Step 7 knows nobody else replaced it.
                    state.expected_seq = GetClipboardSequenceNumber();
                }
            }
            LRESULT(0)
        }
        WM_RENDERALLFORMATS => {
            if !ptr.is_null() {
                let state = &mut *ptr;
                if OpenClipboard(hwnd).is_ok() {
                    let _ = set_clipboard_bytes(CF_UNICODETEXT, &state.utf16_bytes);
                    let _ = CloseClipboard();
                    state.expected_seq = GetClipboardSequenceNumber();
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
