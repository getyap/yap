#![cfg(windows)]

use std::cell::RefCell;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    COLORREF, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, DeleteObject, GetMonitorInfoW, GetSysColor, GetSysColorBrush, InvalidateRect,
    MonitorFromPoint, SetBkMode, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
    COLOR_GRAYTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, DEFAULT_CHARSET, DEFAULT_PITCH, FF_SWISS,
    FW_BOLD, FW_NORMAL, FW_SEMIBOLD, HBRUSH, HDC, HFONT, HGDIOBJ, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY, OUT_DEFAULT_PRECIS, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, BST_CHECKED, BST_UNCHECKED, EM_SETCUEBANNER, ICC_STANDARD_CLASSES,
    ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, NMHDR, TCIF_TEXT, TCITEMW, TCM_GETCURSEL, TCM_INSERTITEMW,
    TCM_SETCURSEL, TCN_SELCHANGE, TCS_FOCUSNEVER, TCS_TABS, WC_TABCONTROLW,
};
use windows::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    EnableWindow, GetKeyState, MapVirtualKeyW, SetFocus, MAPVK_VSC_TO_VK_EX, VK_CONTROL,
    VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IsWindowVisible, LoadIconW, LoadImageW, MessageBoxW, MoveWindow,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, BM_GETCHECK, BM_SETCHECK, BN_CLICKED, BS_AUTOCHECKBOX,
    BS_DEFPUSHBUTTON, BS_PUSHBUTTON, CBN_SELCHANGE, CBS_DROPDOWNLIST, CB_ADDSTRING, CB_GETCURSEL,
    CB_RESETCONTENT, CB_SETCURSEL, EN_CHANGE, EN_KILLFOCUS, EN_SETFOCUS, ES_AUTOHSCROLL,
    ES_AUTOVSCROLL, ES_MULTILINE, ES_READONLY, ES_WANTRETURN, GWLP_USERDATA, HICON, HMENU,
    ICON_BIG, ICON_SMALL, IDI_APPLICATION, IDYES, IMAGE_ICON, LBN_DBLCLK, LBN_SELCHANGE,
    LBS_NOINTEGRALHEIGHT, LBS_NOTIFY, LB_ADDSTRING, LB_GETCURSEL, LB_RESETCONTENT, LB_SETCURSEL,
    LR_DEFAULTCOLOR, LR_DEFAULTSIZE, LR_SHARED, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO,
    MINMAXINFO, SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_CLOSE, WM_COMMAND, WM_CTLCOLORBTN, WM_CTLCOLORSTATIC, WM_DPICHANGED,
    WM_GETMINMAXINFO, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_NOTIFY, WM_SETFONT, WM_SETICON,
    WM_SETTINGCHANGE, WM_SIZE, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_BORDER, WS_CAPTION,
    WS_CHILD, WS_CLIPCHILDREN, WS_EX_CLIENTEDGE, WS_MINIMIZEBOX, WS_OVERLAPPED,
    WS_OVERLAPPEDWINDOW, WS_SYSMENU, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
};
use yap_core::config::AppConfig;
use yap_core::history::HistoryEntry;
use yap_core::local_asr::{self, TranscriptionModelId};
use yap_core::shortcut::{ModifierFlags, ShortcutBinding};

use crate::audio::AudioInputDevice;
use crate::paths;
use crate::test_seams;
use crate::tray::autostart;
use crate::ui_proto::MainTab;
use crate::updater::{self, UpdateState, CURRENT_VERSION};

const MAIN_CLASS_NAME: PCWSTR = w!("YapMainWindow");
const ONBOARDING_CLASS_NAME: PCWSTR = w!("YapOnboardingWindow");
const GITHUB_URL: &str = "https://github.com/getyap/yap";

const SS_LEFT_STYLE: u32 = 0x0000_0000;
const SS_CENTER_STYLE: u32 = 0x0000_0001;
const SS_NOPREFIX_STYLE: u32 = 0x0000_0080;

// Control IDs - Main Window
const IDC_TAB: usize = 100;

// History tab
const IDC_HIST_SEARCH: usize = 201;
const IDC_HIST_LIST: usize = 202;
const IDC_HIST_EMPTY: usize = 203;
const IDC_HIST_PREVIEW: usize = 204;
const IDC_HIST_PLAY: usize = 205;
const IDC_HIST_COPY: usize = 206;
const IDC_HIST_REVEAL: usize = 207;
const IDC_HIST_DELETE: usize = 208;

// Settings tab
const IDC_SET_HDR_SHORTCUTS: usize = 300;
const IDC_SET_PTT_LABEL: usize = 301;
const IDC_SET_PTT_BTN: usize = 302;
const IDC_SET_PTT_CLEAR: usize = 303;
const IDC_SET_HF_LABEL: usize = 304;
const IDC_SET_HF_BTN: usize = 305;
const IDC_SET_HF_CLEAR: usize = 306;
const IDC_SET_PASTE_LABEL: usize = 307;
const IDC_SET_PASTE_BTN: usize = 308;
const IDC_SET_PASTE_RESET: usize = 309;
const IDC_SET_SHORTCUT_HINT: usize = 310;
const IDC_SET_HDR_AUDIO: usize = 311;
const IDC_SET_MIC_LABEL: usize = 312;
const IDC_SET_MIC_COMBO: usize = 313;
const IDC_SET_MIC_REFRESH: usize = 314;
const IDC_SET_CHK_AUTOSTART: usize = 320;
const IDC_SET_CHK_SOUNDS: usize = 321;
const IDC_SET_CHK_MUTE: usize = 322;
const IDC_SET_CHK_SMART: usize = 323;
const IDC_SET_CHK_CONFIRM_DEL: usize = 324;

// Models tab
const IDC_MODELS_LABEL: usize = 350;
const IDC_MODELS_COMBO: usize = 351;
const IDC_MODELS_HINT: usize = 352;

// About tab
const IDC_ABOUT_TITLE: usize = 401;
const IDC_ABOUT_VERSION: usize = 402;
const IDC_ABOUT_DESC: usize = 403;
const IDC_ABOUT_CHECK_BTN: usize = 404;
const IDC_ABOUT_STATUS: usize = 405;
const IDC_ABOUT_INSTALL_BTN: usize = 406;
const IDC_ABOUT_GITHUB_BTN: usize = 407;
const IDC_ABOUT_LICENSE: usize = 408;

// Onboarding window
const IDC_ONB_TITLE: usize = 501;
const IDC_ONB_SUBTITLE: usize = 502;
const IDC_ONB_INSTR: usize = 503;
const IDC_ONB_TEST_LABEL: usize = 504;
const IDC_ONB_TEST_EDIT: usize = 505;
const IDC_ONB_SETTINGS_BTN: usize = 506;
const IDC_ONB_START_BTN: usize = 507;

impl MainTab {
    fn index(self) -> i32 {
        match self {
            MainTab::History => 0,
            MainTab::Models => 1,
            MainTab::Settings => 2,
            MainTab::About => 3,
        }
    }

    fn from_index(idx: i32) -> Self {
        match idx {
            1 => MainTab::Models,
            2 => MainTab::Settings,
            3 => MainTab::About,
            _ => MainTab::History,
        }
    }

    fn window_title(self) -> &'static str {
        match self {
            MainTab::History => "Yap \u{2014} History",
            MainTab::Models => "Yap \u{2014} Models",
            MainTab::Settings => "Yap \u{2014} Settings",
            MainTab::About => "Yap \u{2014} About",
        }
    }
}

#[derive(Debug, Clone)]
pub enum UiAction {
    ConfigChanged(AppConfig),
    ShortcutCaptureChanged(bool),
    RefreshDevices,
    PlayAudio(PathBuf),
    StopAudio,
    CopyText(String),
    DeleteHistory(String),
    ExportAudio { id: String, dest: PathBuf },
    DownloadModel {
        id: TranscriptionModelId,
        select_when_ready: bool,
    },
    CancelModelDownload(TranscriptionModelId),
    DeleteModel(TranscriptionModelId),
    CancelCleanupDownload,
    DeleteCleanupModel,
    CheckForUpdates,
    InstallUpdate,
    LaunchAtLoginChanged(bool),
    OnboardingCompleted { open_settings: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShortcutTarget {
    PushToTalk,
    HandsFree,
    PasteLast,
}

#[derive(Default)]
struct Fonts {
    dpi: u32,
    body: HFONT,
    section: HFONT,
    title: HFONT,
    hero: HFONT,
}

impl Fonts {
    unsafe fn ensure(&mut self, dpi: u32) {
        let dpi = if dpi == 0 { 96 } else { dpi };
        if self.dpi == dpi && !self.body.0.is_null() {
            return;
        }
        self.destroy();
        self.dpi = dpi;
        self.body = create_segoe_font(dpi, 9, FW_NORMAL.0 as i32);
        self.section = create_segoe_font(dpi, 10, FW_SEMIBOLD.0 as i32);
        self.title = create_segoe_font(dpi, 16, FW_BOLD.0 as i32);
        self.hero = create_segoe_font(dpi, 20, FW_BOLD.0 as i32);
    }

    unsafe fn destroy(&mut self) {
        for f in [&mut self.body, &mut self.section, &mut self.title, &mut self.hero] {
            if !f.0.is_null() {
                let _ = DeleteObject(HGDIOBJ(f.0));
                *f = HFONT::default();
            }
        }
        self.dpi = 0;
    }
}

#[derive(Default)]
struct MainControls {
    tab: HWND,
    // History
    hist_search: HWND,
    hist_list: HWND,
    hist_empty: HWND,
    hist_preview: HWND,
    hist_play: HWND,
    hist_copy: HWND,
    hist_reveal: HWND,
    hist_delete: HWND,
    // Settings
    set_hdr_shortcuts: HWND,
    set_ptt_label: HWND,
    set_ptt_btn: HWND,
    set_ptt_clear: HWND,
    set_hf_label: HWND,
    set_hf_btn: HWND,
    set_hf_clear: HWND,
    set_paste_label: HWND,
    set_paste_btn: HWND,
    set_paste_reset: HWND,
    set_shortcut_hint: HWND,
    set_hdr_audio: HWND,
    set_mic_label: HWND,
    set_mic_combo: HWND,
    set_mic_refresh: HWND,
    set_chk_autostart: HWND,
    set_chk_sounds: HWND,
    set_chk_mute: HWND,
    set_chk_smart: HWND,
    set_chk_confirm_del: HWND,
    // Models
    models_label: HWND,
    models_combo: HWND,
    models_hint: HWND,
    // About
    about_title: HWND,
    about_version: HWND,
    about_desc: HWND,
    about_check_btn: HWND,
    about_status: HWND,
    about_install_btn: HWND,
    about_github_btn: HWND,
    about_license: HWND,
}

#[derive(Default)]
struct OnboardingControls {
    title: HWND,
    subtitle: HWND,
    instructions: HWND,
    test_label: HWND,
    test_edit: HWND,
    settings_btn: HWND,
    start_btn: HWND,
}

struct UiInner {
    on_action: Box<dyn Fn(UiAction) + Send + Sync>,
    config: AppConfig,
    history: Vec<HistoryEntry>,
    filtered_indices: Vec<usize>,
    search_query: String,
    selected_history_id: Option<String>,
    playing_id: Option<String>,
    devices: Vec<AudioInputDevice>,
    /// Rows of the Models tab.
    model_choices: Vec<TranscriptionModelId>,
    update_state: UpdateState,
    active_tab: MainTab,
    capture_target: Option<ShortcutTarget>,
    pending_modifier_vk: Option<u16>,
    updating_controls: bool,
    onboarding_placeholder_active: bool,

    main_hwnd: HWND,
    main_ctrls: MainControls,
    main_fonts: Fonts,

    onb_hwnd: HWND,
    onb_ctrls: OnboardingControls,
    onb_fonts: Fonts,

    classes_registered: bool,
}

pub struct UiWindows {
    inner: Rc<RefCell<UiInner>>,
}

impl UiWindows {
    pub fn new(config: AppConfig, on_action: Box<dyn Fn(UiAction) + Send + Sync>) -> Self {
        let inner = Rc::new(RefCell::new(UiInner {
            on_action,
            config,
            history: Vec::new(),
            filtered_indices: Vec::new(),
            search_query: String::new(),
            selected_history_id: None,
            playing_id: None,
            devices: Vec::new(),
            model_choices: Vec::new(),
            update_state: UpdateState::Idle,
            active_tab: MainTab::History,
            capture_target: None,
            pending_modifier_vk: None,
            updating_controls: false,
            onboarding_placeholder_active: true,
            main_hwnd: HWND::default(),
            main_ctrls: MainControls::default(),
            main_fonts: Fonts::default(),
            onb_hwnd: HWND::default(),
            onb_ctrls: OnboardingControls::default(),
            onb_fonts: Fonts::default(),
            classes_registered: false,
        }));
        Self { inner }
    }

    pub fn open_main(&mut self, tab: Option<MainTab>) {
        if let Some(t) = tab {
            self.inner.borrow_mut().active_tab = t;
        }
        ensure_main_window(&self.inner);
        let (hwnd, active_tab, tab_ctrl) = {
            let st = self.inner.borrow();
            (st.main_hwnd, st.active_tab, st.main_ctrls.tab)
        };
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            apply_dark_titlebar(hwnd);
            SendMessageW(
                tab_ctrl,
                TCM_SETCURSEL,
                WPARAM(active_tab.index() as usize),
                LPARAM(0),
            );
            set_window_text(hwnd, active_tab.window_title());
        }
        sync_all_main_views(&self.inner);
        update_tab_visibility(&self.inner);
        layout_main_window(&self.inner);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    /// Whether the main window is on screen. Closing it only hides it.
    pub fn is_main_open(&self) -> bool {
        let hwnd = self.inner.borrow().main_hwnd;
        !hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd) }.as_bool()
    }

