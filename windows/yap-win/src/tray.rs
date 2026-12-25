#![cfg(windows)]

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, LoadIconW, LoadImageW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SendMessageW, SetForegroundWindow,
    SetWindowLongPtrW, TrackPopupMenuEx, GWLP_USERDATA, HICON, HMENU, IDI_APPLICATION, IMAGE_ICON,
    LR_DEFAULTCOLOR, LR_DEFAULTSIZE, LR_SHARED, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    MF_STRING, MF_UNCHECKED, SM_CXSMICON, SM_CYSMICON, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_CONTEXTMENU, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NULL, WM_QUERYENDSESSION, WM_RBUTTONUP, WNDCLASSW, WS_OVERLAPPED,
};
use yap_core::config::AppConfig;

use crate::audio::AudioInputDevice;

const TRAY_CLASS_NAME: PCWSTR = w!("YapTrayMessageWindow");
const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 50;

const IDM_TOGGLE_RECORDING: u32 = 1001;
const IDM_PASTE_LAST: u32 = 1002;
const IDM_MIC_AUTO: u32 = 1010;
const IDM_HISTORY: u32 = 1020;
const IDM_SETTINGS: u32 = 1021;
const IDM_CHECK_UPDATES: u32 = 1022;
const IDM_QUIT: u32 = 1023;
const IDM_MODELS: u32 = 1024;
const IDM_MIC_BASE: u32 = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    ToggleRecording,
    PasteLast,
    SelectMic(Option<String>),
    OpenSettings,
    OpenHistory,
    OpenModels,
    CheckForUpdates,
    Quit,
}

#[derive(Debug, Clone, Default)]
struct TrayMenuState {
    is_recording: bool,
    is_busy: bool,
    has_last_transcript: bool,
    record_shortcut: Option<String>,
    paste_shortcut: Option<String>,
    selected_mic_id: Option<String>,
    active_mic_name: Option<String>,
    devices: Vec<AudioInputDevice>,
}

impl TrayMenuState {
    fn tooltip(&self) -> &'static str {
        if self.is_recording {
            "Yap — Recording…"
        } else if self.is_busy {
            "Yap — Transcribing…"
        } else {
            "Yap"
        }
    }
}

struct TrayContext {
    state: Arc<Mutex<TrayMenuState>>,
    on_action: Box<dyn Fn(TrayAction) + Send + Sync>,
    hicon: HICON,
    taskbar_created_msg: u32,
    prepare_hwnd: AtomicIsize,
    prepare_msg: u32,
}

pub struct TrayIcon {
    hwnd_raw: isize,
    ctx_ptr: *mut TrayContext,
    state: Arc<Mutex<TrayMenuState>>,
    hicon: HICON,
    /// Last tooltip sent, so an unchanged one costs no round trip to Explorer.
    last_tip: &'static str,
    destroyed: AtomicBool,
}

impl TrayIcon {
    pub fn new(on_action: Box<dyn Fn(TrayAction) + Send + Sync>) -> Result<Self, String> {
        let hinstance =
            unsafe { GetModuleHandleW(None).map_err(|e| format!("GetModuleHandleW: {e}"))? };

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance.into(),
            lpszClassName: TRAY_CLASS_NAME,
            ..Default::default()
        };
        unsafe {
            RegisterClassW(&wc);
        }

