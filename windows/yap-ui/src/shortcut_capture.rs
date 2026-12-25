//! Physical keyboard hook (`WH_KEYBOARD_LL`) used while capturing a shortcut in Settings.

#![cfg(windows)]

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, PostMessageW, SetWindowsHookExW, UnhookWindowsHookEx,
    HHOOK, KBDLLHOOKSTRUCT, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use crate::proto::{modifier_mask_display, ShortcutBinding};
use crate::state::ShortcutCaptureCore;

pub const WM_SHORTCUT_CAPTURE_TICK: u32 = WM_APP + 0x52;

const INJECTED_MASK: u32 = 0x12; // LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED

struct HookState {
    hwnd: isize,
    hook: isize,
    core: ShortcutCaptureCore,
}

thread_local! {
    static ACTIVE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

pub fn start(hwnd: HWND, allow_modifier_only: bool) -> bool {
    stop();
    let hmod = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let Ok(hook) = (unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), hmod, 0) }) else {
        return false;
    };
    ACTIVE.with(|cell| {
        *cell.borrow_mut() = Some(HookState {
            hwnd: hwnd.0 as isize,
            hook: hook.0 as isize,
            core: ShortcutCaptureCore::new(allow_modifier_only),
        });
    });
    true
}

pub fn stop() {
    ACTIVE.with(|cell| {
        if let Some(state) = cell.borrow_mut().take() {
            unsafe {
                let _ = UnhookWindowsHookEx(HHOOK(state.hook as *mut _));
            }
        }
    });
}

/// Returns `(preview, finished_binding_or_cancelled)`.
pub fn poll() -> (String, Option<Option<ShortcutBinding>>) {
    ACTIVE.with(|cell| {
        let borrow = cell.borrow();
        let Some(state) = borrow.as_ref() else {
            return (String::new(), None);
        };
        let preview = modifier_mask_display(state.core.modifiers());
        let done = state
            .core
            .is_finished()
            .then(|| state.core.binding().cloned());
        (preview, done)
    })
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code != 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    let msg = wparam.0 as u32;
    let is_down = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return CallNextHookEx(None, code, wparam, lparam),
    };

    let info = &*(lparam.0 as *const KBDLLHOOKSTRUCT);
    let extended = (info.flags.0 & 1) != 0;
    let Some(vk) = ShortcutCaptureCore::physical_vk(info.vkCode as u16, info.scanCode, extended)
    else {
        return LRESULT(1); // Swallow AltGr synthetic Left Ctrl.
    };
    if (info.flags.0 & INJECTED_MASK) != 0 {
        return CallNextHookEx(None, code, wparam, lparam);
    }

    let (notify_hwnd, swallow) = ACTIVE.with(|cell| {
        let mut borrow = cell.borrow_mut();
        let Some(state) = borrow.as_mut() else {
            return (0isize, false);
        };
        let fg = GetForegroundWindow().0 as isize;
        if state.core.is_finished() || fg != state.hwnd {
            return (0, false);
        }
        if !is_down && !state.core.contains_pressed(vk) {
            return (0, false);
        }
        let changed = state.core.handle_key(vk, is_down);
        (if changed { state.hwnd } else { 0 }, true)
    });

    if !swallow {
        return CallNextHookEx(None, code, wparam, lparam);
    }
    if notify_hwnd != 0 {
        let _ = PostMessageW(
            HWND(notify_hwnd as *mut _),
            WM_SHORTCUT_CAPTURE_TICK,
            WPARAM(0),
            LPARAM(0),
        );
    }
    LRESULT(1)
}
