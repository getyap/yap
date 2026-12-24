//! Native Win32 layered HUD window (`WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`).
//!
//! Renders [`yap_core::hud_render::HudModel`] frames at 60fps while visible (0% idle CPU when
//! hidden), composites crisp anti-aliased native `Segoe UI` text onto the premultiplied BGRA8 DIB
//! section without alpha-channel artifacts, toggles `WS_EX_TRANSPARENT` dynamically for click-through
//! vs interactive modes, and never steals keyboard focus from the active application.

use yap_core::hud_render::{HudFailure, NoticeIcon};
use yap_core::shortcut::YapEvent;

/// Commands sent from the app controller to the floating HUD window.
#[derive(Debug, Clone)]
pub enum HudCommand {
    ShowRecording { hands_free: bool },
    Busy,
    Fail(HudFailure),
    Offer(String),
    Notice { text: String, icon: NoticeIcon },
    Hide,
    SetLevel(f32),
}

#[cfg(windows)]
pub use win32_impl::HudWindow;

#[cfg(not(windows))]
pub use stub_impl::HudWindow;

#[cfg(not(windows))]
mod stub_impl {
    use super::*;

    pub struct HudWindow;

    impl HudWindow {
        pub fn new(
            _on_event: impl Fn(YapEvent) + Send + 'static,
            _on_visibility_changed: impl Fn(bool) + Send + 'static,
        ) -> Result<Self, String> {
            Ok(Self)
        }

        pub fn apply(&self, _cmd: HudCommand) {}

        pub fn destroy(&self) {}
    }
}