    pub fn open_onboarding(&mut self) {
        ensure_onboarding_window(&self.inner);
        let hwnd = self.inner.borrow().onb_hwnd;
        if hwnd.0.is_null() {
            return;
        }
        unsafe {
            apply_dark_titlebar(hwnd);
        }
        sync_onboarding_view(&self.inner);
        layout_onboarding_window(&self.inner);
        unsafe {
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }

    pub fn set_history(&mut self, entries: Vec<HistoryEntry>) {
        {
            let mut st = self.inner.borrow_mut();
            st.history = entries;
        }
        if !self.inner.borrow().main_hwnd.0.is_null() {
            sync_history_view(&self.inner);
        }
    }

    pub fn set_devices(&mut self, devices: Vec<AudioInputDevice>) {
        {
            let mut st = self.inner.borrow_mut();
            st.devices = devices;
        }
        if !self.inner.borrow().main_hwnd.0.is_null() {
            sync_settings_devices(&self.inner);
        }
    }

    pub fn set_config(&mut self, config: AppConfig) {
        {
            let mut st = self.inner.borrow_mut();
            st.config = config;
        }
        if !self.inner.borrow().main_hwnd.0.is_null() {
            sync_settings_controls(&self.inner);
            sync_models_view(&self.inner);
            sync_history_empty_label(&self.inner);
        }
        if !self.inner.borrow().onb_hwnd.0.is_null() {
            sync_onboarding_view(&self.inner);
        }
    }

    pub fn set_update_state(&mut self, state: UpdateState) {
        {
            let mut st = self.inner.borrow_mut();
            st.update_state = state;
        }
        if !self.inner.borrow().main_hwnd.0.is_null() {
            sync_about_view(&self.inner);
        }
    }

    pub fn set_playing_id(&mut self, id: Option<String>) {
        {
            let mut st = self.inner.borrow_mut();
            st.playing_id = id;
        }
        if !self.inner.borrow().main_hwnd.0.is_null() {
            sync_history_buttons(&self.inner);
        }
    }

    /// Closes the windows the way the user does, which keeps them for the next time.
    pub fn hide_all(&self) {
        let (main, onboarding) = {
            let st = self.inner.borrow();
            (st.main_hwnd, st.onb_hwnd)
        };
        for hwnd in [main, onboarding] {
            if !hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
                unsafe { SendMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
        }
    }

    pub fn close_all(&mut self) {
        stop_shortcut_capture(&self.inner);
        let (main_hwnd, onb_hwnd) = {
            let mut st = self.inner.borrow_mut();
            let m = st.main_hwnd;
            let o = st.onb_hwnd;
            st.main_hwnd = HWND::default();
            st.onb_hwnd = HWND::default();
            (m, o)
        };
        unsafe {
            if !main_hwnd.0.is_null() {
                let ptr = SetWindowLongPtrW(main_hwnd, GWLP_USERDATA, 0) as *const RefCell<UiInner>;
                let _ = DestroyWindow(main_hwnd);
                if !ptr.is_null() {
                    drop(Rc::from_raw(ptr));
                }
            }
            if !onb_hwnd.0.is_null() {
                let ptr = SetWindowLongPtrW(onb_hwnd, GWLP_USERDATA, 0) as *const RefCell<UiInner>;
                let _ = DestroyWindow(onb_hwnd);
                if !ptr.is_null() {
                    drop(Rc::from_raw(ptr));
                }
            }
            let mut st = self.inner.borrow_mut();
            st.main_fonts.destroy();
            st.onb_fonts.destroy();
        }
    }
}

impl Drop for UiWindows {
    fn drop(&mut self) {
        self.close_all();
    }
}

fn ensure_classes_registered(inner: &Rc<RefCell<UiInner>>, hinstance: HMODULE) {
    if inner.borrow().classes_registered {
        return;
    }
    unsafe {
        let controls = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_STANDARD_CLASSES | ICC_TAB_CLASSES,
        };
        let _ = InitCommonControlsEx(&controls);
        let icon = load_app_icon(hinstance);
        let bg = GetSysColorBrush(COLOR_WINDOW);

        let wc_main = WNDCLASSW {
            lpfnWndProc: Some(main_wnd_proc),
            hInstance: hinstance.into(),
            hIcon: icon,
            hbrBackground: bg,
            lpszClassName: MAIN_CLASS_NAME,
            ..Default::default()
        };
        RegisterClassW(&wc_main);

        let wc_onb = WNDCLASSW {
            lpfnWndProc: Some(onboarding_wnd_proc),
            hInstance: hinstance.into(),
            hIcon: icon,
            hbrBackground: bg,
            lpszClassName: ONBOARDING_CLASS_NAME,
            ..Default::default()
        };
        RegisterClassW(&wc_onb);
    }
    inner.borrow_mut().classes_registered = true;
}

fn ensure_main_window(inner: &Rc<RefCell<UiInner>>) {
    if !inner.borrow().main_hwnd.0.is_null() {
        return;
    }
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    ensure_classes_registered(inner, hinstance);

    let style = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;
    let (win_x, win_y, win_w, win_h) = centered_window_rect(520, 560, style, WINDOW_EX_STYLE(0));

    let title = inner.borrow().active_tab.window_title();
    let wide_title = to_wide_null(title);

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            MAIN_CLASS_NAME,
            PCWSTR(wide_title.as_ptr()),
            style,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            hinstance,
            None,
        )
    }) else {
        return;
    };

    unsafe {
        let raw = Rc::into_raw(inner.clone());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        let icon = load_app_icon(hinstance);
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
        SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_SMALL as usize),
            LPARAM(icon.0 as isize),
        );
        apply_dark_titlebar(hwnd);
    }

    let ctrls = unsafe { create_main_controls(hwnd, hinstance) };
    {
        let mut st = inner.borrow_mut();
        st.main_hwnd = hwnd;
        st.main_ctrls = ctrls;
        let dpi = window_dpi(hwnd);
        unsafe {
            st.main_fonts.ensure(dpi);
        }
    }
    apply_main_fonts(inner);
    sync_all_main_views(inner);
    update_tab_visibility(inner);
    layout_main_window(inner);
}

