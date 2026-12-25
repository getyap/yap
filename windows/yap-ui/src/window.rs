//! Native Win32 window controller for Yap's Onboarding and Main windows.

#![cfg(windows)]

use std::collections::hash_map::DefaultHasher;
use std::ffi::c_void;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, InvalidateRect, ValidateRect,
    CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DEFAULT_PITCH, FF_DONTCARE,
    FW_NORMAL, HBRUSH, HDC, HFONT, OUT_DEFAULT_PRECIS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::Dialogs::{GetSaveFileNameW, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
    VK_RETURN, VK_SPACE, VK_UP,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CallWindowProcW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, GetClientRect, GetCursorPos, GetWindowLongPtrW, LoadCursorW, LoadImageW,
    PostMessageW, PostQuitMessage, RegisterClassExW, SendMessageW, SetTimer, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, TrackPopupMenuEx, GWLP_USERDATA, HICON, HMENU,
    IDC_ARROW, IDC_HAND, IMAGE_ICON, KillTimer, LR_DEFAULTCOLOR, LR_SHARED, MF_CHECKED,
    MF_SEPARATOR, MF_STRING, MF_UNCHECKED, SM_CXICON, SM_CYICON, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOZORDER, SW_HIDE, SW_SHOW, TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    WM_APP, WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND,
    WM_GETOBJECT, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_PAINT,
    WM_SETFONT, WM_SETTINGCHANGE, WM_SIZE, WM_TIMER, WNDCLASSEXW, WNDPROC, WS_CHILD,
    WS_EX_CONTROLPARENT, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_LEFT, ES_MULTILINE, ES_WANTRETURN,
};

use crate::d2d::Renderer;
use crate::ipc::{IpcClient, IpcEvent, WM_IPC_EVENT};
use crate::layout::{self, Action, DrawKind, Scene};
use crate::proto::{
    model_status, ClientMsg, ShortcutBinding, StateSnapshot,
};
use crate::shortcut_capture::{self, WM_SHORTCUT_CAPTURE_TICK};
use crate::state::{AppState, ConfirmAction, ShortcutSlot, Tab};
use crate::theme::{self, Palette};
use crate::uia::{self, UiaNodeInfo, WM_UIA_EDIT_CHANGED};

pub const WM_UIA_ACTION: u32 = WM_APP + 0x53;

const WINDOW_CLASS: PCWSTR = w!("YapNativeUIWindow");
const TIMER_SPINNER: usize = 1;
const TIMER_COPY_FLASH: usize = 2;
const IDC_EDIT_CONTROL: usize = 9001;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Onboarding,
    Main,
}

pub struct WindowData {
    pub mode: WindowMode,
    pub state: AppState,
    pub scene: Scene,
    pub uia_nodes: Vec<UiaNodeInfo>,
    hwnd: isize,
    edit_hwnd: isize,
    edit_font: isize,
    edit_font_dpi: u32,
    edit_is_multiline: bool,
    edit_vscroll_visible: bool,
    edit_brush: isize,
    edit_bg_rgb: u32,
    palette: Palette,
    mica_active: bool,
    dpi: u32,
    renderer: Renderer,
    ipc: Arc<IpcClient>,
    spinner_angle: f32,
    spinner_timer: bool,
    dragging_scroll: bool,
    drag_offset_y: f32,
    old_edit_proc: isize,
}

impl WindowData {
    pub fn title(&self) -> String {
        match self.mode {
            WindowMode::Onboarding => "Welcome to Yap".into(),
            WindowMode::Main => self.state.active_tab.title().into(),
        }
    }
}

pub fn with_window_data<R>(hwnd: HWND, f: impl FnOnce(&mut WindowData) -> R) -> Option<R> {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowData };
    if ptr.is_null() {
        return None;
    }
    Some(unsafe { f(&mut *ptr) })
}

pub fn create_window(mode: WindowMode, initial_tab: Tab, ipc: Arc<IpcClient>) -> Result<HWND, String> {
    let hinstance: HINSTANCE = unsafe {
        GetModuleHandleW(None)
            .map_err(|e| format!("GetModuleHandleW: {e}"))?
            .into()
    };

    let cursor = unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() };
    let icon = load_icon(hinstance);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinstance,
        hCursor: cursor,
        hIcon: icon,
        hIconSm: icon,
        lpszClassName: WINDOW_CLASS,
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }

    let palette = Palette::current();
    let renderer = Renderer::new()?;
    let (lw, lh) = match mode {
        WindowMode::Onboarding => (480, 650),
        WindowMode::Main => (780, 660),
    };
    let title = match mode {
        WindowMode::Onboarding => "Welcome to Yap",
        WindowMode::Main => initial_tab.title(),
    };
    let data = Box::new(WindowData {
        mode,
        state: AppState::new(initial_tab),
        scene: Scene::default(),
        uia_nodes: Vec::new(),
        hwnd: 0,
        edit_hwnd: 0,
        edit_font: 0,
        edit_font_dpi: 0,
        edit_is_multiline: false,
        edit_vscroll_visible: false,
        edit_brush: 0,
        edit_bg_rgb: 0,
        palette,
        mica_active: false,
        dpi: 96,
        renderer,
        ipc: Arc::clone(&ipc),
        spinner_angle: 0.0,
        spinner_timer: false,
        dragging_scroll: false,
        drag_offset_y: 0.0,
        old_edit_proc: 0,
    });
    let data_ptr = Box::into_raw(data);

    let style = match mode {
        WindowMode::Onboarding => WS_OVERLAPPEDWINDOW,
        WindowMode::Main => WS_OVERLAPPEDWINDOW,
    };
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_CONTROLPARENT,
            WINDOW_CLASS,
            &HSTRING::from(title),
            style,
            120,
            100,
            lw,
            lh,
            None,
            None,
            hinstance,
            None,
        )
        .map_err(|e| {
            drop(Box::from_raw(data_ptr));
            format!("CreateWindowExW: {e}")
        })?
    };

    unsafe {
        (*data_ptr).hwnd = hwnd.0 as isize;
        let dpi = GetDpiForWindow(hwnd).max(96);
        (*data_ptr).dpi = dpi;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, data_ptr as isize);
        let scale = dpi as f32 / 96.0;
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            (lw as f32 * scale).round() as i32,
            (lh as f32 * scale).round() as i32,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        (*data_ptr).mica_active = theme::apply_window_chrome(hwnd, &(*data_ptr).palette);
    }

    ipc.set_notify_hwnd(hwnd);
    // Drain anything already received before the window existed.
    let pending = ipc.drain_events();
    with_window_data(hwnd, |d| {
        for ev in pending {
            apply_ipc_event(hwnd, d, ev);
        }
        rebuild_scene(hwnd, d);
    });

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(hwnd, None, false);
    }
    Ok(hwnd)
}