        // Hidden top-level window (not HWND_MESSAGE) so we receive `TaskbarCreated`
        // broadcasts when Explorer restarts and `SetForegroundWindow` works for menus.
        let hwnd = unsafe {
            CreateWindowExW(
                Default::default(),
                TRAY_CLASS_NAME,
                w!("YapTray"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                hinstance,
                None,
            )
            .map_err(|e| format!("CreateWindowExW tray: {e}"))?
        };

        let hicon = load_app_icon(hinstance);
        let taskbar_created_msg = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let state = Arc::new(Mutex::new(TrayMenuState::default()));

        let ctx = Box::new(TrayContext {
            state: state.clone(),
            on_action,
            hicon,
            taskbar_created_msg,
            prepare_hwnd: AtomicIsize::new(0),
            prepare_msg: 0,
        });
        let ctx_ptr = Box::into_raw(ctx);

        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, ctx_ptr as isize);
        }

        let tip = TrayMenuState::default().tooltip();
        if !add_tray_icon(hwnd, hicon, tip) {
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(ctx_ptr));
            }
            return Err("Shell_NotifyIconW(NIM_ADD) failed".to_string());
        }

        Ok(Self {
            hwnd_raw: hwnd.0 as isize,
            ctx_ptr,
            state,
            hicon,
            last_tip: tip,
            destroyed: AtomicBool::new(false),
        })
    }

    /// Registers a coordinator window message sent synchronously right before the tray menu opens
    /// so audio devices can be enumerated lazily instead of on startup.
    pub fn set_prepare_target(&mut self, hwnd: HWND, msg: u32) {
        if !self.ctx_ptr.is_null() {
            unsafe {
                let ctx = &mut *self.ctx_ptr;
                ctx.prepare_msg = msg;
                ctx.prepare_hwnd.store(hwnd.0 as isize, Ordering::Release);
            }
        }
    }

    pub fn update_state(
        &mut self,
        is_recording: bool,
        is_busy: bool,
        has_last_transcript: bool,
        config: &AppConfig,
        devices: &[AudioInputDevice],
        active_mic_name: Option<&str>,
    ) {
        let mut tip = self.last_tip;
        if let Ok(mut guard) = self.state.lock() {
            guard.is_recording = is_recording;
            guard.is_busy = is_busy;
            guard.has_last_transcript = has_last_transcript;
            guard.record_shortcut = config
                .push_to_talk
                .or(config.hands_free)
                .map(|b| b.display_string());
            guard.paste_shortcut = Some(config.paste_last.display_string());
            guard.selected_mic_id = config.selected_mic_id.clone();
            guard.active_mic_name = active_mic_name.map(|s| s.to_string());
            guard.devices = devices.to_vec();
            tip = guard.tooltip();
        }

        if tip != self.last_tip && !self.destroyed.load(Ordering::SeqCst) {
            self.last_tip = tip;
            modify_tray_tooltip(HWND(self.hwnd_raw as *mut _), self.hicon, tip);
        }
    }

    pub fn destroy(&mut self) {
        if self.destroyed.swap(true, Ordering::SeqCst) {
            return;
        }
        let hwnd = HWND(self.hwnd_raw as *mut _);
        remove_tray_icon(hwnd);
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
            if !self.ctx_ptr.is_null() {
                drop(Box::from_raw(self.ctx_ptr));
                self.ctx_ptr = std::ptr::null_mut();
            }
        }
    }
}

impl Drop for TrayIcon {
    fn drop(&mut self) {
        self.destroy();
    }
}

fn load_app_icon(hinstance: windows::Win32::Foundation::HMODULE) -> HICON {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON);
        let cy = GetSystemMetrics(SM_CYSMICON);
        if let Ok(handle) = LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        ) {
            if !handle.0.is_null() {
                return HICON(handle.0);
            }
        }
        if let Ok(handle) = LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            0,
            0,
            LR_DEFAULTSIZE | LR_SHARED,
        ) {
            if !handle.0.is_null() {
                return HICON(handle.0);
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

fn make_notify_data(hwnd: HWND, hicon: HICON, tip: &str) -> NOTIFYICONDATAW {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY_CALLBACK,
        hIcon: hicon,
        ..Default::default()
    };
    let encoded: Vec<u16> = OsStr::new(tip).encode_wide().collect();
    let max_len = nid.szTip.len().saturating_sub(1);
    let n = encoded.len().min(max_len);
    nid.szTip[..n].copy_from_slice(&encoded[..n]);
    nid.szTip[n] = 0;
    nid
}

fn add_tray_icon(hwnd: HWND, hicon: HICON, tip: &str) -> bool {
    let nid = make_notify_data(hwnd, hicon, tip);
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid).as_bool() }
}