unsafe fn create_main_controls(hwnd: HWND, hinstance: HMODULE) -> MainControls {
    let mut c = MainControls::default();

    // Tab control
    c.tab = create_child(
        WINDOW_EX_STYLE(0),
        WC_TABCONTROLW,
        "",
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(TCS_TABS | TCS_FOCUSNEVER),
        hwnd,
        IDC_TAB,
        hinstance,
    );
    insert_tab(c.tab, 0, "History");
    insert_tab(c.tab, 1, "Models");
    insert_tab(c.tab, 2, "Settings");
    insert_tab(c.tab, 3, "About");

    // --- History controls ---
    c.hist_search = create_child(
        WS_EX_CLIENTEDGE,
        w!("EDIT"),
        "",
        WS_CHILD | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        hwnd,
        IDC_HIST_SEARCH,
        hinstance,
    );
    let cue = to_wide_null("Search transcriptions\u{2026}");
    SendMessageW(
        c.hist_search,
        EM_SETCUEBANNER,
        WPARAM(1),
        LPARAM(cue.as_ptr() as isize),
    );

    c.hist_list = create_child(
        WS_EX_CLIENTEDGE,
        w!("LISTBOX"),
        "",
        WS_CHILD
            | WS_VSCROLL
            | WS_TABSTOP
            | WINDOW_STYLE((LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32),
        hwnd,
        IDC_HIST_LIST,
        hinstance,
    );

    c.hist_empty = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        "No transcriptions yet.",
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_HIST_EMPTY,
        hinstance,
    );

    c.hist_preview = create_child(
        WS_EX_CLIENTEDGE,
        w!("EDIT"),
        "",
        WS_CHILD
            | WS_VSCROLL
            | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_READONLY) as u32),
        hwnd,
        IDC_HIST_PREVIEW,
        hinstance,
    );

    c.hist_play = create_button(hwnd, IDC_HIST_PLAY, "Play", false, hinstance);
    c.hist_copy = create_button(hwnd, IDC_HIST_COPY, "Copy", false, hinstance);
    c.hist_reveal = create_button(hwnd, IDC_HIST_REVEAL, "Reveal in Explorer", false, hinstance);
    c.hist_delete = create_button(hwnd, IDC_HIST_DELETE, "Delete", false, hinstance);

    // --- Settings controls ---
    c.set_hdr_shortcuts = create_label(hwnd, IDC_SET_HDR_SHORTCUTS, "Dictation Shortcuts", hinstance);
    c.set_ptt_label = create_label(hwnd, IDC_SET_PTT_LABEL, "Push-to-Talk (hold):", hinstance);
    c.set_ptt_btn = create_button(hwnd, IDC_SET_PTT_BTN, "Right Ctrl", false, hinstance);
    c.set_ptt_clear = create_button(hwnd, IDC_SET_PTT_CLEAR, "Clear", false, hinstance);

    c.set_hf_label = create_label(hwnd, IDC_SET_HF_LABEL, "Hands-Free (toggle):", hinstance);
    c.set_hf_btn = create_button(hwnd, IDC_SET_HF_BTN, "Ctrl+Space", false, hinstance);
    c.set_hf_clear = create_button(hwnd, IDC_SET_HF_CLEAR, "Clear", false, hinstance);

    c.set_paste_label =
        create_label(hwnd, IDC_SET_PASTE_LABEL, "Paste Last Transcription:", hinstance);
    c.set_paste_btn = create_button(hwnd, IDC_SET_PASTE_BTN, "Ctrl+Alt+V", false, hinstance);
    c.set_paste_reset = create_button(hwnd, IDC_SET_PASTE_RESET, "Reset", false, hinstance);

    c.set_shortcut_hint = create_label(
        hwnd,
        IDC_SET_SHORTCUT_HINT,
        "Click a shortcut button and press a key or solo modifier. Press Esc to cancel.",
        hinstance,
    );

    c.set_hdr_audio = create_label(hwnd, IDC_SET_HDR_AUDIO, "Audio && Behavior", hinstance);
    c.set_mic_label = create_label(hwnd, IDC_SET_MIC_LABEL, "Microphone:", hinstance);
    c.set_mic_combo = create_child(
        WINDOW_EX_STYLE(0),
        w!("COMBOBOX"),
        "",
        WS_CHILD | WS_VSCROLL | WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        hwnd,
        IDC_SET_MIC_COMBO,
        hinstance,
    );
    c.set_mic_refresh = create_button(hwnd, IDC_SET_MIC_REFRESH, "Refresh", false, hinstance);

    c.set_chk_autostart = create_checkbox(
        hwnd,
        IDC_SET_CHK_AUTOSTART,
        "Launch Yap at Windows login",
        hinstance,
    );
    c.set_chk_sounds = create_checkbox(
        hwnd,
        IDC_SET_CHK_SOUNDS,
        "Play subtle start/stop sound effects",
        hinstance,
    );
    c.set_chk_mute = create_checkbox(
        hwnd,
        IDC_SET_CHK_MUTE,
        "Mute system audio while dictating",
        hinstance,
    );
    c.set_chk_smart = create_checkbox(
        hwnd,
        IDC_SET_CHK_SMART,
        "Smart cursor spacing && capitalization",
        hinstance,
    );
    c.set_chk_confirm_del = create_checkbox(
        hwnd,
        IDC_SET_CHK_CONFIRM_DEL,
        "Confirm before deleting history entries",
        hinstance,
    );

    // --- Models controls ---
    c.models_label = create_label(hwnd, IDC_MODELS_LABEL, "Transcribe with:", hinstance);
    c.models_combo = create_child(
        WINDOW_EX_STYLE(0),
        w!("COMBOBOX"),
        "",
        WS_CHILD | WS_VSCROLL | WS_TABSTOP | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
        hwnd,
        IDC_MODELS_COMBO,
        hinstance,
    );
    c.models_hint = create_label(
        hwnd,
        IDC_MODELS_HINT,
        "Yap Cloud needs an internet connection. Models on this PC work offline. Downloading \
         them needs Yap's full window, so reinstall Yap if only this one opens.",
        hinstance,
    );

    // --- About controls ---
    c.about_title = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        "Yap",
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_ABOUT_TITLE,
        hinstance,
    );
    let ver_str = format!("v{CURRENT_VERSION}");
    c.about_version = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        &ver_str,
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_ABOUT_VERSION,
        hinstance,
    );
    c.about_desc = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        "Lightweight native dictation app",
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_ABOUT_DESC,
        hinstance,
    );
    c.about_check_btn =
        create_button(hwnd, IDC_ABOUT_CHECK_BTN, "Check for Updates", false, hinstance);
    c.about_status = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        "",
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_ABOUT_STATUS,
        hinstance,
    );
    c.about_install_btn =
        create_button(hwnd, IDC_ABOUT_INSTALL_BTN, "Install Update", true, hinstance);
    c.about_github_btn =
        create_button(hwnd, IDC_ABOUT_GITHUB_BTN, "Open GitHub", false, hinstance);
    c.about_license = create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        "MIT License \u{2022} github.com/getyap/yap",
        WS_CHILD | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
        hwnd,
        IDC_ABOUT_LICENSE,
        hinstance,
    );

    c
}

fn ensure_onboarding_window(inner: &Rc<RefCell<UiInner>>) {
    if !inner.borrow().onb_hwnd.0.is_null() {
        return;
    }
    let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
        return;
    };
    ensure_classes_registered(inner, hinstance);

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    let (win_x, win_y, win_w, win_h) = centered_window_rect(440, 460, style, WINDOW_EX_STYLE(0));

    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            ONBOARDING_CLASS_NAME,
            w!("Welcome to Yap"),
            style,
            win_x,
            win_y,
            win_w,
            win_h,
            None,
            None,
            hinstance,
            None,
        )
    }) else {
        return;
    };

    unsafe {
        let raw = Rc::into_raw(inner.clone());
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize);
        let icon = load_app_icon(hinstance);
        SendMessageW(hwnd, WM_SETICON, WPARAM(ICON_BIG as usize), LPARAM(icon.0 as isize));
        SendMessageW(
            hwnd,
            WM_SETICON,
            WPARAM(ICON_SMALL as usize),
            LPARAM(icon.0 as isize),
        );
        apply_dark_titlebar(hwnd);
    }

    let ctrls = unsafe {
        OnboardingControls {
            title: create_child(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                "Welcome to Yap",
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
                hwnd,
                IDC_ONB_TITLE,
                hinstance,
            ),
            subtitle: create_child(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                "Lightweight voice dictation anywhere on Windows.",
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTER_STYLE | SS_NOPREFIX_STYLE),
                hwnd,
                IDC_ONB_SUBTITLE,
                hinstance,
            ),
            instructions: create_child(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                "",
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT_STYLE | SS_NOPREFIX_STYLE),
                hwnd,
                IDC_ONB_INSTR,
                hinstance,
            ),
            test_label: create_child(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                "Try dictating right here:",
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_LEFT_STYLE | SS_NOPREFIX_STYLE),
                hwnd,
                IDC_ONB_TEST_LABEL,
                hinstance,
            ),
            test_edit: create_child(
                WS_EX_CLIENTEDGE,
                w!("EDIT"),
                "",
                WS_CHILD
                    | WS_VISIBLE
                    | WS_VSCROLL
                    | WS_TABSTOP
                    | WS_BORDER
                    | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
                hwnd,
                IDC_ONB_TEST_EDIT,
                hinstance,
            ),
            settings_btn: create_button(hwnd, IDC_ONB_SETTINGS_BTN, "Open Settings", false, hinstance),
            start_btn: create_button(hwnd, IDC_ONB_START_BTN, "Get Started", true, hinstance),
        }
    };
    unsafe {
        let _ = ShowWindow(ctrls.settings_btn, SW_SHOW);
        let _ = ShowWindow(ctrls.start_btn, SW_SHOW);
    }

    {
        let mut st = inner.borrow_mut();
        st.onb_hwnd = hwnd;
        st.onb_ctrls = ctrls;
        st.onboarding_placeholder_active = true;
        let dpi = window_dpi(hwnd);
        unsafe {
            st.onb_fonts.ensure(dpi);
        }
    }
    apply_onboarding_fonts(inner);
    sync_onboarding_view(inner);
    layout_onboarding_window(inner);
}

fn apply_main_fonts(inner: &Rc<RefCell<UiInner>>) {
    let models = models_controls(inner);
    let (body, section, hero, c) = {
        let st = inner.borrow();
        (
            st.main_fonts.body,
            st.main_fonts.section,
            st.main_fonts.hero,
            (
                st.main_ctrls.tab,
                st.main_ctrls.hist_search,
                st.main_ctrls.hist_list,
                st.main_ctrls.hist_empty,
                st.main_ctrls.hist_preview,
                st.main_ctrls.hist_play,
                st.main_ctrls.hist_copy,
                st.main_ctrls.hist_reveal,
                st.main_ctrls.hist_delete,
                st.main_ctrls.set_hdr_shortcuts,
                st.main_ctrls.set_ptt_label,
                st.main_ctrls.set_ptt_btn,
                st.main_ctrls.set_ptt_clear,
                st.main_ctrls.set_hf_label,
                st.main_ctrls.set_hf_btn,
                st.main_ctrls.set_hf_clear,
                st.main_ctrls.set_paste_label,
                st.main_ctrls.set_paste_btn,
                st.main_ctrls.set_paste_reset,
                st.main_ctrls.set_shortcut_hint,
                st.main_ctrls.set_hdr_audio,
                st.main_ctrls.set_mic_label,
                st.main_ctrls.set_mic_combo,
                st.main_ctrls.set_mic_refresh,
                st.main_ctrls.set_chk_autostart,
                st.main_ctrls.set_chk_sounds,
                st.main_ctrls.set_chk_mute,
                st.main_ctrls.set_chk_smart,
                st.main_ctrls.set_chk_confirm_del,
                st.main_ctrls.about_title,
                st.main_ctrls.about_version,
                st.main_ctrls.about_desc,
                st.main_ctrls.about_check_btn,
                st.main_ctrls.about_status,
                st.main_ctrls.about_install_btn,
                st.main_ctrls.about_github_btn,
                st.main_ctrls.about_license,
            ),
        )
    };
    unsafe {
        let body_ctrls = [
            c.0, c.1, c.2, c.3, c.4, c.5, c.6, c.7, c.8, c.10, c.11, c.12, c.13, c.14, c.15, c.16,
            c.17, c.18, c.19, c.21, c.22, c.23, c.24, c.25, c.26, c.27, c.28, c.30, c.31, c.32,
            c.33, c.34, c.35, c.36,
        ];
        for h in body_ctrls {
            set_font(h, body);
        }
        for h in models {
            set_font(h, body);
        }
        set_font(c.9, section);
        set_font(c.20, section);
        set_font(c.29, hero);
    }
}

