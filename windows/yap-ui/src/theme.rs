//! Fluent 2 Dark and Light color palettes plus Windows 11 DWM Mica/dark-mode helpers.

#[derive(Debug, Clone, Copy)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn hex(rgb: u32, a: f32) -> Self {
        Self {
            r: ((rgb >> 16) & 0xFF) as f32 / 255.0,
            g: ((rgb >> 8) & 0xFF) as f32 / 255.0,
            b: (rgb & 0xFF) as f32 / 255.0,
            a,
        }
    }

    pub const fn rgb(rgb: u32) -> Self {
        Self::hex(rgb, 1.0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_fallback: u32,
    pub bg: Rgba,
    pub bg_mica_tint: Rgba,
    pub card: Rgba,
    pub card_hover: Rgba,
    pub card_selected: Rgba,
    pub card_border: Rgba,
    pub card_border_accent: Rgba,
    pub control: Rgba,
    pub control_hover: Rgba,
    pub control_border: Rgba,
    pub divider: Rgba,
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub accent: Rgba,
    pub accent_hover: Rgba,
    pub accent_text: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub danger_hover: Rgba,
    pub highlight_bg: Rgba,
    pub badge_bg: Rgba,
    pub modal_scrim: Rgba,
    pub modal_bg: Rgba,
    pub scrollbar_thumb: Rgba,
    pub edit_bg_rgb: u32,
    pub edit_text_rgb: u32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            dark: true,
            bg_fallback: 0x1E1E1E,
            bg: Rgba::rgb(0x1E1E1E),
            bg_mica_tint: Rgba::hex(0x1A1A1A, 0.25),
            card: Rgba::hex(0x2B2B2B, 0.88),
            card_hover: Rgba::hex(0x333333, 0.94),
            card_selected: Rgba::hex(0x2B3A46, 0.92),
            card_border: Rgba::hex(0xFFFFFF, 0.085),
            card_border_accent: Rgba::hex(0x60CDFF, 0.65),
            control: Rgba::hex(0x383838, 0.92),
            control_hover: Rgba::hex(0x444444, 0.96),
            control_border: Rgba::hex(0xFFFFFF, 0.10),
            divider: Rgba::hex(0xFFFFFF, 0.09),
            text_primary: Rgba::hex(0xFFFFFF, 0.96),
            text_secondary: Rgba::hex(0xFFFFFF, 0.70),
            text_tertiary: Rgba::hex(0xFFFFFF, 0.48),
            accent: Rgba::rgb(0x60CDFF),
            accent_hover: Rgba::rgb(0x7AD6FF),
            accent_text: Rgba::rgb(0x00131C),
            success: Rgba::rgb(0x6CCB5F),
            warning: Rgba::rgb(0xFCE100),
            danger: Rgba::rgb(0xD9413A),
            danger_hover: Rgba::rgb(0xE85750),
            highlight_bg: Rgba::hex(0xFCE100, 0.30),
            badge_bg: Rgba::hex(0x60CDFF, 0.18),
            modal_scrim: Rgba::hex(0x000000, 0.56),
            modal_bg: Rgba::rgb(0x2B2B2B),
            scrollbar_thumb: Rgba::hex(0xFFFFFF, 0.24),
            edit_bg_rgb: 0x262626,
            edit_text_rgb: 0xF5F5F5,
        }
    }

    pub fn light() -> Self {
        Self {
            dark: false,
            bg_fallback: 0xF3F3F3,
            bg: Rgba::rgb(0xF3F3F3),
            bg_mica_tint: Rgba::hex(0xF3F3F3, 0.35),
            card: Rgba::hex(0xFFFFFF, 0.92),
            card_hover: Rgba::hex(0xFBFBFB, 0.98),
            card_selected: Rgba::hex(0xEBF5FC, 0.96),
            card_border: Rgba::hex(0x000000, 0.08),
            card_border_accent: Rgba::hex(0x005FB8, 0.65),
            control: Rgba::hex(0xFFFFFF, 0.92),
            control_hover: Rgba::hex(0xF5F5F5, 0.98),
            control_border: Rgba::hex(0x000000, 0.12),
            divider: Rgba::hex(0x000000, 0.08),
            text_primary: Rgba::rgb(0x1A1A1A),
            text_secondary: Rgba::rgb(0x5A5A5A),
            text_tertiary: Rgba::rgb(0x808080),
            accent: Rgba::rgb(0x005FB8),
            accent_hover: Rgba::rgb(0x1971C2),
            accent_text: Rgba::rgb(0xFFFFFF),
            success: Rgba::rgb(0x0F7B0F),
            warning: Rgba::rgb(0x9D5D00),
            danger: Rgba::rgb(0xC42B1C),
            danger_hover: Rgba::rgb(0xB1271A),
            highlight_bg: Rgba::hex(0xFFE600, 0.48),
            badge_bg: Rgba::hex(0x005FB8, 0.12),
            modal_scrim: Rgba::hex(0x000000, 0.32),
            modal_bg: Rgba::rgb(0xFFFFFF),
            scrollbar_thumb: Rgba::hex(0x000000, 0.24),
            edit_bg_rgb: 0xFFFFFF,
            edit_text_rgb: 0x1A1A1A,
        }
    }

    pub fn current() -> Self {
        if is_dark_mode() {
            Self::dark()
        } else {
            Self::light()
        }
    }
}