fn modify_tray_tooltip(hwnd: HWND, hicon: HICON, tip: &str) {
    let nid = make_notify_data(hwnd, hicon, tip);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_ICON_ID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayContext;
    if !ptr.is_null() {
        let ctx = &*ptr;
        if msg == WM_TRAY_CALLBACK {
            let event = (lparam.0 & 0xFFFF) as u32;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                    (ctx.on_action)(TrayAction::OpenHistory);
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_context_menu(hwnd, ctx);
                }
                _ => {}
            }
            return LRESULT(0);
        }
        if ctx.taskbar_created_msg != 0 && msg == ctx.taskbar_created_msg {
            // Explorer restarted. Use the current tooltip: `update_state` won't resend it.
            let tip = ctx.state.lock().map_or("Yap", |state| state.tooltip());
            let _ = add_tray_icon(hwnd, ctx.hicon, tip);
            return LRESULT(0);
        }
    }

    match msg {
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
    let prepare_raw = ctx.prepare_hwnd.load(Ordering::Acquire);
    if prepare_raw != 0 && ctx.prepare_msg != 0 {
        let _ = SendMessageW(
            HWND(prepare_raw as *mut _),
            ctx.prepare_msg,
            WPARAM(0),
            LPARAM(0),
        );
    }
    let snapshot = match ctx.state.lock() {
        Ok(g) => g.clone(),
        Err(_) => return,
    };

    let Ok(menu) = CreatePopupMenu() else {
        return;
    };

    let rec_base = if snapshot.is_recording {
        "Stop Recording"
    } else {
        "Start Recording"
    };
    let rec_label = match &snapshot.record_shortcut {
        Some(sc) if !sc.is_empty() => format!("{rec_base}\t{sc}"),
        _ => rec_base.to_string(),
    };
    let rec_flags = if snapshot.is_busy {
        MF_STRING | MF_GRAYED
    } else {
        MF_STRING
    };
    append_str(menu, rec_flags, IDM_TOGGLE_RECORDING as usize, &rec_label);

    let paste_label = match &snapshot.paste_shortcut {
        Some(sc) if !sc.is_empty() => format!("Paste Last Transcription\t{sc}"),
        _ => "Paste Last Transcription".to_string(),
    };
    let paste_enabled =
        snapshot.has_last_transcript && !snapshot.is_recording && !snapshot.is_busy;
    let paste_flags = if paste_enabled {
        MF_STRING
    } else {
        MF_STRING | MF_GRAYED
    };
    append_str(menu, paste_flags, IDM_PASTE_LAST as usize, &paste_label);

    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

    // Microphone submenu
    if let Ok(mic_menu) = CreatePopupMenu() {
        let auto_flags = if snapshot.selected_mic_id.is_none() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        append_str(
            mic_menu,
            auto_flags,
            IDM_MIC_AUTO as usize,
            "System Default (Auto)",
        );

        if !snapshot.devices.is_empty() {
            let _ = AppendMenuW(mic_menu, MF_SEPARATOR, 0, None);
            for (idx, dev) in snapshot.devices.iter().enumerate() {
                let label = if dev.is_default {
                    format!("{} (Default)", dev.name)
                } else {
                    dev.name.clone()
                };
                let checked = snapshot.selected_mic_id.as_deref() == Some(dev.id.as_str());
                let flags = if checked {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING | MF_UNCHECKED
                };
                append_str(mic_menu, flags, (IDM_MIC_BASE as usize) + idx, &label);
            }
        }

        let mic_title = match &snapshot.active_mic_name {
            Some(name) if !name.is_empty() => format!("Microphone ({name})"),
            _ => "Microphone".to_string(),
        };
        append_str(menu, MF_POPUP, mic_menu.0 as usize, &mic_title);
    }

    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

    append_str(menu, MF_STRING, IDM_HISTORY as usize, "History\u{2026}");
    append_str(menu, MF_STRING, IDM_MODELS as usize, "Models\u{2026}");
    append_str(menu, MF_STRING, IDM_SETTINGS as usize, "Settings\u{2026}");
    append_str(
        menu,
        MF_STRING,
        IDM_CHECK_UPDATES as usize,
        "Check for Updates\u{2026}",
    );

    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    append_str(menu, MF_STRING, IDM_QUIT as usize, "Quit");

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenuEx(
        menu,
        (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_NONOTIFY).0,
        pt.x,
        pt.y,
        hwnd,
        None,
    )
    .0 as u32;
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);

    match cmd {
        0 => {}
        IDM_TOGGLE_RECORDING => (ctx.on_action)(TrayAction::ToggleRecording),
        IDM_PASTE_LAST => (ctx.on_action)(TrayAction::PasteLast),
        IDM_MIC_AUTO => (ctx.on_action)(TrayAction::SelectMic(None)),
        IDM_HISTORY => (ctx.on_action)(TrayAction::OpenHistory),
        IDM_MODELS => (ctx.on_action)(TrayAction::OpenModels),
        IDM_SETTINGS => (ctx.on_action)(TrayAction::OpenSettings),
        IDM_CHECK_UPDATES => (ctx.on_action)(TrayAction::CheckForUpdates),
        IDM_QUIT => (ctx.on_action)(TrayAction::Quit),
        id if id >= IDM_MIC_BASE => {
            let idx = (id - IDM_MIC_BASE) as usize;
            if let Some(dev) = snapshot.devices.get(idx) {
                (ctx.on_action)(TrayAction::SelectMic(Some(dev.id.clone())));
            }
        }
        _ => {}
    }
}