fn apply_onboarding_fonts(inner: &Rc<RefCell<UiInner>>) {
    let (body, section, title, h_title, h_sub, h_instr, h_lbl, h_edit, h_set, h_start) = {
        let st = inner.borrow();
        (
            st.onb_fonts.body,
            st.onb_fonts.section,
            st.onb_fonts.title,
            st.onb_ctrls.title,
            st.onb_ctrls.subtitle,
            st.onb_ctrls.instructions,
            st.onb_ctrls.test_label,
            st.onb_ctrls.test_edit,
            st.onb_ctrls.settings_btn,
            st.onb_ctrls.start_btn,
        )
    };
    unsafe {
        set_font(h_title, title);
        set_font(h_sub, body);
        set_font(h_instr, body);
        set_font(h_lbl, section);
        set_font(h_edit, body);
        set_font(h_set, body);
        set_font(h_start, body);
    }
}

fn models_controls(inner: &Rc<RefCell<UiInner>>) -> [HWND; 3] {
    let st = inner.borrow();
    let c = &st.main_ctrls;
    [c.models_label, c.models_combo, c.models_hint]
}

fn update_tab_visibility(inner: &Rc<RefCell<UiInner>>) {
    let models = models_controls(inner);
    let (tab, is_hist_empty, update_available, ctrls) = {
        let st = inner.borrow();
        let is_empty = st.filtered_indices.is_empty();
        let avail = matches!(st.update_state, UpdateState::Available(_));
        (
            st.active_tab,
            is_empty,
            avail,
            (
                // History
                [
                    st.main_ctrls.hist_search,
                    st.main_ctrls.hist_list,
                    st.main_ctrls.hist_empty,
                    st.main_ctrls.hist_preview,
                    st.main_ctrls.hist_play,
                    st.main_ctrls.hist_copy,
                    st.main_ctrls.hist_reveal,
                    st.main_ctrls.hist_delete,
                ],
                // Settings
                [
                    st.main_ctrls.set_hdr_shortcuts,
                    st.main_ctrls.set_ptt_label,
                    st.main_ctrls.set_ptt_btn,
                    st.main_ctrls.set_ptt_clear,
                    st.main_ctrls.set_hf_label,
                    st.main_ctrls.set_hf_btn,
                    st.main_ctrls.set_hf_clear,
                    st.main_ctrls.set_paste_label,
                    st.main_ctrls.set_paste_btn,
                    st.main_ctrls.set_paste_reset,
                    st.main_ctrls.set_shortcut_hint,
                    st.main_ctrls.set_hdr_audio,
                    st.main_ctrls.set_mic_label,
                    st.main_ctrls.set_mic_combo,
                    st.main_ctrls.set_mic_refresh,
                    st.main_ctrls.set_chk_autostart,
                    st.main_ctrls.set_chk_sounds,
                    st.main_ctrls.set_chk_mute,
                    st.main_ctrls.set_chk_smart,
                    st.main_ctrls.set_chk_confirm_del,
                ],
                // About
                [
                    st.main_ctrls.about_title,
                    st.main_ctrls.about_version,
                    st.main_ctrls.about_desc,
                    st.main_ctrls.about_check_btn,
                    st.main_ctrls.about_status,
                    st.main_ctrls.about_install_btn,
                    st.main_ctrls.about_github_btn,
                    st.main_ctrls.about_license,
                ],
            ),
        )
    };

    unsafe {
        let show_hist = tab == MainTab::History;
        for (i, h) in ctrls.0.iter().enumerate() {
            let vis = if !show_hist {
                false
            } else if i == 1 {
                // hist_list
                !is_hist_empty
            } else if i == 2 {
                // hist_empty
                is_hist_empty
            } else {
                true
            };
            let _ = ShowWindow(*h, if vis { SW_SHOW } else { SW_HIDE });
        }

        let show_set = tab == MainTab::Settings;
        for h in ctrls.1 {
            let _ = ShowWindow(h, if show_set { SW_SHOW } else { SW_HIDE });
        }

        let show_models = tab == MainTab::Models;
        for h in models {
            let _ = ShowWindow(h, if show_models { SW_SHOW } else { SW_HIDE });
        }

        let show_about = tab == MainTab::About;
        for (i, h) in ctrls.2.iter().enumerate() {
            let vis = if !show_about {
                false
            } else if i == 5 {
                // about_install_btn
                update_available
            } else {
                true
            };
            let _ = ShowWindow(*h, if vis { SW_SHOW } else { SW_HIDE });
        }
    }
}

fn layout_main_window(inner: &Rc<RefCell<UiInner>>) {
    let hwnd = inner.borrow().main_hwnd;
    if hwnd.0.is_null() {
        return;
    }
    let dpi = window_dpi(hwnd);
    let s = |px: i32| scale(px, dpi);

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(s(380));
    let h = (rc.bottom - rc.top).max(s(360));
    let pad = s(14);
    let inner_x = pad + s(10);
    let inner_w = (w - inner_x * 2).max(s(260));
    let top_y = pad + s(34);
    let bottom_y = h - pad - s(10);

    let c = {
        let st = inner.borrow();
        (
            st.main_ctrls.tab,
            st.main_ctrls.hist_search,
            st.main_ctrls.hist_list,
            st.main_ctrls.hist_empty,
            st.main_ctrls.hist_preview,
            st.main_ctrls.hist_play,
            st.main_ctrls.hist_copy,
            st.main_ctrls.hist_reveal,
            st.main_ctrls.hist_delete,
            st.main_ctrls.set_hdr_shortcuts,
            st.main_ctrls.set_ptt_label,
            st.main_ctrls.set_ptt_btn,
            st.main_ctrls.set_ptt_clear,
            st.main_ctrls.set_hf_label,
            st.main_ctrls.set_hf_btn,
            st.main_ctrls.set_hf_clear,
            st.main_ctrls.set_paste_label,
            st.main_ctrls.set_paste_btn,
            st.main_ctrls.set_paste_reset,
            st.main_ctrls.set_shortcut_hint,
            st.main_ctrls.set_hdr_audio,
            st.main_ctrls.set_mic_label,
            st.main_ctrls.set_mic_combo,
            st.main_ctrls.set_mic_refresh,
            st.main_ctrls.set_chk_autostart,
            st.main_ctrls.set_chk_sounds,
            st.main_ctrls.set_chk_mute,
            st.main_ctrls.set_chk_smart,
            st.main_ctrls.set_chk_confirm_del,
            st.main_ctrls.about_title,
            st.main_ctrls.about_version,
            st.main_ctrls.about_desc,
            st.main_ctrls.about_check_btn,
            st.main_ctrls.about_status,
            st.main_ctrls.about_install_btn,
            st.main_ctrls.about_github_btn,
            st.main_ctrls.about_license,
        )
    };

    unsafe {
        let _ = MoveWindow(c.0, pad, pad, w - pad * 2, h - pad * 2, true);

        // --- History layout ---
        let search_h = s(26);
        let _ = MoveWindow(c.1, inner_x, top_y, inner_w, search_h, true);

        let btn_h = s(28);
        let btn_y = bottom_y - btn_h;
        let preview_h = s(72);
        let preview_y = btn_y - s(10) - preview_h;
        let list_y = top_y + search_h + s(10);
        let list_h = (preview_y - s(8) - list_y).max(s(80));

        let _ = MoveWindow(c.2, inner_x, list_y, inner_w, list_h, true);
        let _ = MoveWindow(c.3, inner_x, list_y + list_h / 2 - s(20), inner_w, s(44), true);
        let _ = MoveWindow(c.4, inner_x, preview_y, inner_w, preview_h, true);

        let gap = s(8);
        let w_play = s(74);
        let w_copy = s(74);
        let w_reveal = s(134);
        let w_del = s(76);
        let mut bx = inner_x;
        let _ = MoveWindow(c.5, bx, btn_y, w_play, btn_h, true);
        bx += w_play + gap;
        let _ = MoveWindow(c.6, bx, btn_y, w_copy, btn_h, true);
        bx += w_copy + gap;
        let _ = MoveWindow(c.7, bx, btn_y, w_reveal, btn_h, true);
        let del_x = (inner_x + inner_w - w_del).max(bx + w_reveal + gap);
        let _ = MoveWindow(c.8, del_x, btn_y, w_del, btn_h, true);

        // --- Settings layout ---
        let mut y = top_y + s(4);
        let row_h = s(28);
        let lbl_w = s(170);
        let clr_w = s(64);
        let cap_w = (inner_w - lbl_w - clr_w - s(16)).max(s(120));

        let _ = MoveWindow(c.9, inner_x, y, inner_w, s(22), true);
        y += s(28);

        // Push-to-Talk
        let _ = MoveWindow(c.10, inner_x, y + s(4), lbl_w, s(20), true);
        let _ = MoveWindow(c.11, inner_x + lbl_w + s(8), y, cap_w, row_h, true);
        let _ = MoveWindow(c.12, inner_x + inner_w - clr_w, y, clr_w, row_h, true);
        y += row_h + s(8);

        // Hands-Free
        let _ = MoveWindow(c.13, inner_x, y + s(4), lbl_w, s(20), true);
        let _ = MoveWindow(c.14, inner_x + lbl_w + s(8), y, cap_w, row_h, true);
        let _ = MoveWindow(c.15, inner_x + inner_w - clr_w, y, clr_w, row_h, true);
        y += row_h + s(8);

        // Paste Last
        let _ = MoveWindow(c.16, inner_x, y + s(4), lbl_w, s(20), true);
        let _ = MoveWindow(c.17, inner_x + lbl_w + s(8), y, cap_w, row_h, true);
        let _ = MoveWindow(c.18, inner_x + inner_w - clr_w, y, clr_w, row_h, true);
        y += row_h + s(6);

        let _ = MoveWindow(c.19, inner_x, y, inner_w, s(28), true);
        y += s(38);

        // Audio & Behavior header
        let _ = MoveWindow(c.20, inner_x, y, inner_w, s(22), true);
        y += s(28);

        // Microphone combo + Refresh
        let mic_lbl_w = s(92);
        let ref_w = s(74);
        let combo_w = (inner_w - mic_lbl_w - ref_w - s(16)).max(s(140));
        let _ = MoveWindow(c.21, inner_x, y + s(4), mic_lbl_w, s(20), true);
        let _ = MoveWindow(c.22, inner_x + mic_lbl_w + s(8), y, combo_w, s(220), true);
        let _ = MoveWindow(c.23, inner_x + inner_w - ref_w, y, ref_w, s(26), true);
        y += s(38);

        let chk_h = s(24);
        let chk_gap = s(6);
        for chk in [c.24, c.25, c.26, c.27, c.28] {
            let _ = MoveWindow(chk, inner_x, y, inner_w, chk_h, true);
            y += chk_h + chk_gap;
        }

        // --- Models layout ---
        let [models_label, models_combo, models_hint] = models_controls(inner);
        let models_y = top_y + s(8);
        let models_lbl_w = s(110);
        let _ = MoveWindow(models_label, inner_x, models_y + s(4), models_lbl_w, s(20), true);
        let _ = MoveWindow(
            models_combo,
            inner_x + models_lbl_w + s(8),
            models_y,
            inner_w - models_lbl_w - s(8),
            s(220),
            true,
        );
        let _ = MoveWindow(models_hint, inner_x, models_y + s(40), inner_w, s(64), true);

        // --- About layout ---
        let mut ay = top_y + s(34);
        let _ = MoveWindow(c.29, inner_x, ay, inner_w, s(38), true);
        ay += s(42);
        let _ = MoveWindow(c.30, inner_x, ay, inner_w, s(22), true);
        ay += s(26);
        let _ = MoveWindow(c.31, inner_x, ay, inner_w, s(24), true);
        ay += s(42);

        let btn_w = s(156);
        let cx = inner_x + (inner_w - btn_w) / 2;
        let _ = MoveWindow(c.32, cx, ay, btn_w, s(30), true);
        ay += s(40);
        let _ = MoveWindow(c.33, inner_x, ay, inner_w, s(34), true);
        ay += s(40);
        let _ = MoveWindow(c.34, cx, ay, btn_w, s(30), true);
        ay += s(42);
        let _ = MoveWindow(c.35, cx, ay, btn_w, s(30), true);

        let _ = MoveWindow(c.36, inner_x, bottom_y - s(24), inner_w, s(20), true);

        let _ = InvalidateRect(hwnd, None, true);
    }
}