fn load_icon(hinstance: HINSTANCE) -> HICON {
    unsafe {
        let cx = GetSystemMetricsForDpi(SM_CXICON, 96);
        let cy = GetSystemMetricsForDpi(SM_CYICON, 96);
        LoadImageW(
            hinstance,
            PCWSTR(1usize as *const u16),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED,
        )
        .map(|h| HICON(h.0))
        .unwrap_or_default()
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_GETOBJECT => {
            if let Some(res) = uia::handle_wm_getobject(hwnd, wparam, lparam) {
                return res;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut rc = RECT::default();
            let _ = GetClientRect(hwnd, &mut rc);
            with_window_data(hwnd, |d| {
                d.renderer.draw_scene(
                    hwnd,
                    rc,
                    d.dpi,
                    d.mica_active,
                    &d.palette,
                    &d.scene,
                    d.state.hovered_id.as_deref(),
                    d.state.pressed_id.as_deref(),
                    d.spinner_angle,
                );
            });
            let _ = ValidateRect(hwnd, None);
            LRESULT(0)
        }
        WM_SIZE => {
            with_window_data(hwnd, |d| {
                rebuild_scene(hwnd, d);
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let new_dpi = (wparam.0 & 0xFFFF) as u32;
            let suggested = &*(lparam.0 as *const RECT);
            let _ = SetWindowPos(
                hwnd,
                None,
                suggested.left,
                suggested.top,
                suggested.right - suggested.left,
                suggested.bottom - suggested.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            with_window_data(hwnd, |d| {
                d.dpi = new_dpi.max(96);
                d.renderer.discard_target();
                rebuild_scene(hwnd, d);
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            with_window_data(hwnd, |d| {
                d.palette = Palette::current();
                d.mica_active = theme::apply_window_chrome(hwnd, &d.palette);
                refresh_edit_brush(d);
                if d.edit_hwnd != 0 {
                    let eh = HWND(d.edit_hwnd as *mut c_void);
                    apply_edit_theme(eh, d.palette.dark);
                    let _ = InvalidateRect(eh, None, true);
                }
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let res = with_window_data(hwnd, |d| {
                refresh_edit_brush(d);
                let hdc = HDC(wparam.0 as *mut c_void);
                let text = colorref(d.palette.edit_text_rgb);
                let bg = colorref(d.palette.edit_bg_rgb);
                let _ = windows::Win32::Graphics::Gdi::SetTextColor(hdc, text);
                let _ = windows::Win32::Graphics::Gdi::SetBkColor(hdc, bg);
                LRESULT(d.edit_brush)
            });
            res.unwrap_or_else(|| DefWindowProcW(hwnd, msg, wparam, lparam))
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if id == IDC_EDIT_CONTROL && code == EN_CHANGE {
                with_window_data(hwnd, |d| {
                    sync_edit_scrollbar(d);
                    sync_search_from_edit(hwnd, d);
                });
                return LRESULT(0);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_UIA_EDIT_CHANGED => {
            with_window_data(hwnd, |d| sync_search_from_edit(hwnd, d));
            LRESULT(0)
        }
        WM_IPC_EVENT => {
            let events = with_window_data(hwnd, |d| d.ipc.drain_events()).unwrap_or_default();
            with_window_data(hwnd, |d| {
                for ev in events {
                    apply_ipc_event(hwnd, d, ev);
                }
                rebuild_scene(hwnd, d);
                update_spinner_timer(hwnd, d);
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_SHORTCUT_CAPTURE_TICK => {
            let (preview, done) = shortcut_capture::poll();
            with_window_data(hwnd, |d| {
                if let Some(slot) = d.state.capturing_slot {
                    if let Some(result) = done {
                        stop_capture(d);
                        if let Some(binding) = result {
                            apply_shortcut(d, slot, Some(binding));
                        }
                    } else {
                        d.state.capture_preview = preview;
                    }
                    rebuild_scene(hwnd, d);
                }
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_UIA_ACTION => {
            let idx = wparam.0;
            let mode = lparam.0 as u32;
            let action = with_window_data(hwnd, |d| {
                let node = d.uia_nodes.get(idx)?;
                if mode == 2 {
                    // SetFocus from UIA (e.g. before VK_DELETE on a History row).
                    let node_id = node.id.clone();
                    let node_kind = node.kind;
                    d.state.focused_id = Some(node_id.clone());
                    if let Some(entry_id) = node_id.strip_prefix("history:row:") {
                        d.state.selected_history_id = Some(entry_id.to_string());
                        rebuild_scene(hwnd, d);
                    }
                    if node_kind == layout::ControlKind::Edit && d.edit_hwnd != 0 {
                        let _ = SetFocus(HWND(d.edit_hwnd as *mut c_void));
                    } else {
                        let _ = SetFocus(hwnd);
                    }
                    return None;
                }
                let node_full = d.scene.node_by_id(&node.id)?;
                node_full.action.clone()
            })
            .flatten();
            if let Some(act) = action {
                with_window_data(hwnd, |d| perform_action(hwnd, d, act));
                unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let (x, y) = mouse_dip(hwnd, lparam);
            with_window_data(hwnd, |d| {
                if d.dragging_scroll {
                    if let (Some(track), Some(thumb)) = (d.scene.scrollbar_track, d.scene.scrollbar_thumb) {
                        let avail = (track.h - thumb.h).max(1.0);
                        let frac = ((y - d.drag_offset_y - track.y) / avail).clamp(0.0, 1.0);
                        d.state.scroll_y = frac * d.state.max_scroll_y;
                        rebuild_scene(hwnd, d);
                        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
                    }
                    return;
                }
                let hit = d.scene.hit_test(x, y, d.state.confirm.is_some());
                let new_hover = hit.map(|n| n.id.clone());
                if new_hover != d.state.hovered_id {
                    d.state.hovered_id = new_hover;
                    let cursor_id = if hit.is_some() { IDC_HAND } else { IDC_ARROW };
                    if let Ok(cur) = LoadCursorW(None, cursor_id) {
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetCursor(cur);
                    }
                    unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let (x, y) = mouse_dip(hwnd, lparam);
            let _ = SetFocus(hwnd);
            with_window_data(hwnd, |d| {
                if let Some(thumb) = d.scene.scrollbar_thumb {
                    if thumb.contains(x, y) {
                        d.dragging_scroll = true;
                        d.drag_offset_y = y - thumb.y;
                        let _ = SetCapture(hwnd);
                        return;
                    }
                }
                let hit_id = d.scene.hit_test(x, y, d.state.confirm.is_some()).map(|n| n.id.clone());
                d.state.pressed_id = hit_id;
                unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (x, y) = mouse_dip(hwnd, lparam);
            with_window_data(hwnd, |d| {
                if d.dragging_scroll {
                    d.dragging_scroll = false;
                    let _ = ReleaseCapture();
                    return;
                }
                let pressed = d.state.pressed_id.take();
                let act = d
                    .scene
                    .hit_test(x, y, d.state.confirm.is_some())
                    .filter(|n| pressed.as_deref() == Some(n.id.as_str()))
                    .and_then(|n| n.action.clone());
                if let Some(action) = act {
                    perform_action(hwnd, d, action);
                }
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) as i16) as f32 / 120.0;
            with_window_data(hwnd, |d| {
                if d.state.confirm.is_none() && d.state.max_scroll_y > 0.0 {
                    d.state.scroll_y = (d.state.scroll_y - delta * 56.0).clamp(0.0, d.state.max_scroll_y);
                    rebuild_scene(hwnd, d);
                }
            });
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            with_window_data(hwnd, |d| handle_key(hwnd, d, vk));
            unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_SPINNER => {
                    with_window_data(hwnd, |d| {
                        d.spinner_angle = (d.spinner_angle + 0.16) % std::f32::consts::TAU;
                    });
                    unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
                }
                TIMER_COPY_FLASH => {
                    let _ = KillTimer(hwnd, TIMER_COPY_FLASH);
                    with_window_data(hwnd, |d| {
                        d.state.set_copied_id(None);
                        rebuild_scene(hwnd, d);
                    });
                    unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            with_window_data(hwnd, stop_capture);
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_DESTROY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut WindowData;
            if !ptr.is_null() {
                let mut d = Box::from_raw(ptr);
                stop_capture(&mut d);
                if d.edit_hwnd != 0 {
                    let _ = DestroyWindow(HWND(d.edit_hwnd as *mut c_void));
                    d.edit_hwnd = 0;
                }
                if d.edit_brush != 0 {
                    let _ = DeleteObject(HBRUSH(d.edit_brush as *mut c_void));
                    d.edit_brush = 0;
                }
                if d.edit_font != 0 {
                    let _ = DeleteObject(HFONT(d.edit_font as *mut c_void));
                    d.edit_font = 0;
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn mouse_dip(hwnd: HWND, lparam: LPARAM) -> (f32, f32) {
    let px = (lparam.0 & 0xFFFF) as i16 as f32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let dpi = with_window_data(hwnd, |d| d.dpi).unwrap_or(96).max(96) as f32;
    let scale = dpi / 96.0;
    (px / scale, py / scale)
}

fn colorref(rgb: u32) -> COLORREF {
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    COLORREF(r | (g << 8) | (b << 16))
}

fn apply_edit_font(edit_hwnd: HWND, d: &mut WindowData) {
    let dpi = d.dpi.max(96);
    if d.edit_font == 0 || d.edit_font_dpi != dpi {
        if d.edit_font != 0 {
            unsafe {
                let _ = DeleteObject(HFONT(d.edit_font as *mut c_void));
            }
            d.edit_font = 0;
        }
        let height = -((13.5 * dpi as f32 / 96.0).round() as i32);
        let hfont = unsafe {
            CreateFontW(
                height,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                CLEARTYPE_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                w!("Segoe UI"),
            )
        };
        if !hfont.0.is_null() {
            d.edit_font = hfont.0 as isize;
            d.edit_font_dpi = dpi;
        }
    }
    if d.edit_font != 0 {
        unsafe {
            let _ = SendMessageW(edit_hwnd, WM_SETFONT, WPARAM(d.edit_font as usize), LPARAM(1));
        }
    }
}

fn refresh_edit_brush(d: &mut WindowData) {
    if d.edit_brush != 0 && d.edit_bg_rgb == d.palette.edit_bg_rgb {
        return;
    }
    if d.edit_brush != 0 {
        unsafe {
            let _ = DeleteObject(HBRUSH(d.edit_brush as *mut c_void));
        }
    }
    let br = unsafe { CreateSolidBrush(colorref(d.palette.edit_bg_rgb)) };
    d.edit_brush = br.0 as isize;
    d.edit_bg_rgb = d.palette.edit_bg_rgb;
}

fn sync_search_from_edit(hwnd: HWND, d: &mut WindowData) {
    if d.mode != WindowMode::Main || d.state.active_tab != Tab::History || d.edit_hwnd == 0 {
        return;
    }
    let query = uia::read_hwnd_text(HWND(d.edit_hwnd as *mut c_void));
    if query != d.state.search_query {
        d.state.set_search_query(query);
        rebuild_scene(hwnd, d);
        unsafe {
            let _ = InvalidateRect(hwnd, None, false);
        }
    }
}

fn ensure_edit_control(hwnd: HWND, d: &mut WindowData) {
    let Some(er) = d.scene.edit_rect else {
        if d.edit_hwnd != 0 {
            unsafe {
                let _ = DestroyWindow(HWND(d.edit_hwnd as *mut c_void));
            }
            d.edit_hwnd = 0;
        }
        return;
    };
    let scale = d.dpi.max(96) as f32 / 96.0;
    let x = (er.x * scale).round() as i32;
    let y = (er.y * scale).round() as i32;
    let w = (er.w * scale).round().max(10.0) as i32;
    let h = (er.h * scale).round().max(16.0) as i32;

    if d.edit_hwnd != 0 && d.edit_is_multiline != d.scene.edit_multiline {
        unsafe {
            let _ = DestroyWindow(HWND(d.edit_hwnd as *mut c_void));
        }
        d.edit_hwnd = 0;
    }

    if d.edit_hwnd == 0 {
        let mut style = WS_CHILD.0 | WS_VISIBLE.0 | WS_TABSTOP.0 | ES_LEFT as u32;
        if d.scene.edit_multiline {
            style |= ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32 | ES_WANTRETURN as u32 | WS_VSCROLL.0;
        } else {
            style |= ES_AUTOHSCROLL as u32;
        }
        let hmod = unsafe { GetModuleHandleW(None).unwrap_or_default() };
        if let Ok(eh) = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("EDIT"),
                w!(""),
                windows::Win32::UI::WindowsAndMessaging::WINDOW_STYLE(style),
                x,
                y,
                w,
                h,
                hwnd,
                windows::Win32::UI::WindowsAndMessaging::HMENU(IDC_EDIT_CONTROL as *mut c_void),
                hmod,
                None,
            )
        } {
            d.edit_hwnd = eh.0 as isize;
            d.edit_is_multiline = d.scene.edit_multiline;
            d.edit_vscroll_visible = d.scene.edit_multiline;
            unsafe {
                let prev = SetWindowLongPtrW(
                    eh,
                    windows::Win32::UI::WindowsAndMessaging::GWLP_WNDPROC,
                    edit_subclass_proc as *const () as isize,
                );
                d.old_edit_proc = prev;
                SetWindowLongPtrW(eh, GWLP_USERDATA, hwnd.0 as isize);
                apply_edit_font(eh, d);
                apply_edit_theme(eh, d.palette.dark);
                if !d.scene.edit_multiline {
                    // EM_SETCUEBANNER (0x1501): native placeholder text while the search box is empty.
                    let cue = w!("Search transcriptions");
                    let _ = SendMessageW(eh, 0x1501, WPARAM(1), LPARAM(cue.as_ptr() as isize));
                }
                if !d.scene.edit_multiline && !d.state.search_query.is_empty() {
                    let _ = SetWindowTextW(eh, &HSTRING::from(&d.state.search_query));
                }
                let _ = ShowWindow(eh, SW_SHOW);
            }
            sync_edit_scrollbar(d);
        }
    } else {
        unsafe {
            apply_edit_font(HWND(d.edit_hwnd as *mut c_void), d);
            let _ = SetWindowPos(
                HWND(d.edit_hwnd as *mut c_void),
                None,
                x,
                y,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = ShowWindow(
                HWND(d.edit_hwnd as *mut c_void),
                if d.state.confirm.is_some() { SW_HIDE } else { SW_SHOW },
            );
        }
        sync_edit_scrollbar(d);
    }
}

fn apply_edit_theme(edit_hwnd: HWND, dark: bool) {
    let theme_name = if dark {
        w!("DarkMode_Explorer")
    } else {
        w!("Explorer")
    };
    unsafe {
        let _ = windows::Win32::UI::Controls::SetWindowTheme(
            edit_hwnd,
            theme_name,
            PCWSTR::null(),
        );
    }
}

fn sync_edit_scrollbar(d: &mut WindowData) {
    const EM_GETLINECOUNT: u32 = 0x00BA;
    if d.edit_hwnd == 0 || !d.edit_is_multiline {
        return;
    }
    let eh = HWND(d.edit_hwnd as *mut c_void);
    let mut rc = RECT::default();
    let visible_h = if unsafe { GetClientRect(eh, &mut rc).is_ok() } {
        (rc.bottom - rc.top).max(1) as f32
    } else {
        1.0
    };
    let line_h = (18.5 * d.dpi.max(96) as f32 / 96.0).max(1.0);
    let visible_lines = (visible_h / line_h).floor().max(1.0) as isize;
    let lines = unsafe { SendMessageW(eh, EM_GETLINECOUNT, WPARAM(0), LPARAM(0)).0.max(1) };
    let needed = lines > visible_lines;
    if needed != d.edit_vscroll_visible {
        d.edit_vscroll_visible = needed;
        unsafe {
            let _ = windows::Win32::UI::Controls::ShowScrollBar(
                eh,
                windows::Win32::UI::WindowsAndMessaging::SB_VERT,
                needed,
            );
        }
    }
}

unsafe extern "system" fn edit_subclass_proc(
    edit_hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let owner_raw = GetWindowLongPtrW(edit_hwnd, GWLP_USERDATA);
    let owner = HWND(owner_raw as *mut c_void);
    if msg == WM_GETOBJECT {
        let (aid, aname) = with_window_data(owner, |d| match d.mode {
            WindowMode::Onboarding => ("OnboardingSandbox", "Try dictating right here"),
            WindowMode::Main => ("HistorySearchBox", "Search transcriptions"),
        })
        .unwrap_or(("HistorySearchBox", "Search transcriptions"));
        if let Some(res) = uia::handle_edit_wm_getobject(edit_hwnd, owner, aid, aname, wparam, lparam) {
            return res;
        }
    }
    let old = with_window_data(owner, |d| d.old_edit_proc).unwrap_or(0);
    if old != 0 {
        let prev: WNDPROC = Some(std::mem::transmute(old));
        CallWindowProcW(prev, edit_hwnd, msg, wparam, lparam)
    } else {
        DefWindowProcW(edit_hwnd, msg, wparam, lparam)
    }
}

fn rebuild_scene(hwnd: HWND, d: &mut WindowData) {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let scale = d.dpi.max(96) as f32 / 96.0;
    let lw = (rc.right - rc.left).max(1) as f32 / scale;
    let lh = (rc.bottom - rc.top).max(1) as f32 / scale;

    d.scene = match d.mode {
        WindowMode::Onboarding => layout::build_onboarding(&d.state, lw, lh),
        WindowMode::Main => layout::build_main(&d.state, lw, lh),
    };
    d.state.max_scroll_y = d.scene.max_scroll_y;
    if d.state.scroll_y > d.state.max_scroll_y {
        d.state.scroll_y = d.state.max_scroll_y;
        d.scene = match d.mode {
            WindowMode::Onboarding => layout::build_onboarding(&d.state, lw, lh),
            WindowMode::Main => layout::build_main(&d.state, lw, lh),
        };
    }

    ensure_edit_control(hwnd, d);
    sync_uia_nodes(d, scale);
}

fn sync_uia_nodes(d: &mut WindowData, scale: f32) {
    let mut nodes: Vec<UiaNodeInfo> = Vec::with_capacity(d.scene.nodes.len());
    for (idx, n) in d.scene.nodes.iter().enumerate() {
        let mut hasher = DefaultHasher::new();
        n.id.hash(&mut hasher);
        let runtime_id = (hasher.finish() & 0x7FFF_FFFF) as i32 | 1;
        let rect_px = RECT {
            left: (n.rect.x * scale).round() as i32,
            top: (n.rect.y * scale).round() as i32,
            right: ((n.rect.x + n.rect.w) * scale).round() as i32,
            bottom: ((n.rect.y + n.rect.h) * scale).round() as i32,
        };
        let value = match &n.draw {
            DrawKind::ComboBox { label } => Some(label.clone()),
            _ => None,
        };
        nodes.push(UiaNodeInfo {
            index: idx,
            runtime_id,
            id: n.id.clone(),
            kind: n.kind,
            automation_id: n.automation_id.clone(),
            automation_name: n.automation_name.clone().unwrap_or_default(),
            value,
            rect_px,
            enabled: n.enabled,
            selected: n.selected,
            toggle_on: n.toggle_on,
            focusable: n.focusable,
            has_action: n.action.is_some(),
            parent_index: n.parent_index,
            child_indices: Vec::new(),
            edit_hwnd: if n.kind == layout::ControlKind::Edit {
                d.edit_hwnd
            } else {
                0
            },
        });
    }
    for i in 0..nodes.len() {
        if let Some(pi) = nodes[i].parent_index {
            if let Some(parent) = nodes.get_mut(pi) {
                parent.child_indices.push(i);
            }
        }
    }
    d.uia_nodes = nodes;
}

fn update_spinner_timer(hwnd: HWND, d: &mut WindowData) {
    let needs_spinner = matches!(d.state.snapshot.update_state.kind.as_str(), "checking" | "installing")
        || d.state.snapshot.models.iter().any(|m| m.status == model_status::PREPARING);
    if needs_spinner && !d.spinner_timer {
        d.spinner_timer = true;
        unsafe {
            let _ = SetTimer(hwnd, TIMER_SPINNER, 33, None);
        }
    } else if !needs_spinner && d.spinner_timer {
        d.spinner_timer = false;
        unsafe {
            let _ = KillTimer(hwnd, TIMER_SPINNER);
        }
    }
}

fn apply_ipc_event(hwnd: HWND, d: &mut WindowData, ev: IpcEvent) {
    match ev {
        IpcEvent::State(snap) => {
            d.state.apply_snapshot(snap);
        }
        IpcEvent::Navigate(target) => {
            let t = target.to_ascii_lowercase();
            if t == "onboarding" && d.mode == WindowMode::Main {
                d.mode = WindowMode::Onboarding;
            } else if t != "onboarding" {
                d.mode = WindowMode::Main;
                d.state.set_tab(Tab::parse(&t));
            }
            let title = d.title();
            unsafe {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
            }
        }
        IpcEvent::Close => unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        },
        IpcEvent::Disconnected => unsafe {
            let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        },
    }
}

fn perform_action(hwnd: HWND, d: &mut WindowData, action: Action) {
    match action {
        Action::SelectTab(tab) => {
            stop_capture(d);
            d.state.set_tab(tab);
            let title = d.title();
            unsafe {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
            }
        }
        Action::ClearSearch => {
            d.state.set_search_query(String::new());
            if d.edit_hwnd != 0 {
                unsafe {
                    let _ = SetWindowTextW(HWND(d.edit_hwnd as *mut c_void), w!(""));
                }
            }
        }
        Action::SelectHistory(id) => {
            d.state.selected_history_id = Some(id);
        }
        Action::CopyHistory(id) => {
            if let Some(entry) = d.state.history.iter().find(|e| e.id == id) {
                d.ipc.send(&ClientMsg::CopyText { text: &entry.text });
                d.state.set_copied_id(Some(id));
                unsafe {
                    let _ = SetTimer(hwnd, TIMER_COPY_FLASH, 1400, None);
                }
            }
        }
        Action::TogglePlay { entry_id: _, path, is_playing } => {
            if is_playing {
                d.ipc.send(&ClientMsg::StopAudio);
            } else {
                d.ipc.send(&ClientMsg::PlayAudio { path: &path });
            }
        }
        Action::OpenHistoryMenu(id) => show_history_menu(hwnd, d, &id),
        Action::SelectModel(id) => {
            if d.state.snapshot.config.transcription_model != id {
                let mut cfg = d.state.snapshot.config.clone();
                cfg.transcription_model = id;
                send_config(d, cfg);
            }
        }
        Action::DownloadModel { id, select_when_ready } => {
            d.ipc.send(&ClientMsg::DownloadModel { id: &id, select_when_ready });
        }
        Action::CancelModel(id) => {
            d.ipc.send(&ClientMsg::CancelModelDownload { id: &id });
        }
        Action::OpenModelMenu(id) => show_model_menu(hwnd, d, &id),
        Action::ToggleCleanup => {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.cleanup_enabled = !cfg.cleanup_enabled;
            send_config(d, cfg);
        }
        Action::CancelCleanup => d.ipc.send(&ClientMsg::CancelCleanupDownload),
        Action::DeleteCleanupPrompt => {
            d.state.confirm = Some(ConfirmAction::DeleteCleanup);
        }
        Action::OpenFallbackMenu => show_fallback_menu(hwnd, d),
        Action::CaptureShortcut(slot) => {
            if d.state.capturing_slot == Some(slot) {
                stop_capture(d);
            } else {
                stop_capture(d);
                d.state.capturing_slot = Some(slot);
                d.state.capture_preview.clear();
                d.ipc.send(&ClientMsg::ShortcutCapture { capturing: true });
                if !shortcut_capture::start(hwnd, slot.allows_modifier_only()) {
                    stop_capture(d);
                }
            }
        }
        Action::ResetShortcut(slot) => {
            stop_capture(d);
            let default = match slot {
                ShortcutSlot::PushToTalk => Some(ShortcutBinding::default_push_to_talk()),
                ShortcutSlot::HandsFree => Some(ShortcutBinding::default_hands_free()),
                ShortcutSlot::PasteLast => Some(ShortcutBinding::default_paste_last()),
            };
            apply_shortcut(d, slot, default);
        }
        Action::ClearShortcut(slot) => {
            stop_capture(d);
            apply_shortcut(d, slot, None);
        }
        Action::OpenMicMenu => show_mic_menu(hwnd, d),
        Action::RefreshDevices => d.ipc.send(&ClientMsg::RefreshDevices),
        Action::ToggleMute => {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.mute_media_while_dictating = !cfg.mute_media_while_dictating;
            send_config(d, cfg);
        }
        Action::ToggleSounds => {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.sound_effects_enabled = !cfg.sound_effects_enabled;
            send_config(d, cfg);
        }
        Action::ToggleSmartContext => {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.smart_context_formatting = !cfg.smart_context_formatting;
            send_config(d, cfg);
        }
        Action::ToggleAutostart => {
            let enabled = !d.state.snapshot.launch_at_login;
            d.state.snapshot.launch_at_login = enabled;
            d.ipc.send(&ClientMsg::SetLaunchAtLogin { enabled });
        }
        Action::ToggleConfirmDelete => {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.confirm_delete = !cfg.confirm_delete;
            send_config(d, cfg);
        }
        Action::CheckUpdates => d.ipc.send(&ClientMsg::CheckUpdates),
        Action::InstallUpdate => d.ipc.send(&ClientMsg::InstallUpdate),
        Action::OpenUrl(url) => open_shell(&url),
        Action::OnboardingOpenSettings => {
            d.ipc.send(&ClientMsg::CompleteOnboarding { open_settings: true });
            d.mode = WindowMode::Main;
            d.state.set_tab(Tab::Settings);
            let title = d.title();
            unsafe {
                let _ = SetWindowTextW(hwnd, &HSTRING::from(title));
            }
        }
        Action::OnboardingGetStarted => {
            d.ipc.send(&ClientMsg::CompleteOnboarding { open_settings: false });
            unsafe {
                let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        Action::ConfirmCancel => {
            d.state.confirm = None;
        }
        Action::ConfirmToggleDontAsk => {
            d.state.confirm_dont_ask = !d.state.confirm_dont_ask;
        }
        Action::ConfirmPrimary => {
            if let Some(confirm) = d.state.confirm.take() {
                match confirm {
                    ConfirmAction::DeleteHistory { id } => {
                        if d.state.confirm_dont_ask {
                            let mut cfg = d.state.snapshot.config.clone();
                            cfg.confirm_delete = false;
                            send_config(d, cfg);
                        }
                        d.ipc.send(&ClientMsg::DeleteHistory { id: &id });
                    }
                    ConfirmAction::DeleteModel { id, .. } => {
                        d.ipc.send(&ClientMsg::DeleteModel { id: &id });
                    }
                    ConfirmAction::DeleteCleanup => {
                        if d.state.snapshot.config.cleanup_enabled {
                            let mut cfg = d.state.snapshot.config.clone();
                            cfg.cleanup_enabled = false;
                            send_config(d, cfg);
                        }
                        d.ipc.send(&ClientMsg::DeleteCleanupModel);
                    }
                }
            }
        }
    }
    rebuild_scene(hwnd, d);
}

fn handle_key(hwnd: HWND, d: &mut WindowData, vk: u16) {
    if d.state.confirm.is_some() {
        match vk {
            x if x == VK_ESCAPE.0 => {
                d.state.confirm = None;
                rebuild_scene(hwnd, d);
            }
            x if x == VK_RETURN.0 => {
                perform_action(hwnd, d, Action::ConfirmPrimary);
            }
            _ => {}
        }
        return;
    }
    if d.mode != WindowMode::Main || d.state.active_tab != Tab::History {
        return;
    }
    let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
    match vk {
        x if x == VK_UP.0 => {
            d.state.move_selection(-1);
            rebuild_scene(hwnd, d);
        }
        x if x == VK_DOWN.0 => {
            d.state.move_selection(1);
            rebuild_scene(hwnd, d);
        }
        x if x == VK_DELETE.0 => {
            if let Some(id) = d.state.selected_history_id.clone() {
                if !d.state.request_delete_history(id.clone()) {
                    d.ipc.send(&ClientMsg::DeleteHistory { id: &id });
                }
                rebuild_scene(hwnd, d);
            }
        }
        x if x == VK_SPACE.0 => {
            if let Some(entry) = d.state.selected_entry() {
                if entry.has_audio {
                    let is_playing = d.state.snapshot.playing_id.as_deref() == Some(entry.id.as_str());
                    if is_playing {
                        d.ipc.send(&ClientMsg::StopAudio);
                    } else {
                        d.ipc.send(&ClientMsg::PlayAudio { path: &entry.audio_path });
                    }
                }
            }
        }
        0x43 if ctrl => {
            if let Some(id) = d.state.selected_history_id.clone() {
                perform_action(hwnd, d, Action::CopyHistory(id));
            }
        }
        _ => {}
    }
}

fn send_config(d: &mut WindowData, cfg: crate::proto::AppConfig) {
    d.state.snapshot.config = cfg.clone();
    d.ipc.send(&ClientMsg::SetConfig { config: &cfg });
}

fn apply_shortcut(d: &mut WindowData, slot: ShortcutSlot, binding: Option<ShortcutBinding>) {
    let mut cfg = d.state.snapshot.config.clone();
    match slot {
        ShortcutSlot::PushToTalk => cfg.push_to_talk = binding,
        ShortcutSlot::HandsFree => cfg.hands_free = binding,
        ShortcutSlot::PasteLast => {
            if let Some(b) = binding {
                cfg.paste_last = b;
            }
        }
    }
    send_config(d, cfg);
}

fn stop_capture(d: &mut WindowData) {
    if d.state.capturing_slot.take().is_some() {
        d.state.capture_preview.clear();
        shortcut_capture::stop();
        d.ipc.send(&ClientMsg::ShortcutCapture { capturing: false });
    }
}

fn show_history_menu(hwnd: HWND, d: &mut WindowData, id: &str) {
    let Some(entry) = d.state.history.iter().find(|e| e.id == id).cloned() else {
        return;
    };
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    unsafe {
        append_menu(menu, MF_STRING, 1, "Copy");
        if entry.has_audio {
            append_menu(menu, MF_STRING, 2, "Save Recording As…");
            append_menu(menu, MF_STRING, 3, "Show in Explorer");
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        append_menu(menu, MF_STRING, 4, "Delete…");
    }
    let cmd = popup_menu(hwnd, menu);
    match cmd {
        1 => perform_action(hwnd, d, Action::CopyHistory(entry.id)),
        2 => {
            if let Some(dest) = prompt_save_wav(hwnd, &entry.id) {
                d.ipc.send(&ClientMsg::ExportAudio {
                    id: &entry.id,
                    dest_path: &dest,
                });
            }
        }
        3 => open_explorer_select(&entry.audio_path),
        4 => {
            if !d.state.request_delete_history(entry.id.clone()) {
                d.ipc.send(&ClientMsg::DeleteHistory { id: &entry.id });
            }
        }
        _ => {}
    }
}

fn show_model_menu(hwnd: HWND, d: &mut WindowData, id: &str) {
    let Some(model) = d.state.snapshot.models.iter().find(|m| m.id == id).cloned() else {
        return;
    };
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    unsafe {
        append_menu(menu, MF_STRING, 1, "Open Folder");
        append_menu(menu, MF_STRING, 2, &format!("About {}", model.name));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        append_menu(menu, MF_STRING, 3, "Delete…");
    }
    match popup_menu(hwnd, menu) {
        1 => open_shell(&model.folder_path),
        2 => open_shell(&model.repo_url),
        3 => {
            let size_label = model.installed_size_label();
            d.state.confirm = Some(ConfirmAction::DeleteModel {
                id: model.id,
                name: model.name,
                size_label,
            });
        }
        _ => {}
    }
}

fn show_fallback_menu(hwnd: HWND, d: &mut WindowData) {
    let cfg = &d.state.snapshot.config;
    let choices: Vec<_> = d
        .state
        .snapshot
        .models
        .iter()
        .filter(|m| m.is_downloaded() || cfg.fallback_model.as_deref() == Some(m.id.as_str()))
        .cloned()
        .collect();
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    unsafe {
        let none_flag = if !cfg.offline_fallback_enabled || cfg.fallback_model.is_none() {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING | MF_UNCHECKED
        };
        append_menu(menu, none_flag, 1, "Nothing (show an error)");
        for (i, m) in choices.iter().enumerate() {
            let checked = cfg.offline_fallback_enabled && cfg.fallback_model.as_deref() == Some(m.id.as_str());
            let label = if m.is_downloaded() {
                m.name.clone()
            } else {
                format!("{} (not downloaded)", m.name)
            };
            append_menu(menu, MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED }, i + 2, &label);
        }
    }
    let cmd = popup_menu(hwnd, menu);
    if cmd == 1 {
        let mut next = d.state.snapshot.config.clone();
        next.offline_fallback_enabled = false;
        send_config(d, next);
    } else if cmd >= 2 {
        if let Some(m) = choices.get(cmd as usize - 2) {
            let mut next = d.state.snapshot.config.clone();
            next.offline_fallback_enabled = true;
            next.fallback_model = Some(m.id.clone());
            send_config(d, next);
        }
    }
}

fn show_mic_menu(hwnd: HWND, d: &mut WindowData) {
    let Ok(menu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let selected = d.state.snapshot.config.selected_mic_id.clone();
    unsafe {
        append_menu(
            menu,
            MF_STRING | if selected.is_none() { MF_CHECKED } else { MF_UNCHECKED },
            1,
            "System Default (Auto)",
        );
        if !d.state.snapshot.devices.is_empty() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            for (i, dev) in d.state.snapshot.devices.iter().enumerate() {
                let label = if dev.is_default {
                    format!("{} (Default)", dev.name)
                } else {
                    dev.name.clone()
                };
                let checked = selected.as_deref() == Some(dev.id.as_str());
                append_menu(
                    menu,
                    MF_STRING | if checked { MF_CHECKED } else { MF_UNCHECKED },
                    i + 2,
                    &label,
                );
            }
        }
    }
    let cmd = popup_menu(hwnd, menu);
    if cmd == 1 {
        let mut cfg = d.state.snapshot.config.clone();
        cfg.selected_mic_id = None;
        send_config(d, cfg);
    } else if cmd >= 2 {
        if let Some(dev) = d.state.snapshot.devices.get(cmd as usize - 2) {
            let mut cfg = d.state.snapshot.config.clone();
            cfg.selected_mic_id = Some(dev.id.clone());
            send_config(d, cfg);
        }
    }
}

unsafe fn append_menu(menu: HMENU, flags: windows::Win32::UI::WindowsAndMessaging::MENU_ITEM_FLAGS, id: usize, label: &str) {
    let wide = HSTRING::from(label);
    let _ = AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr()));
}

fn popup_menu(hwnd: HWND, menu: HMENU) -> u32 {
    let mut pt = POINT::default();
    let cmd = unsafe {
        let _ = GetCursorPos(&mut pt);
        let cmd = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_NONOTIFY).0,
            pt.x,
            pt.y,
            hwnd,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        cmd
    };
    cmd
}

fn prompt_save_wav(hwnd: HWND, id: &str) -> Option<String> {
    let mut file_buf = vec![0u16; 1024];
    let default_name = format!("yap-{id}.wav");
    for (dst, src) in file_buf.iter_mut().zip(default_name.encode_utf16()) {
        *dst = src;
    }
    let filter: Vec<u16> = "WAV Audio\0*.wav\0\0".encode_utf16().collect();
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: windows::core::PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrDefExt: w!("wav"),
        Flags: OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut ofn).as_bool() } {
        let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        Some(String::from_utf16_lossy(&file_buf[..end]))
    } else {
        None
    }
}

fn open_shell(target: &str) {
    if target.is_empty() {
        return;
    }
    let wide = HSTRING::from(target);
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

fn open_explorer_select(path: &str) {
    if path.is_empty() {
        return;
    }
    let args = HSTRING::from(format!("/select,\"{path}\""));
    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            PCWSTR(args.as_ptr()),
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

// Keep unused imports clean.
#[allow(dead_code)]
fn _unused(_: Option<SnapshotRef>) {}
type SnapshotRef = &'static StateSnapshot;