#[cfg(windows)]
mod win32_impl {
    use super::*;
    use std::collections::{HashMap, VecDeque};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, Once};
    use std::time::Instant;

    use windows::core::{PCWSTR, w};
    use windows::Win32::Foundation::{
        COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows::Win32::Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
        BLENDFUNCTION, CLIP_DEFAULT_PRECIS, CreateCompatibleDC, CreateDIBSection, CreateFontW,
        DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DRAW_TEXT_FORMAT, DT_CENTER,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject,
        DrawTextW, FF_DONTCARE, FW_NORMAL, FW_SEMIBOLD, GdiFlush, GetDC, GetMonitorInfoW, HBITMAP,
        HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        OUT_DEFAULT_PRECIS, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GWLP_USERDATA,
        GetCursorPos, GetWindowLongPtrW, HTCLIENT, IDC_ARROW, IDC_HAND, KillTimer, LoadCursorW,
        MA_NOACTIVATE, PostMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SendMessageW,
        SetCursor, SetTimer, SetWindowLongPtrW, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
        WINDOW_EX_STYLE, WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCCREATE, WM_NCDESTROY, WM_SETCURSOR,
        WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    };
    use yap_core::hud_render::{
        HudButton, HudFrame, HudModel, HudRenderCache, SHADOW_PAD, TextDrawOp,
    };

    const HUD_CLASS_NAME: PCWSTR = w!("YapFloatingHudWindow");
    const WM_APP_HUD_CMD: u32 = WM_APP + 0x41;
    const TIMER_ID: usize = 1;
    const FRAME_INTERVAL_MS: u32 = 16; // ~60fps
    const BOTTOM_MARGIN_LOGICAL: f32 = 14.0;

    static REGISTER_CLASS: Once = Once::new();

    /// Thread-safe handle to the native Win32 floating HUD window.
    pub struct HudWindow {
        hwnd_raw: isize,
        owner_thread_id: u32,
        queue: Arc<Mutex<VecDeque<HudCommand>>>,
        destroyed: Arc<AtomicBool>,
    }

    unsafe impl Send for HudWindow {}
    unsafe impl Sync for HudWindow {}

    impl HudWindow {
        /// Creates the hidden, non-activating, topmost layered HUD window on the calling Win32 UI thread.
        pub fn new(
            on_event: impl Fn(YapEvent) + Send + 'static,
            on_visibility_changed: impl Fn(bool) + Send + 'static,
        ) -> Result<Self, String> {
            unsafe {
                let hmodule = GetModuleHandleW(None)
                    .map_err(|e| format!("GetModuleHandleW failed: {e}"))?;
                let hinstance: HINSTANCE = hmodule.into();

                REGISTER_CLASS.call_once(|| {
                    let cursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
                    let wc = WNDCLASSEXW {
                        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(hud_wnd_proc),
                        hInstance: hinstance,
                        hCursor: cursor,
                        lpszClassName: HUD_CLASS_NAME,
                        ..Default::default()
                    };
                    let _ = RegisterClassExW(&wc);
                });

                let queue = Arc::new(Mutex::new(VecDeque::new()));
                let destroyed = Arc::new(AtomicBool::new(false));
                let attached = Arc::new(AtomicBool::new(false));

                let state = Box::new(HudWindowState {
                    hwnd: HWND::default(),
                    model: HudModel::new(),
                    queue: Arc::clone(&queue),
                    destroyed: Arc::clone(&destroyed),
                    attached: Arc::clone(&attached),
                    on_event: Box::new(on_event),
                    on_visibility_changed: Box::new(on_visibility_changed),
                    timer_running: false,
                    window_shown: false,
                    last_reported_visible: false,
                    last_interactive: false,
                    tracking_mouse: false,
                    hovered_button: None,
                    pressed_button: None,
                    last_tick: Instant::now(),
                    monitor_work: RECT {
                        left: 0,
                        top: 0,
                        right: 1920,
                        bottom: 1040,
                    },
                    dpi_scale: 1.0,
                    main_dib: None,
                    scratch_dib: None,
                    font_cache: FontCache::new(),
                    render_cache: HudRenderCache::default(),
                    still_frame_shown: false,
                });

                let state_ptr = Box::into_raw(state);
                let ex_style = WS_EX_LAYERED
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE
                    | WS_EX_TRANSPARENT;

                let hwnd_res = CreateWindowExW(
                    ex_style,
                    HUD_CLASS_NAME,
                    w!("Yap HUD"),
                    WS_POPUP,
                    0,
                    0,
                    1,
                    1,
                    None,
                    None,
                    hinstance,
                    Some(state_ptr as *const c_void),
                );

                let hwnd = match hwnd_res {
                    Ok(h) => h,
                    Err(e) => {
                        // Only free if WM_NCCREATE never took ownership of state_ptr.
                        if !attached.load(Ordering::Acquire) {
                            drop(Box::from_raw(state_ptr));
                        }
                        return Err(format!("CreateWindowExW(HUD) failed: {e}"));
                    }
                };

                Ok(Self {
                    hwnd_raw: hwnd.0 as isize,
                    owner_thread_id: GetCurrentThreadId(),
                    queue,
                    destroyed,
                })
            }
        }

        /// Enqueues a [`HudCommand`] and applies it on the HUD's Win32 UI thread.
        pub fn apply(&self, cmd: HudCommand) {
            if self.destroyed.load(Ordering::Acquire) {
                return;
            }
            {
                let mut q = match self.queue.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                // Coalesce consecutive SetLevel commands so rapid audio metering never backs up.
                if let HudCommand::SetLevel(lvl) = cmd {
                    if let Some(HudCommand::SetLevel(prev)) = q.back_mut() {
                        *prev = lvl;
                    } else {
                        q.push_back(HudCommand::SetLevel(lvl));
                    }
                } else {
                    q.push_back(cmd);
                }
            }

            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                if GetCurrentThreadId() == self.owner_thread_id {
                    let _ = SendMessageW(hwnd, WM_APP_HUD_CMD, WPARAM(0), LPARAM(0));
                } else {
                    let _ = PostMessageW(hwnd, WM_APP_HUD_CMD, WPARAM(0), LPARAM(0));
                }
            }
        }

        /// Destroys the native HUD window and stops its animation timer.
        pub fn destroy(&self) {
            if self.destroyed.swap(true, Ordering::AcqRel) {
                return;
            }
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                if GetCurrentThreadId() == self.owner_thread_id {
                    let _ = DestroyWindow(hwnd);
                } else {
                    let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Internal window state (owned exclusively by the Win32 UI thread)
    // -----------------------------------------------------------------------

    struct HudWindowState {
        hwnd: HWND,
        model: HudModel,
        queue: Arc<Mutex<VecDeque<HudCommand>>>,
        destroyed: Arc<AtomicBool>,
        attached: Arc<AtomicBool>,
        on_event: Box<dyn Fn(YapEvent) + Send>,
        on_visibility_changed: Box<dyn Fn(bool) + Send>,

        timer_running: bool,
        window_shown: bool,
        last_reported_visible: bool,
        last_interactive: bool,
        tracking_mouse: bool,
        hovered_button: Option<HudButton>,
        pressed_button: Option<HudButton>,
        last_tick: Instant,

        monitor_work: RECT,
        dpi_scale: f32,

        main_dib: Option<DibSurface>,
        scratch_dib: Option<DibSurface>,
        font_cache: FontCache,
        render_cache: HudRenderCache,
        /// The window already shows the picture every further frame would repeat.
        still_frame_shown: bool,
    }

    impl HudWindowState {
        fn drain_commands(&mut self) {
            let cmds: Vec<HudCommand> = {
                let mut q = match self.queue.lock() {
                    Ok(guard) => guard,
                    Err(poisoned) => poisoned.into_inner(),
                };
                q.drain(..).collect()
            };

            let mut needs_present = false;
            for cmd in cmds {
                let was_visible = self.model.is_visible();
                match cmd {
                    HudCommand::ShowRecording { hands_free } => {
                        if !was_visible {
                            self.refresh_cursor_monitor();
                        }
                        self.model.show_recording(hands_free);
                        self.start_animation();
                        self.report_visibility(true);
                        needs_present = true;
                    }
                    HudCommand::Busy => {
                        if !was_visible {
                            self.refresh_cursor_monitor();
                        }
                        self.model.set_busy();
                        self.start_animation();
                        self.report_visibility(true);
                        needs_present = true;
                    }
                    HudCommand::Fail(why) => {
                        if !was_visible {
                            self.refresh_cursor_monitor();
                        }
                        self.model.set_failed(why);
                        self.start_animation();
                        self.report_visibility(true);
                        needs_present = true;
                    }
                    HudCommand::Offer(text) => {
                        if !was_visible {
                            self.refresh_cursor_monitor();
                        }
                        self.model.set_offer(text);
                        self.start_animation();
                        self.report_visibility(true);
                        needs_present = true;
                    }
                    HudCommand::Notice { text, icon } => {
                        if !was_visible {
                            self.refresh_cursor_monitor();
                        }
                        self.model.set_notice(text, icon);
                        self.start_animation();
                        self.report_visibility(true);
                        needs_present = true;
                    }
                    HudCommand::Hide => {
                        self.model.begin_hide();
                        self.report_visibility(false);
                        // Rendering while hidden would only allocate the buffers again.
                        needs_present |= was_visible;
                    }
                    HudCommand::SetLevel(level) => {
                        self.model.set_level(level);
                    }
                }
            }

            if needs_present {
                self.present_frame();
            }
        }

        fn on_timer(&mut self) {
            let now = Instant::now();
            let dt = now.duration_since(self.last_tick).as_secs_f32();
            self.last_tick = now;

            let still_active = self.model.tick(dt);
            if !still_active {
                self.finish_hide();
                return;
            }
            // The tick still runs the countdown that ends a still picture.
            if self.still_frame_shown && self.model.is_settled_static() {
                return;
            }
            self.present_frame();
        }

        fn start_animation(&mut self) {
            self.last_tick = Instant::now();
            if !self.timer_running {
                unsafe {
                    SetTimer(self.hwnd, TIMER_ID, FRAME_INTERVAL_MS, None);
                }
                self.timer_running = true;
            }
        }

        fn stop_timer(&mut self) {
            if self.timer_running {
                unsafe {
                    let _ = KillTimer(self.hwnd, TIMER_ID);
                }
                self.timer_running = false;
            }
        }

        fn finish_hide(&mut self) {
            self.stop_timer();
            self.hovered_button = None;
            self.pressed_button = None;
            self.tracking_mouse = false;
            self.set_interactive(false);
            if self.window_shown {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                self.window_shown = false;
            }
            self.main_dib = None;
            self.scratch_dib = None;
            self.render_cache = HudRenderCache::default();
            self.still_frame_shown = false;
            self.report_visibility(false);
        }

        fn report_visibility(&mut self, visible: bool) {
            if visible != self.last_reported_visible {
                self.last_reported_visible = visible;
                (self.on_visibility_changed)(visible);
            }
        }

        fn set_interactive(&mut self, interactive: bool) {
            if interactive == self.last_interactive {
                return;
            }
            self.last_interactive = interactive;
            unsafe {
                let current = WINDOW_EX_STYLE(GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32);
                let updated = if interactive {
                    current & !WS_EX_TRANSPARENT
                } else {
                    current | WS_EX_TRANSPARENT
                };
                if updated != current {
                    SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, updated.0 as isize);
                }
            }
        }

        fn refresh_cursor_monitor(&mut self) {
            unsafe {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);

                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    self.monitor_work = mi.rcWork;
                }

                let mut dpi_x: u32 = 0;
                let mut dpi_y: u32 = 0;
                let dpi = if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y)
                    .is_ok()
                    && dpi_x >= 72
                {
                    dpi_x
                } else {
                    let w_dpi = GetDpiForWindow(self.hwnd);
                    if w_dpi >= 72 { w_dpi } else { 96 }
                };
                self.dpi_scale = (dpi as f32 / 96.0).clamp(0.75, 4.0);
            }
        }

        fn present_frame(&mut self) {
            // Taken out so the frame doesn't borrow `self`.
            let mut cache = std::mem::take(&mut self.render_cache);
            let frame = self.model.render_cached(self.dpi_scale, &mut cache);
            if !frame.visible {
                self.finish_hide();
                return;
            }

            self.set_interactive(frame.interactive);
            self.still_frame_shown =
                self.update_layered_surface(frame) && self.model.is_settled_static();
            self.render_cache = cache;

            if !self.window_shown {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                self.window_shown = true;
            }
        }

        /// Returns `true` once the frame is on screen.
        fn update_layered_surface(&mut self, frame: &HudFrame) -> bool {
            unsafe {
                let screen_dc = GetDC(None);
                if screen_dc.is_invalid() {
                    return false;
                }

                // Ensure main 32-bit top-down DIB matches the rendered frame size.
                let need_realloc = self
                    .main_dib
                    .as_ref()
                    .map_or(true, |d| d.width != frame.width || d.height != frame.height);
                if need_realloc {
                    self.main_dib = DibSurface::new(screen_dc, frame.width, frame.height);
                }

                let Some(main_dib) = self.main_dib.as_mut() else {
                    ReleaseDC(None, screen_dc);
                    return false;
                };

                // Copy tiny-skia premultiplied BGRA8 buffer into the DIB bits.
                let byte_len = (frame.width as usize) * (frame.height as usize) * 4;
                if frame.pixels_bgra.len() == byte_len {
                    std::ptr::copy_nonoverlapping(
                        frame.pixels_bgra.as_ptr(),
                        main_dib.bits,
                        byte_len,
                    );
                }

                // Composite crisp anti-aliased Segoe UI text onto the premultiplied BGRA8 buffer.
                if !frame.text_ops.is_empty() {
                    let need_scratch = self
                        .scratch_dib
                        .as_ref()
                        .map_or(true, |d| d.width != frame.width || d.height != frame.height);
                    if need_scratch {
                        self.scratch_dib = DibSurface::new(screen_dc, frame.width, frame.height);
                    }

                    if let Some(scratch_dib) = self.scratch_dib.as_mut() {
                        for op in &frame.text_ops {
                            draw_alpha_corrected_text(
                                main_dib,
                                scratch_dib,
                                &mut self.font_cache,
                                op,
                                self.dpi_scale,
                            );
                        }
                    }
                }

                // Bottom-center just above the taskbar on the active monitor's work area.
                let work = self.monitor_work;
                let phys_w = frame.width as i32;
                let phys_h = frame.height as i32;
                let x = work.left + ((work.right - work.left) - phys_w) / 2;
                let bottom_margin_px = (BOTTOM_MARGIN_LOGICAL * self.dpi_scale).round() as i32;
                let shadow_pad_px = (SHADOW_PAD * self.dpi_scale).round() as i32;
                let surface_bottom = work.bottom - bottom_margin_px + shadow_pad_px;
                let y = surface_bottom - phys_h;

                let pt_dst = POINT { x, y };
                let size = SIZE {
                    cx: phys_w,
                    cy: phys_h,
                };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };

                let presented = UpdateLayeredWindow(
                    self.hwnd,
                    screen_dc,
                    Some(&pt_dst),
                    Some(&size),
                    main_dib.hdc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .is_ok();

                ReleaseDC(None, screen_dc);
                presented
            }
        }

        fn logical_point(&self, lparam: LPARAM) -> (f32, f32) {
            let px = (lparam.0 & 0xFFFF) as i16 as f32;
            let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let inv = 1.0 / self.dpi_scale.max(0.5);
            (px * inv, py * inv)
        }

        fn on_mouse_move(&mut self, lparam: LPARAM) {
            if !self.tracking_mouse {
                unsafe {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent(&mut tme).is_ok() {
                        self.tracking_mouse = true;
                    }
                }
            }

            let (lx, ly) = self.logical_point(lparam);
            let inside = self.model.contains_point(lx, ly);
            let btn = self.model.hit_test(lx, ly);
            let changed = btn != self.hovered_button;
            self.hovered_button = btn;
            self.model.set_hovered(inside, btn);
            if changed {
                self.update_cursor();
                self.present_frame();
            }
        }

        fn on_mouse_leave(&mut self) {
            self.tracking_mouse = false;
            let changed = self.hovered_button.is_some();
            self.hovered_button = None;
            self.model.set_hovered(false, None);
            if changed {
                self.update_cursor();
                self.present_frame();
            }
        }

        fn on_lbutton_down(&mut self, lparam: LPARAM) {
            let (lx, ly) = self.logical_point(lparam);
            let inside = self.model.contains_point(lx, ly);
            let btn = self.model.hit_test(lx, ly);
            self.hovered_button = btn;
            self.model.set_hovered(inside, btn);
            self.pressed_button = btn;
            self.still_frame_shown = false;
            if btn.is_some() {
                unsafe {
                    SetCapture(self.hwnd);
                }
            }
        }

        fn on_lbutton_up(&mut self, lparam: LPARAM) {
            let pressed = self.pressed_button.take();
            unsafe {
                let _ = ReleaseCapture();
            }
            let Some(pressed_btn) = pressed else {
                return;
            };
            let (lx, ly) = self.logical_point(lparam);
            let hit = self.model.hit_test(lx, ly);
            if hit != Some(pressed_btn) {
                return;
            }
            self.activate_button(pressed_btn);
        }

        fn activate_button(&mut self, button: HudButton) {
            match button {
                HudButton::Cancel => {
                    (self.on_event)(YapEvent::Dismiss);
                }
                HudButton::Stop => {
                    (self.on_event)(YapEvent::Stop);
                }
                HudButton::Retry => {
                    self.model.set_busy();
                    self.present_frame();
                    (self.on_event)(YapEvent::Retry);
                }
                HudButton::Copy => {
                    if !self.model.is_copied() {
                        self.model.mark_copied();
                        self.present_frame();
                        (self.on_event)(YapEvent::CopyLast);
                    }
                }
                HudButton::Close => {
                    self.model.begin_hide();
                    self.report_visibility(false);
                    self.present_frame();
                    (self.on_event)(YapEvent::Dismiss);
                }
            }
        }

        fn update_cursor(&self) {
            unsafe {
                let id = if self.hovered_button.is_some() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                if let Ok(cursor) = LoadCursorW(None, id) {
                    SetCursor(cursor);
                }
            }
        }
    }

    impl Drop for HudWindowState {
        fn drop(&mut self) {
            self.stop_timer();
            self.destroyed.store(true, Ordering::Release);
        }
    }

    // -----------------------------------------------------------------------
    // Win32 Window Procedure
    // -----------------------------------------------------------------------

    unsafe extern "system" fn hud_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                let state_ptr = (*cs).lpCreateParams as *mut HudWindowState;
                if !state_ptr.is_null() {
                    (*state_ptr).hwnd = hwnd;
                    (*state_ptr).attached.store(true, Ordering::Release);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
                }
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut HudWindowState;
        if state_ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        match msg {
            WM_APP_HUD_CMD => {
                (*state_ptr).drain_commands();
                LRESULT(0)
            }
            WM_TIMER => {
                if wparam.0 == TIMER_ID {
                    (*state_ptr).on_timer();
                }
                LRESULT(0)
            }
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_SETCURSOR => {
                if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                    (*state_ptr).update_cursor();
                    LRESULT(1)
                } else {
                    DefWindowProcW(hwnd, msg, wparam, lparam)
                }
            }
            WM_MOUSEMOVE => {
                (*state_ptr).on_mouse_move(lparam);
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                (*state_ptr).on_mouse_leave();
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                (*state_ptr).on_lbutton_down(lparam);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                (*state_ptr).on_lbutton_up(lparam);
                LRESULT(0)
            }
            WM_CAPTURECHANGED => {
                (*state_ptr).pressed_button = None;
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(state_ptr));
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    // -----------------------------------------------------------------------
    // 32-bit Top-Down DIB Surface & Crisp Premultiplied GDI Text Compositor
    // -----------------------------------------------------------------------

    struct DibSurface {
        hdc: HDC,
        hbmp: HBITMAP,
        old_bmp: HGDIOBJ,
        bits: *mut u8,
        width: u32,
        height: u32,
    }

    impl DibSurface {
        unsafe fn new(screen_dc: HDC, width: u32, height: u32) -> Option<Self> {
            let width = width.max(1);
            let height = height.max(1);
            let hdc = CreateCompatibleDC(screen_dc);
            if hdc.is_invalid() {
                return None;
            }

            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width as i32,
                    biHeight: -(height as i32), // Top-down DIB
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };

            let mut bits_ptr: *mut c_void = std::ptr::null_mut();
            let hbmp = match CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
                Ok(b) if !b.is_invalid() && !bits_ptr.is_null() => b,
                _ => {
                    let _ = DeleteDC(hdc);
                    return None;
                }
            };

            let old_bmp = SelectObject(hdc, HGDIOBJ(hbmp.0));
            Some(Self {
                hdc,
                hbmp,
                old_bmp,
                bits: bits_ptr as *mut u8,
                width,
                height,
            })
        }
    }

    impl Drop for DibSurface {
        fn drop(&mut self) {
            unsafe {
                if !self.hdc.is_invalid() {
                    if !self.old_bmp.is_invalid() {
                        SelectObject(self.hdc, self.old_bmp);
                    }
                    if !self.hbmp.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(self.hbmp.0));
                    }
                    let _ = DeleteDC(self.hdc);
                }
            }
        }
    }

    struct FontCache {
        fonts: HashMap<(i32, bool), HFONT>,
    }

    impl FontCache {
        fn new() -> Self {
            Self {
                fonts: HashMap::new(),
            }
        }

        unsafe fn get_or_create(&mut self, px_height: i32, bold: bool) -> HFONT {
            let key = (px_height.max(6), bold);
            if let Some(&font) = self.fonts.get(&key) {
                return font;
            }
            let weight = if bold { FW_SEMIBOLD.0 } else { FW_NORMAL.0 } as i32;
            let hfont = CreateFontW(
                -key.0,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.0 as u32,
                OUT_DEFAULT_PRECIS.0 as u32,
                CLIP_DEFAULT_PRECIS.0 as u32,
                ANTIALIASED_QUALITY.0 as u32,
                (DEFAULT_PITCH.0 | FF_DONTCARE.0) as u32,
                w!("Segoe UI"),
            );
            if !hfont.is_invalid() {
                self.fonts.insert(key, hfont);
            }
            hfont
        }
    }

    impl Drop for FontCache {
        fn drop(&mut self) {
            unsafe {
                for (_, hfont) in self.fonts.drain() {
                    if !hfont.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(hfont.0));
                    }
                }
            }
        }
    }

    /// Renders white anti-aliased `Segoe UI` text onto a zeroed black region of `scratch_dib` to
    /// recover exact grayscale glyph coverage, then alpha-blends `op.color_rgba` into `main_dib`'s
    /// premultiplied BGRA8 buffer using Porter-Duff `source-over`.
    unsafe fn draw_alpha_corrected_text(
        main_dib: &mut DibSurface,
        scratch_dib: &mut DibSurface,
        font_cache: &mut FontCache,
        op: &TextDrawOp,
        dpi_scale: f32,
    ) {
        if op.text.is_empty() || op.color_rgba[3] == 0 {
            return;
        }

        let w = main_dib.width as i32;
        let h = main_dib.height as i32;
        let x0 = (op.rect.x.floor() as i32).clamp(0, w);
        let y0 = (op.rect.y.floor() as i32).clamp(0, h);
        let x1 = ((op.rect.x + op.rect.w).ceil() as i32).clamp(0, w);
        let y1 = ((op.rect.y + op.rect.h).ceil() as i32).clamp(0, h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }

        // Clear only the text bounding rectangle in scratch_dib.
        let stride = (scratch_dib.width as usize) * 4;
        let row_bytes = ((x1 - x0) as usize) * 4;
        for py in y0..y1 {
            let row_ptr = scratch_dib
                .bits
                .add((py as usize) * stride + (x0 as usize) * 4);
            std::ptr::write_bytes(row_ptr, 0, row_bytes);
        }

        let px_height = (op.font_size_pt * dpi_scale).round() as i32;
        let hfont = font_cache.get_or_create(px_height, op.bold);
        let old_font = SelectObject(scratch_dib.hdc, HGDIOBJ(hfont.0));
        SetBkMode(scratch_dib.hdc, TRANSPARENT);
        SetTextColor(scratch_dib.hdc, COLORREF(0x00FF_FFFF));

        let mut wide: Vec<u16> = op.text.encode_utf16().collect();
        let mut draw_rect = RECT {
            left: x0,
            top: y0,
            right: x1,
            bottom: y1,
        };
        let align_flag = if op.align_center { DT_CENTER } else { DT_LEFT };
        let flags: DRAW_TEXT_FORMAT =
            DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | align_flag;
        let _ = DrawTextW(scratch_dib.hdc, &mut wide, &mut draw_rect, flags);
        SelectObject(scratch_dib.hdc, old_font);
        let _ = GdiFlush();

        let src_r = op.color_rgba[0] as u32;
        let src_g = op.color_rgba[1] as u32;
        let src_b = op.color_rgba[2] as u32;
        let src_a = op.color_rgba[3] as u32;

        for py in y0..y1 {
            let row_offset = (py as usize) * stride;
            for px in x0..x1 {
                let off = row_offset + (px as usize) * 4;
                // Grayscale antialiasing writes equal R=G=B coverage on black background.
                let cov = *scratch_dib.bits.add(off + 1) as u32;
                if cov == 0 {
                    continue;
                }
                let sa = (cov * src_a + 127) / 255;
                if sa == 0 {
                    continue;
                }
                let sb = (src_b * sa + 127) / 255;
                let sg = (src_g * sa + 127) / 255;
                let sr = (src_r * sa + 127) / 255;
                let inv_sa = 255 - sa;

                let dst_ptr = main_dib.bits.add(off);
                let db = *dst_ptr as u32;
                let dg = *dst_ptr.add(1) as u32;
                let dr = *dst_ptr.add(2) as u32;
                let da = *dst_ptr.add(3) as u32;

                *dst_ptr = (sb + (db * inv_sa + 127) / 255).min(255) as u8;
                *dst_ptr.add(1) = (sg + (dg * inv_sa + 127) / 255).min(255) as u8;
                *dst_ptr.add(2) = (sr + (dr * inv_sa + 127) / 255).min(255) as u8;
                *dst_ptr.add(3) = (sa + (da * inv_sa + 127) / 255).min(255) as u8;
            }
        }
    }
}