fn layout_onboarding_window(inner: &Rc<RefCell<UiInner>>) {
    let hwnd = inner.borrow().onb_hwnd;
    if hwnd.0.is_null() {
        return;
    }
    let dpi = window_dpi(hwnd);
    let s = |px: i32| scale(px, dpi);

    let mut rc = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut rc);
    }
    let w = (rc.right - rc.left).max(s(360));
    let h = (rc.bottom - rc.top).max(s(360));
    let pad = s(24);
    let content_w = w - pad * 2;

    let c = {
        let st = inner.borrow();
        (
            st.onb_ctrls.title,
            st.onb_ctrls.subtitle,
            st.onb_ctrls.instructions,
            st.onb_ctrls.test_label,
            st.onb_ctrls.test_edit,
            st.onb_ctrls.settings_btn,
            st.onb_ctrls.start_btn,
        )
    };

    unsafe {
        let mut y = s(24);
        let _ = MoveWindow(c.0, pad, y, content_w, s(34), true);
        y += s(36);
        let _ = MoveWindow(c.1, pad, y, content_w, s(22), true);
        y += s(34);
        let _ = MoveWindow(c.2, pad, y, content_w, s(76), true);
        y += s(86);
        let _ = MoveWindow(c.3, pad, y, content_w, s(22), true);
        y += s(26);

        let btn_h = s(32);
        let btn_y = h - pad - btn_h;
        let edit_h = (btn_y - s(18) - y).max(s(90));
        let _ = MoveWindow(c.4, pad, y, content_w, edit_h, true);

        let set_w = s(120);
        let start_w = s(120);
        let _ = MoveWindow(c.5, pad, btn_y, set_w, btn_h, true);
        let _ = MoveWindow(c.6, w - pad - start_w, btn_y, start_w, btn_h, true);

        let _ = InvalidateRect(hwnd, None, true);
    }
}

fn sync_all_main_views(inner: &Rc<RefCell<UiInner>>) {
    sync_history_view(inner);
    sync_settings_controls(inner);
    sync_settings_devices(inner);
    sync_models_view(inner);
    sync_about_view(inner);
}

/// Lists Yap Cloud, the downloaded models, and the chosen one even if its files are gone.
fn sync_models_view(inner: &Rc<RefCell<UiInner>>) {
    let data_dir = paths::data_dir();
    let (combo, choices, selected) = {
        let mut st = inner.borrow_mut();
        let selected = st.config.transcription_model;
        st.model_choices = TranscriptionModelId::ALL
            .into_iter()
            .filter(|&id| id == selected || local_asr::is_downloaded(&data_dir, id))
            .collect();
        (st.main_ctrls.models_combo, st.model_choices.clone(), selected)
    };
    if combo.0.is_null() {
        return;
    }
    inner.borrow_mut().updating_controls = true;
    unsafe {
        SendMessageW(combo, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        for (idx, &id) in choices.iter().enumerate() {
            let label = if local_asr::is_downloaded(&data_dir, id) {
                id.name().to_string()
            } else {
                format!("{} (not downloaded)", id.name())
            };
            let wide = to_wide_null(&label);
            SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(wide.as_ptr() as isize));
            if id == selected {
                SendMessageW(combo, CB_SETCURSEL, WPARAM(idx), LPARAM(0));
            }
        }
    }
    inner.borrow_mut().updating_controls = false;
}