unsafe fn append_str(
    menu: HMENU,
    flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS,
    id: usize,
    text: &str,
) {
    let wide = to_wide_null(text);
    let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub mod autostart {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
        REG_SZ, REG_VALUE_TYPE,
    };

    const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    const VALUE_NAME: PCWSTR = w!("Yap");

    pub fn is_enabled() -> bool {
        if crate::paths::is_isolated() {
            return false;
        }
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(HKEY_CURRENT_USER, RUN_KEY, 0, KEY_READ, &mut key) != ERROR_SUCCESS {
                return false;
            }
            let mut value_type = REG_VALUE_TYPE::default();
            let mut size: u32 = 0;
            let status = RegQueryValueExW(
                key,
                VALUE_NAME,
                None,
                Some(&mut value_type),
                None,
                Some(&mut size),
            );
            let _ = RegCloseKey(key);
            status == ERROR_SUCCESS && value_type == REG_SZ && size > 2
        }
    }

    pub fn set_enabled(enabled: bool) -> Result<(), String> {
        // The Run key belongs to the user's own Yap, not to a test instance.
        if crate::paths::is_isolated() {
            return Err("not available with a separate YAP_DATA_DIR".to_string());
        }
        unsafe {
            let mut key = HKEY::default();
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut key,
                None,
            );
            if status != ERROR_SUCCESS {
                return Err(format!("RegCreateKeyExW failed: {status:?}"));
            }

            let result = if enabled {
                match std::env::current_exe() {
                    Ok(exe) => {
                        let cmd = format!("\"{}\"", exe.display());
                        let wide: Vec<u16> = OsStr::new(&cmd).encode_wide().chain(Some(0)).collect();
                        let bytes = std::slice::from_raw_parts(
                            wide.as_ptr() as *const u8,
                            wide.len() * std::mem::size_of::<u16>(),
                        );
                        let st = RegSetValueExW(key, VALUE_NAME, 0, REG_SZ, Some(bytes));
                        if st == ERROR_SUCCESS {
                            Ok(())
                        } else {
                            Err(format!("RegSetValueExW failed: {st:?}"))
                        }
                    }
                    Err(e) => Err(format!("current_exe failed: {e}")),
                }
            } else {
                let st = RegDeleteValueW(key, VALUE_NAME);
                if st == ERROR_SUCCESS || st == ERROR_FILE_NOT_FOUND {
                    Ok(())
                } else {
                    Err(format!("RegDeleteValueW failed: {st:?}"))
                }
            };

            let _ = RegCloseKey(key);
            result
        }
    }
}