#[cfg(not(windows))]
pub fn is_dark_mode() -> bool {
    true
}

#[cfg(windows)]
pub fn is_dark_mode() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
        REG_DWORD, REG_VALUE_TYPE,
    };

    unsafe {
        let mut key = HKEY::default();
        let status = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            0,
            KEY_READ,
            &mut key,
        );
        if status != ERROR_SUCCESS {
            return true;
        }
        let mut value: u32 = 0;
        let mut value_type = REG_VALUE_TYPE::default();
        let mut size = std::mem::size_of::<u32>() as u32;
        let q = RegQueryValueExW(
            key,
            w!("AppsUseLightTheme"),
            None,
            Some(&mut value_type),
            Some(&mut value as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(key);
        if q == ERROR_SUCCESS && value_type == REG_DWORD {
            value == 0
        } else {
            true
        }
    }
}

/// Applies Windows 11 dark/light mode, rounded corners, Mica backdrop, and caption color.
/// Returns `true` when DWM accepted the Mica backdrop request (Windows 11 22H2+).
#[cfg(windows)]
pub fn apply_window_chrome(hwnd: windows::Win32::Foundation::HWND, palette: &Palette) -> bool {
    use std::ffi::c_void;
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
        DWMWCP_ROUND, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWA_WINDOW_CORNER_PREFERENCE,
    };
    use windows::Win32::UI::Controls::MARGINS;

    const DWMSBT_MAINWINDOW: i32 = 2;
    const DWMWA_CAPTION_COLOR: i32 = 35;
    const DWMWA_TEXT_COLOR: i32 = 36;

    let to_colorref = |rgb: u32| -> u32 {
        let r = (rgb >> 16) & 0xFF;
        let g = (rgb >> 8) & 0xFF;
        let b = rgb & 0xFF;
        r | (g << 8) | (b << 16)
    };

    unsafe {
        let dark: i32 = if palette.dark { 1 } else { 0 };
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let corner = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let caption = to_colorref(palette.bg_fallback);
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_CAPTION_COLOR),
            &caption as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let text = to_colorref(if palette.dark { 0xF5F5F5 } else { 0x1A1A1A });
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWINDOWATTRIBUTE(DWMWA_TEXT_COLOR),
            &text as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let backdrop = DWMSBT_MAINWINDOW;
        let mica_ok = DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            &backdrop as *const i32 as *const c_void,
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok();

        if mica_ok {
            let margins = MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            };
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
        mica_ok
    }
}