fn sync_history_view(inner: &Rc<RefCell<UiInner>>) {
    let (list_hwnd, rows, sel_idx) = {
        let mut st = inner.borrow_mut();
        let q = st.search_query.trim().to_ascii_lowercase();
        let mut filtered = Vec::new();
        for (idx, entry) in st.history.iter().enumerate() {
            if q.is_empty()
                || entry.text.to_ascii_lowercase().contains(&q)
                || entry.time_string().to_ascii_lowercase().contains(&q)
                || entry.day_name().to_ascii_lowercase().contains(&q)
            {
                filtered.push(idx);
            }
        }
        st.filtered_indices = filtered;

        let sel_idx = st
            .selected_history_id
            .as_ref()
            .and_then(|id| {
                st.filtered_indices
                    .iter()
                    .position(|&idx| st.history[idx].id == *id)
            })
            .or_else(|| if st.filtered_indices.is_empty() { None } else { Some(0) });

        st.selected_history_id =
            sel_idx.map(|pos| st.history[st.filtered_indices[pos]].id.clone());

        let rows: Vec<String> = st
            .filtered_indices
            .iter()
            .map(|&idx| {
                let e = &st.history[idx];
                let preview = single_line_preview(&e.text, 96);
                format!("{} {}  \u{2014}  {}", e.day_name(), e.time_string(), preview)
            })
            .collect();
        (st.main_ctrls.hist_list, rows, sel_idx)
    };

    if list_hwnd.0.is_null() {
        return;
    }

    inner.borrow_mut().updating_controls = true;
    unsafe {
        SendMessageW(list_hwnd, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
        for row in &rows {
            let wide = to_wide_null(row);
            SendMessageW(
                list_hwnd,
                LB_ADDSTRING,
                WPARAM(0),
                LPARAM(wide.as_ptr() as isize),
            );
        }
        if let Some(idx) = sel_idx {
            SendMessageW(list_hwnd, LB_SETCURSEL, WPARAM(idx), LPARAM(0));
        }
    }
    inner.borrow_mut().updating_controls = false;

    sync_history_empty_label(inner);
    sync_history_buttons(inner);
    update_tab_visibility(inner);
}

fn sync_history_empty_label(inner: &Rc<RefCell<UiInner>>) {
    let (empty_hwnd, text) = {
        let st = inner.borrow();
        let text = if st.history.is_empty() {
            let hint = st
                .config
                .push_to_talk
                .or(st.config.hands_free)
                .map(|b| b.display_string())
                .unwrap_or_else(|| "Right Ctrl".to_string());
            format!(
                "No transcriptions yet.\r\nHold {hint} and speak \u{2014} your dictations will appear here."
            )
        } else {
            format!("No transcriptions matching \"{}\".", st.search_query.trim())
        };
        (st.main_ctrls.hist_empty, text)
    };
    if !empty_hwnd.0.is_null() {
        unsafe {
            set_window_text(empty_hwnd, &text);
        }
    }
}

fn sync_history_buttons(inner: &Rc<RefCell<UiInner>>) {
    let (preview_hwnd, play_hwnd, copy_hwnd, reveal_hwnd, delete_hwnd, selected, is_playing) = {
        let st = inner.borrow();
        let selected = st
            .selected_history_id
            .as_ref()
            .and_then(|id| st.history.iter().find(|e| e.id == *id))
            .cloned();
        let is_playing = selected
            .as_ref()
            .zip(st.playing_id.as_ref())
            .is_some_and(|(e, pid)| e.id == *pid);
        (
            st.main_ctrls.hist_preview,
            st.main_ctrls.hist_play,
            st.main_ctrls.hist_copy,
            st.main_ctrls.hist_reveal,
            st.main_ctrls.hist_delete,
            selected,
            is_playing,
        )
    };
    if play_hwnd.0.is_null() {
        return;
    }

    let has_sel = selected.is_some();
    let has_audio = selected
        .as_ref()
        .is_some_and(|e| e.audio_path.exists());
    let preview_text = selected
        .as_ref()
        .map(|e| e.text.replace('\n', "\r\n"))
        .unwrap_or_default();

    unsafe {
        set_window_text(preview_hwnd, &preview_text);
        set_window_text(play_hwnd, if is_playing { "Stop" } else { "Play" });
        let _ = EnableWindow(play_hwnd, has_sel && (is_playing || has_audio));
        let _ = EnableWindow(copy_hwnd, has_sel);
        let _ = EnableWindow(reveal_hwnd, has_sel);
        let _ = EnableWindow(delete_hwnd, has_sel);
    }
}

fn sync_settings_controls(inner: &Rc<RefCell<UiInner>>) {
    let (
        ptt_btn,
        ptt_clear,
        hf_btn,
        hf_clear,
        paste_btn,
        chk_auto,
        chk_snd,
        chk_mute,
        chk_smart,
        chk_del,
        cfg,
        capturing,
    ) = {
        let st = inner.borrow();
        (
            st.main_ctrls.set_ptt_btn,
            st.main_ctrls.set_ptt_clear,
            st.main_ctrls.set_hf_btn,
            st.main_ctrls.set_hf_clear,
            st.main_ctrls.set_paste_btn,
            st.main_ctrls.set_chk_autostart,
            st.main_ctrls.set_chk_sounds,
            st.main_ctrls.set_chk_mute,
            st.main_ctrls.set_chk_smart,
            st.main_ctrls.set_chk_confirm_del,
            st.config.clone(),
            st.capture_target,
        )
    };
    if ptt_btn.0.is_null() {
        return;
    }

    let ptt_text = if capturing == Some(ShortcutTarget::PushToTalk) {
        "Press shortcut\u{2026}".to_string()
    } else {
        cfg.push_to_talk
            .map(|b| b.display_string())
            .unwrap_or_else(|| "Not set".to_string())
    };
    let hf_text = if capturing == Some(ShortcutTarget::HandsFree) {
        "Press shortcut\u{2026}".to_string()
    } else {
        cfg.hands_free
            .map(|b| b.display_string())
            .unwrap_or_else(|| "Not set".to_string())
    };
    let paste_text = if capturing == Some(ShortcutTarget::PasteLast) {
        "Press shortcut\u{2026}".to_string()
    } else {
        cfg.paste_last.display_string()
    };

    let auto_enabled = autostart::is_enabled();

    inner.borrow_mut().updating_controls = true;
    unsafe {
        set_window_text(ptt_btn, &ptt_text);
        set_window_text(
            ptt_clear,
            if cfg.push_to_talk.is_some() { "Clear" } else { "Reset" },
        );
        set_window_text(hf_btn, &hf_text);
        set_window_text(
            hf_clear,
            if cfg.hands_free.is_some() { "Clear" } else { "Reset" },
        );
        set_window_text(paste_btn, &paste_text);

        set_checked(chk_auto, auto_enabled);
        set_checked(chk_snd, cfg.sound_effects_enabled);
        set_checked(chk_mute, cfg.mute_media_while_dictating);
        set_checked(chk_smart, cfg.smart_context_formatting);
        set_checked(chk_del, cfg.confirm_delete);
    }
    inner.borrow_mut().updating_controls = false;
}

fn sync_settings_devices(inner: &Rc<RefCell<UiInner>>) {
    let (combo, devices, selected_id) = {
        let st = inner.borrow();
        (
            st.main_ctrls.set_mic_combo,
            st.devices.clone(),
            st.config.selected_mic_id.clone(),
        )
    };
    if combo.0.is_null() {
        return;
    }

    let mut sel_index: usize = 0;
    if let Some(ref want) = selected_id {
        if let Some(pos) = devices.iter().position(|d| &d.id == want) {
            sel_index = pos + 1;
        }
    }

    inner.borrow_mut().updating_controls = true;
    unsafe {
        SendMessageW(combo, CB_RESETCONTENT, WPARAM(0), LPARAM(0));
        let auto_lbl = to_wide_null("System Default (Auto)");
        SendMessageW(
            combo,
            CB_ADDSTRING,
            WPARAM(0),
            LPARAM(auto_lbl.as_ptr() as isize),
        );
        for dev in &devices {
            let label = if dev.is_default {
                format!("{} (Default)", dev.name)
            } else {
                dev.name.clone()
            };
            let wide = to_wide_null(&label);
            SendMessageW(combo, CB_ADDSTRING, WPARAM(0), LPARAM(wide.as_ptr() as isize));
        }
        SendMessageW(combo, CB_SETCURSEL, WPARAM(sel_index), LPARAM(0));
    }
    inner.borrow_mut().updating_controls = false;
}

fn sync_about_view(inner: &Rc<RefCell<UiInner>>) {
    let (status_hwnd, check_btn, install_btn, state, active_tab) = {
        let st = inner.borrow();
        (
            st.main_ctrls.about_status,
            st.main_ctrls.about_check_btn,
            st.main_ctrls.about_install_btn,
            st.update_state.clone(),
            st.active_tab,
        )
    };
    if status_hwnd.0.is_null() {
        return;
    }

    let (status_text, check_enabled, show_install, install_label) = match state {
        UpdateState::Idle => (String::new(), true, false, "Install Update".to_string()),
        UpdateState::Checking => (
            "Checking for updates\u{2026}".to_string(),
            false,
            false,
            "Install Update".to_string(),
        ),
        UpdateState::UpToDate(v) => (
            format!("Up to date (v{v})"),
            true,
            false,
            "Install Update".to_string(),
        ),
        UpdateState::Available(r) => (
            format!("Update v{} available", r.version),
            true,
            true,
            format!("Install Update (v{})", r.version),
        ),
        UpdateState::Installing(msg) => (msg, false, false, "Install Update".to_string()),
        UpdateState::Failed(err) => (
            format!("Update error: {err}"),
            true,
            false,
            "Install Update".to_string(),
        ),
    };

    unsafe {
        set_window_text(status_hwnd, &status_text);
        let _ = EnableWindow(check_btn, check_enabled);
        set_window_text(install_btn, &install_label);
        let _ = ShowWindow(
            install_btn,
            if active_tab == MainTab::About && show_install {
                SW_SHOW
            } else {
                SW_HIDE
            },
        );
    }
}

fn sync_onboarding_view(inner: &Rc<RefCell<UiInner>>) {
    let (instr_hwnd, edit_hwnd, ptt, hf, placeholder_active) = {
        let st = inner.borrow();
        let ptt = st
            .config
            .push_to_talk
            .map(|b| b.display_string())
            .unwrap_or_else(|| "Right Ctrl".to_string());
        let hf = st
            .config
            .hands_free
            .map(|b| b.display_string())
            .unwrap_or_else(|| "Ctrl+Space".to_string());
        (
            st.onb_ctrls.instructions,
            st.onb_ctrls.test_edit,
            ptt,
            hf,
            st.onboarding_placeholder_active,
        )
    };
    if instr_hwnd.0.is_null() {
        return;
    }

    let instr = format!(
        "Push-to-Talk:  Hold {ptt}, speak, and release to paste.\r\n\
         Hands-Free:    Press {hf} to start, press again to finish.\r\n\
         Tray Icon:       Right-click the Yap icon in the taskbar tray anytime."
    );
    let placeholder = format!(
        "Click here, hold {ptt}, speak, and release to test Yap\u{2026}"
    );

    inner.borrow_mut().updating_controls = true;
    unsafe {
        set_window_text(instr_hwnd, &instr);
        if placeholder_active {
            set_window_text(edit_hwnd, &placeholder);
        }
    }
    inner.borrow_mut().updating_controls = false;
}

fn start_shortcut_capture(inner: &Rc<RefCell<UiInner>>, target: ShortcutTarget) {
    let (main_hwnd, already_same, was_capturing) = {
        let mut st = inner.borrow_mut();
        let was = st.capture_target.is_some();
        if st.capture_target == Some(target) {
            st.capture_target = None;
            st.pending_modifier_vk = None;
            (st.main_hwnd, true, was)
        } else {
            st.capture_target = Some(target);
            st.pending_modifier_vk = None;
            (st.main_hwnd, false, was)
        }
    };
    sync_settings_controls(inner);
    if already_same {
        if was_capturing {
            emit_action(inner, UiAction::ShortcutCaptureChanged(false));
        }
    } else {
        if !was_capturing {
            emit_action(inner, UiAction::ShortcutCaptureChanged(true));
        }
        if !main_hwnd.0.is_null() {
            unsafe {
                let _ = SetFocus(main_hwnd);
            }
        }
    }
}

fn stop_shortcut_capture(inner: &Rc<RefCell<UiInner>>) {
    let was_capturing = {
        let mut st = inner.borrow_mut();
        let was = st.capture_target.is_some();
        st.capture_target = None;
        st.pending_modifier_vk = None;
        was
    };
    if was_capturing {
        sync_settings_controls(inner);
        emit_action(inner, UiAction::ShortcutCaptureChanged(false));
    }
}

fn handle_capture_key_down(inner: &Rc<RefCell<UiInner>>, wparam: WPARAM, lparam: LPARAM) -> bool {
    let target = match inner.borrow().capture_target {
        Some(t) => t,
        None => return false,
    };

    let vk = resolve_vk(wparam, lparam);
    let mods = current_modifiers();

    if vk == VK_ESCAPE.0 && mods.is_empty() {
        stop_shortcut_capture(inner);
        return true;
    }

    let allow_mod_only = matches!(target, ShortcutTarget::PushToTalk | ShortcutTarget::HandsFree);

    if ShortcutBinding::is_modifier_vk(vk) {
        if allow_mod_only {
            let mut st = inner.borrow_mut();
            if ShortcutBinding::modifier_flag_for_vk(vk) == Some(mods) {
                st.pending_modifier_vk = Some(vk);
            } else {
                st.pending_modifier_vk = None;
            }
        }
        return true;
    }

    inner.borrow_mut().pending_modifier_vk = None;

    let is_fn_key = (0x70..=0x87).contains(&vk);
    if !mods.is_empty() || is_fn_key {
        let binding = ShortcutBinding {
            vk_code: vk,
            modifiers: mods,
            is_modifier_only: false,
        };
        apply_captured_shortcut(inner, target, binding);
    }
    true
}

fn handle_capture_key_up(inner: &Rc<RefCell<UiInner>>, wparam: WPARAM, lparam: LPARAM) -> bool {
    let (target, pending) = {
        let st = inner.borrow();
        match st.capture_target {
            Some(t) => (t, st.pending_modifier_vk),
            None => return false,
        }
    };

    let vk = resolve_vk(wparam, lparam);
    let allow_mod_only = matches!(target, ShortcutTarget::PushToTalk | ShortcutTarget::HandsFree);
    if allow_mod_only && pending == Some(vk) {
        let binding = ShortcutBinding {
            vk_code: vk,
            modifiers: ModifierFlags::NONE,
            is_modifier_only: true,
        };
        apply_captured_shortcut(inner, target, binding);
    }
    true
}

fn apply_captured_shortcut(
    inner: &Rc<RefCell<UiInner>>,
    target: ShortcutTarget,
    binding: ShortcutBinding,
) {
    let new_cfg = {
        let mut st = inner.borrow_mut();
        st.capture_target = None;
        st.pending_modifier_vk = None;
        match target {
            ShortcutTarget::PushToTalk => st.config.push_to_talk = Some(binding),
            ShortcutTarget::HandsFree => st.config.hands_free = Some(binding),
            ShortcutTarget::PasteLast => st.config.paste_last = binding,
        }
        st.config.clone()
    };
    sync_settings_controls(inner);
    sync_history_empty_label(inner);
    sync_onboarding_view(inner);
    emit_action(inner, UiAction::ShortcutCaptureChanged(false));
    emit_action(inner, UiAction::ConfigChanged(new_cfg));
}

fn emit_action(inner: &Rc<RefCell<UiInner>>, action: UiAction) {
    // Borrow briefly to get a raw pointer to the callback? No — the callback lives
    // inside `UiInner` behind `Rc<RefCell<UiInner>>`. Call it safely by holding only
    // an immutable borrow while invoking `on_action` (which only enqueues onto an
    // `mpsc::Sender` + `PostMessageW`, never re-entering `UiWindows` synchronously).
    let st = inner.borrow();
    (st.on_action)(action);
}

unsafe fn get_inner(hwnd: HWND) -> Option<Rc<RefCell<UiInner>>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<UiInner>;
    if ptr.is_null() {
        return None;
    }
    // Increment strong count temporarily without taking ownership of the stored raw Rc.
    Rc::increment_strong_count(ptr);
    Some(Rc::from_raw(ptr))
}

unsafe extern "system" fn main_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            if let Some(inner) = get_inner(hwnd) {
                stop_shortcut_capture(&inner);
            }
            let _ = ShowWindow(hwnd, SW_HIDE);
            test_seams::emit("window_closed", || serde_json::json!({ "ui": "win32" }));
            LRESULT(0)
        }
        WM_SIZE => {
            if let Some(inner) = get_inner(hwnd) {
                layout_main_window(&inner);
            }
            LRESULT(0)
        }
        WM_GETMINMAXINFO => {
            let dpi = window_dpi(hwnd);
            let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
            mmi.ptMinTrackSize.x = scale(440, dpi);
            mmi.ptMinTrackSize.y = scale(420, dpi);
            LRESULT(0)
        }
        WM_DPICHANGED => {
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
            if let Some(inner) = get_inner(hwnd) {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                inner.borrow_mut().main_fonts.ensure(dpi);
                apply_main_fonts(&inner);
                layout_main_window(&inner);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            apply_dark_titlebar(hwnd);
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Some(inner) = get_inner(hwnd) {
                stop_shortcut_capture(&inner);
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if let Some(inner) = get_inner(hwnd) {
                if handle_capture_key_down(&inner, wparam, lparam) {
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if let Some(inner) = get_inner(hwnd) {
                if handle_capture_key_up(&inner, wparam, lparam) {
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let hdc = HDC(wparam.0 as *mut _);
            let ctrl = HWND(lparam.0 as *mut _);
            SetBkMode(hdc, TRANSPARENT);
            let muted = if let Some(inner) = get_inner(hwnd) {
                let st = inner.borrow();
                ctrl == st.main_ctrls.set_shortcut_hint
                    || ctrl == st.main_ctrls.models_hint
                    || ctrl == st.main_ctrls.about_version
                    || ctrl == st.main_ctrls.about_desc
                    || ctrl == st.main_ctrls.about_license
                    || ctrl == st.main_ctrls.hist_empty
            } else {
                false
            };
            let color = GetSysColor(if muted {
                COLOR_GRAYTEXT
            } else {
                COLOR_WINDOWTEXT
            });
            SetTextColor(hdc, COLORREF(color));
            let brush: HBRUSH = GetSysColorBrush(COLOR_WINDOW);
            LRESULT(brush.0 as isize)
        }
        WM_NOTIFY => {
            let nmhdr = &*(lparam.0 as *const NMHDR);
            if nmhdr.idFrom == IDC_TAB && nmhdr.code == TCN_SELCHANGE {
                if let Some(inner) = get_inner(hwnd) {
                    stop_shortcut_capture(&inner);
                    let idx =
                        SendMessageW(nmhdr.hwndFrom, TCM_GETCURSEL, WPARAM(0), LPARAM(0)).0 as i32;
                    let tab = MainTab::from_index(idx);
                    inner.borrow_mut().active_tab = tab;
                    set_window_text(hwnd, tab.window_title());
                    if tab == MainTab::Settings {
                        sync_settings_controls(&inner);
                        sync_settings_devices(&inner);
                    } else if tab == MainTab::Models {
                        sync_models_view(&inner);
                    } else if tab == MainTab::About {
                        sync_about_view(&inner);
                    }
                    update_tab_visibility(&inner);
                    layout_main_window(&inner);
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if let Some(inner) = get_inner(hwnd) {
                handle_main_command(&inner, hwnd, id, code);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_main_command(inner: &Rc<RefCell<UiInner>>, hwnd: HWND, id: usize, code: u32) {
    if inner.borrow().updating_controls {
        return;
    }

    match id {
        IDC_HIST_SEARCH if code == EN_CHANGE => {
            let search_hwnd = inner.borrow().main_ctrls.hist_search;
            let text = unsafe { get_window_text(search_hwnd) };
            inner.borrow_mut().search_query = text;
            sync_history_view(inner);
        }
        IDC_HIST_LIST if code == LBN_SELCHANGE => {
            let list_hwnd = inner.borrow().main_ctrls.hist_list;
            let sel = unsafe { SendMessageW(list_hwnd, LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
            {
                let mut st = inner.borrow_mut();
                st.selected_history_id = if sel >= 0 {
                    st.filtered_indices
                        .get(sel as usize)
                        .and_then(|&idx| st.history.get(idx))
                        .map(|e| e.id.clone())
                } else {
                    None
                };
            }
            sync_history_buttons(inner);
        }
        IDC_HIST_LIST if code == LBN_DBLCLK => {
            if let Some(entry) = selected_history_entry(inner) {
                emit_action(inner, UiAction::CopyText(entry.text));
            }
        }
        IDC_HIST_PLAY if code == BN_CLICKED => {
            let action = {
                let st = inner.borrow();
                let sel = st
                    .selected_history_id
                    .as_ref()
                    .and_then(|id| st.history.iter().find(|e| e.id == *id));
                match sel {
                    Some(entry) if st.playing_id.as_deref() == Some(entry.id.as_str()) => {
                        Some(UiAction::StopAudio)
                    }
                    Some(entry) if entry.audio_path.exists() => {
                        Some(UiAction::PlayAudio(entry.audio_path.clone()))
                    }
                    _ => None,
                }
            };
            if let Some(act) = action {
                emit_action(inner, act);
            }
        }
        IDC_HIST_COPY if code == BN_CLICKED => {
            if let Some(entry) = selected_history_entry(inner) {
                emit_action(inner, UiAction::CopyText(entry.text));
            }
        }
        IDC_HIST_REVEAL if code == BN_CLICKED => {
            if let Some(entry) = selected_history_entry(inner) {
                reveal_in_explorer(&entry.audio_path);
            }
        }
        IDC_HIST_DELETE if code == BN_CLICKED => {
            let Some(entry) = selected_history_entry(inner) else {
                return;
            };
            let confirm = inner.borrow().config.confirm_delete;
            let proceed = if confirm {
                let msg = to_wide_null(
                    "Delete this transcription and its audio recording permanently?",
                );
                let title = to_wide_null("Delete Transcription");
                unsafe {
                    MessageBoxW(
                        hwnd,
                        PCWSTR(msg.as_ptr()),
                        PCWSTR(title.as_ptr()),
                        MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
                    ) == IDYES
                }
            } else {
                true
            };
            if proceed {
                emit_action(inner, UiAction::DeleteHistory(entry.id));
            }
        }
        IDC_SET_PTT_BTN if code == BN_CLICKED => {
            start_shortcut_capture(inner, ShortcutTarget::PushToTalk);
        }
        IDC_SET_PTT_CLEAR if code == BN_CLICKED => {
            stop_shortcut_capture(inner);
            let cfg = {
                let mut st = inner.borrow_mut();
                if st.config.push_to_talk.is_some() {
                    st.config.push_to_talk = None;
                } else {
                    st.config.push_to_talk = Some(ShortcutBinding::default_push_to_talk());
                }
                st.config.clone()
            };
            sync_settings_controls(inner);
            sync_history_empty_label(inner);
            sync_onboarding_view(inner);
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_HF_BTN if code == BN_CLICKED => {
            start_shortcut_capture(inner, ShortcutTarget::HandsFree);
        }
        IDC_SET_HF_CLEAR if code == BN_CLICKED => {
            stop_shortcut_capture(inner);
            let cfg = {
                let mut st = inner.borrow_mut();
                if st.config.hands_free.is_some() {
                    st.config.hands_free = None;
                } else {
                    st.config.hands_free = Some(ShortcutBinding::default_hands_free());
                }
                st.config.clone()
            };
            sync_settings_controls(inner);
            sync_history_empty_label(inner);
            sync_onboarding_view(inner);
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_PASTE_BTN if code == BN_CLICKED => {
            start_shortcut_capture(inner, ShortcutTarget::PasteLast);
        }
        IDC_SET_PASTE_RESET if code == BN_CLICKED => {
            stop_shortcut_capture(inner);
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.paste_last = ShortcutBinding::default_paste_last();
                st.config.clone()
            };
            sync_settings_controls(inner);
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_MIC_COMBO if code == CBN_SELCHANGE => {
            let combo = inner.borrow().main_ctrls.set_mic_combo;
            let sel = unsafe { SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.selected_mic_id = if sel <= 0 {
                    None
                } else {
                    st.devices.get((sel - 1) as usize).map(|d| d.id.clone())
                };
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_MODELS_COMBO if code == CBN_SELCHANGE => {
            let combo = inner.borrow().main_ctrls.models_combo;
            let sel = unsafe { SendMessageW(combo, CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
            let cfg = {
                let mut st = inner.borrow_mut();
                let choice = usize::try_from(sel)
                    .ok()
                    .and_then(|sel| st.model_choices.get(sel).copied());
                let Some(id) = choice else {
                    return;
                };
                st.config.transcription_model = id;
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_MIC_REFRESH if code == BN_CLICKED => {
            emit_action(inner, UiAction::RefreshDevices);
        }
        IDC_SET_CHK_AUTOSTART if code == BN_CLICKED => {
            let chk = inner.borrow().main_ctrls.set_chk_autostart;
            let checked = unsafe { is_checked(chk) };
            emit_action(inner, UiAction::LaunchAtLoginChanged(checked));
        }
        IDC_SET_CHK_SOUNDS if code == BN_CLICKED => {
            let chk = inner.borrow().main_ctrls.set_chk_sounds;
            let checked = unsafe { is_checked(chk) };
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.sound_effects_enabled = checked;
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_CHK_MUTE if code == BN_CLICKED => {
            let chk = inner.borrow().main_ctrls.set_chk_mute;
            let checked = unsafe { is_checked(chk) };
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.mute_media_while_dictating = checked;
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_CHK_SMART if code == BN_CLICKED => {
            let chk = inner.borrow().main_ctrls.set_chk_smart;
            let checked = unsafe { is_checked(chk) };
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.smart_context_formatting = checked;
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_SET_CHK_CONFIRM_DEL if code == BN_CLICKED => {
            let chk = inner.borrow().main_ctrls.set_chk_confirm_del;
            let checked = unsafe { is_checked(chk) };
            let cfg = {
                let mut st = inner.borrow_mut();
                st.config.confirm_delete = checked;
                st.config.clone()
            };
            emit_action(inner, UiAction::ConfigChanged(cfg));
        }
        IDC_ABOUT_CHECK_BTN if code == BN_CLICKED => {
            emit_action(inner, UiAction::CheckForUpdates);
        }
        IDC_ABOUT_INSTALL_BTN if code == BN_CLICKED => {
            emit_action(inner, UiAction::InstallUpdate);
        }
        IDC_ABOUT_GITHUB_BTN if code == BN_CLICKED => {
            updater::open_url(GITHUB_URL);
        }
        _ => {}
    }
}

unsafe extern "system" fn onboarding_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            test_seams::emit("window_closed", || serde_json::json!({ "ui": "win32" }));
            LRESULT(0)
        }
        WM_SIZE => {
            if let Some(inner) = get_inner(hwnd) {
                layout_onboarding_window(&inner);
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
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
            if let Some(inner) = get_inner(hwnd) {
                let dpi = (wparam.0 & 0xFFFF) as u32;
                inner.borrow_mut().onb_fonts.ensure(dpi);
                apply_onboarding_fonts(&inner);
                layout_onboarding_window(&inner);
            }
            LRESULT(0)
        }
        WM_SETTINGCHANGE => {
            apply_dark_titlebar(hwnd);
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wparam.0 as *mut _);
            let ctrl = HWND(lparam.0 as *mut _);
            SetBkMode(hdc, TRANSPARENT);
            let muted = if let Some(inner) = get_inner(hwnd) {
                ctrl == inner.borrow().onb_ctrls.subtitle
            } else {
                false
            };
            let color = GetSysColor(if muted {
                COLOR_GRAYTEXT
            } else {
                COLOR_WINDOWTEXT
            });
            SetTextColor(hdc, COLORREF(color));
            let brush: HBRUSH = GetSysColorBrush(COLOR_WINDOW);
            LRESULT(brush.0 as isize)
        }
        WM_COMMAND => {
            let id = (wparam.0 & 0xFFFF) as usize;
            let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if let Some(inner) = get_inner(hwnd) {
                handle_onboarding_command(&inner, hwnd, id, code);
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn handle_onboarding_command(inner: &Rc<RefCell<UiInner>>, hwnd: HWND, id: usize, code: u32) {
    if inner.borrow().updating_controls {
        return;
    }
    match id {
        IDC_ONB_TEST_EDIT if code == EN_SETFOCUS => {
            let (should_clear, edit_hwnd) = {
                let mut st = inner.borrow_mut();
                let active = st.onboarding_placeholder_active;
                st.onboarding_placeholder_active = false;
                (active, st.onb_ctrls.test_edit)
            };
            if should_clear {
                inner.borrow_mut().updating_controls = true;
                unsafe {
                    set_window_text(edit_hwnd, "");
                }
                inner.borrow_mut().updating_controls = false;
            }
        }
        IDC_ONB_TEST_EDIT if code == EN_KILLFOCUS => {
            let edit_hwnd = inner.borrow().onb_ctrls.test_edit;
            let text = unsafe { get_window_text(edit_hwnd) };
            if text.trim().is_empty() {
                inner.borrow_mut().onboarding_placeholder_active = true;
                sync_onboarding_view(inner);
            }
        }
        IDC_ONB_SETTINGS_BTN if code == BN_CLICKED => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            emit_action(inner, UiAction::OnboardingCompleted { open_settings: true });
        }
        IDC_ONB_START_BTN if code == BN_CLICKED => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            emit_action(inner, UiAction::OnboardingCompleted { open_settings: false });
        }
        _ => {}
    }
}

fn selected_history_entry(inner: &Rc<RefCell<UiInner>>) -> Option<HistoryEntry> {
    let st = inner.borrow();
    st.selected_history_id
        .as_ref()
        .and_then(|id| st.history.iter().find(|e| e.id == *id))
        .cloned()
}

fn reveal_in_explorer(audio_path: &PathBuf) {
    if audio_path.exists() {
        let arg = format!("/select,\"{}\"", audio_path.display());
        let _ = Command::new("explorer.exe").arg(arg).spawn();
    } else {
        let dir = paths::history_dir();
        let _ = Command::new("explorer.exe").arg(dir).spawn();
    }
}

fn resolve_vk(wparam: WPARAM, lparam: LPARAM) -> u16 {
    let vk = (wparam.0 & 0xFFFF) as u16;
    let scancode = ((lparam.0 >> 16) & 0xFF) as u32;
    let extended = (lparam.0 & (1 << 24)) != 0;
    if vk == VK_SHIFT.0 {
        let mapped = unsafe { MapVirtualKeyW(scancode, MAPVK_VSC_TO_VK_EX) } as u16;
        if mapped != 0 {
            return mapped;
        }
    } else if vk == VK_CONTROL.0 {
        return if extended { VK_RCONTROL.0 } else { VK_LCONTROL.0 };
    } else if vk == VK_MENU.0 {
        return if extended { VK_RMENU.0 } else { VK_LMENU.0 };
    }
    vk
}

fn current_modifiers() -> ModifierFlags {
    let mut flags = ModifierFlags::NONE;
    unsafe {
        if GetKeyState(VK_CONTROL.0 as i32) < 0 {
            flags.insert(ModifierFlags::CTRL);
        }
        if GetKeyState(VK_MENU.0 as i32) < 0 {
            flags.insert(ModifierFlags::ALT);
        }
        if GetKeyState(VK_SHIFT.0 as i32) < 0 {
            flags.insert(ModifierFlags::SHIFT);
        }
        if GetKeyState(VK_LWIN.0 as i32) < 0 || GetKeyState(VK_RWIN.0 as i32) < 0 {
            flags.insert(ModifierFlags::WIN);
        }
    }
    flags
}

fn single_line_preview(text: &str, max_chars: usize) -> String {
    let collapsed: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}\u{2026}")
    } else {
        prefix
    }
}

unsafe fn create_child(
    ex_style: WINDOW_EX_STYLE,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    parent: HWND,
    id: usize,
    hinstance: HMODULE,
) -> HWND {
    let wide = to_wide_null(text);
    CreateWindowExW(
        ex_style,
        class,
        PCWSTR(wide.as_ptr()),
        style,
        0,
        0,
        0,
        0,
        parent,
        HMENU(id as *mut _),
        hinstance,
        None,
    )
    .unwrap_or_default()
}

unsafe fn create_label(parent: HWND, id: usize, text: &str, hinstance: HMODULE) -> HWND {
    create_child(
        WINDOW_EX_STYLE(0),
        w!("STATIC"),
        text,
        WS_CHILD | WINDOW_STYLE(SS_LEFT_STYLE),
        parent,
        id,
        hinstance,
    )
}

unsafe fn create_button(
    parent: HWND,
    id: usize,
    text: &str,
    is_default: bool,
    hinstance: HMODULE,
) -> HWND {
    let kind = if is_default {
        BS_DEFPUSHBUTTON
    } else {
        BS_PUSHBUTTON
    };
    create_child(
        WINDOW_EX_STYLE(0),
        w!("BUTTON"),
        text,
        WS_CHILD | WS_TABSTOP | WINDOW_STYLE(kind as u32),
        parent,
        id,
        hinstance,
    )
}

unsafe fn create_checkbox(parent: HWND, id: usize, text: &str, hinstance: HMODULE) -> HWND {
    create_child(
        WINDOW_EX_STYLE(0),
        w!("BUTTON"),
        text,
        WS_CHILD | WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
        parent,
        id,
        hinstance,
    )
}

unsafe fn insert_tab(tab_ctrl: HWND, index: usize, label: &str) {
    let mut wide = to_wide_null(label);
    let item = TCITEMW {
        mask: TCIF_TEXT,
        pszText: PWSTR(wide.as_mut_ptr()),
        ..Default::default()
    };
    SendMessageW(
        tab_ctrl,
        TCM_INSERTITEMW,
        WPARAM(index),
        LPARAM(&item as *const TCITEMW as isize),
    );
}

unsafe fn set_font(hwnd: HWND, font: HFONT) {
    if !hwnd.0.is_null() && !font.0.is_null() {
        SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
    }
}

unsafe fn set_window_text(hwnd: HWND, text: &str) {
    if !hwnd.0.is_null() {
        let wide = to_wide_null(text);
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

unsafe fn get_window_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut buf);
    String::from_utf16_lossy(&buf[..copied as usize])
}

unsafe fn set_checked(hwnd: HWND, checked: bool) {
    let state = if checked { BST_CHECKED } else { BST_UNCHECKED };
    SendMessageW(hwnd, BM_SETCHECK, WPARAM(state.0 as usize), LPARAM(0));
}

unsafe fn is_checked(hwnd: HWND) -> bool {
    SendMessageW(hwnd, BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == BST_CHECKED.0 as isize
}

unsafe fn create_segoe_font(dpi: u32, pt: i32, weight: i32) -> HFONT {
    let height = -mul_div(pt, dpi as i32, 72);
    CreateFontW(
        height,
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
        CLEARTYPE_QUALITY.0 as u32,
        (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
        w!("Segoe UI"),
    )
}

unsafe fn load_app_icon(hinstance: HMODULE) -> HICON {
    if let Ok(handle) = LoadImageW(
        hinstance,
        PCWSTR(1usize as *const u16),
        IMAGE_ICON,
        0,
        0,
        LR_DEFAULTSIZE | LR_DEFAULTCOLOR | LR_SHARED,
    ) {
        if !handle.0.is_null() {
            return HICON(handle.0);
        }
    }
    LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
}

unsafe fn apply_dark_titlebar(hwnd: HWND) {
    let dark: i32 = if is_windows_dark_theme() { 1 } else { 0 };
    let _ = DwmSetWindowAttribute(
        hwnd,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        &dark as *const i32 as *const _,
        std::mem::size_of::<i32>() as u32,
    );
}

fn is_windows_dark_theme() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            0,
            KEY_READ,
            &mut key,
        )
        .is_err()
        {
            return false;
        }
        let mut val_type = REG_VALUE_TYPE::default();
        let mut data: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            key,
            w!("AppsUseLightTheme"),
            None,
            Some(&mut val_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        ok && val_type == REG_DWORD && data == 0
    }
}

fn window_dpi(hwnd: HWND) -> u32 {
    if hwnd.0.is_null() {
        return 96;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        96
    } else {
        dpi
    }
}

fn centered_window_rect(
    logical_w: i32,
    logical_h: i32,
    style: WINDOW_STYLE,
    ex_style: WINDOW_EX_STYLE,
) -> (i32, i32, i32, i32) {
    let dpi = 96u32;
    let mut rc = RECT {
        left: 0,
        top: 0,
        right: scale(logical_w, dpi),
        bottom: scale(logical_h, dpi),
    };
    unsafe {
        let _ = AdjustWindowRectExForDpi(&mut rc, style, false, ex_style, dpi);
    }
    let win_w = rc.right - rc.left;
    let win_h = rc.bottom - rc.top;

    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(mon, &mut mi).as_bool() {
            let work = mi.rcWork;
            let x = work.left + ((work.right - work.left) - win_w) / 2;
            let y = work.top + ((work.bottom - work.top) - win_h) / 2;
            return (x, y, win_w, win_h);
        }
    }
    (120, 120, win_w, win_h)
}

fn scale(px: i32, dpi: u32) -> i32 {
    mul_div(px, dpi as i32, 96)
}

fn mul_div(n: i32, num: i32, den: i32) -> i32 {
    if den == 0 {
        return n;
    }
    let prod = (n as i64) * (num as i64);
    let half = (den as i64) / 2;
    let adjusted = if prod >= 0 { prod + half } else { prod - half };
    (adjusted / (den as i64)) as i32
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}
