#![cfg(windows)]

use std::cell::RefCell;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use yap_core::config::AppConfig;
use yap_core::shortcut::{normalize_windows_vk, ShortcutCore, YapEvent};

use crate::paths;

/// Lower-IL injected flag bit (0x02) alongside `LLKHF_INJECTED` (0x10).
const LLKHF_LOWER_IL_INJECTED_BIT: u32 = 0x0000_0002;

/// `dwExtraInfo` of keys that tests send with `SendInput`. The hook accepts them like physical keys,
/// but only while a test control pipe is configured. Yap's own `Ctrl+V` doesn't carry it.
const TEST_KEY_TAG: usize = 0x5941_5054;

thread_local! {
    /// Hook context for `low_level_keyboard_proc`. Windows runs `WH_KEYBOARD_LL` callbacks on the
    /// thread that installed the hook, so no other thread needs it and every keystroke
    /// system-wide skips a global lock.
    static LOCAL_HOOK: RefCell<Option<Arc<HookShared>>> = const { RefCell::new(None) };
}

struct HookShared {
    core: Mutex<ShortcutCore>,
    event_tx: Mutex<Option<Sender<YapEvent>>>,
}

#[inline]
fn is_async_key_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code != HC_ACTION as i32 || l_param.0 == 0 {
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    }

    let kbd = &*(l_param.0 as *const KBDLLHOOKSTRUCT);

    // Ignore synthesized/injected keystrokes (e.g. our own SendInput Ctrl+V).
    if (kbd.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED_BIT)) != 0
        && !(kbd.dwExtraInfo == TEST_KEY_TAG && paths::instance().control_pipe.is_some())
    {
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    }

    let msg = w_param.0 as u32;
    let is_down = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param),
    };

    let is_extended = (kbd.flags.0 & LLKHF_EXTENDED.0) != 0;
    let Some(vk) = normalize_windows_vk(kbd.vkCode as u16, kbd.scanCode, is_extended) else {
        // AltGr's synthetic Left Ctrl prefix (scanCode 0x21D).
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    };

    let swallow = LOCAL_HOOK.with(|hook| {
        hook.borrow()
            .as_ref()
            .is_some_and(|shared| handle_key(shared, vk, is_down))
    });

    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
    }
}

/// Feeds one key to the shortcut core. Returns `true` if the key must not reach other apps.
fn handle_key(shared: &HookShared, vk: u16, is_down: bool) -> bool {
    let (emit_event, swallow) = {
        let mut core = match shared.core.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        core.handle_key(vk, is_down, Instant::now(), is_async_key_down)
    };

    // Dispatch on_event via a non-blocking channel so we never block the low-level hook callback
    // and never hold any lock while running caller code.
    if let Some(ev) = emit_event {
        let tx_guard = match shared.event_tx.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(tx) = tx_guard.as_ref() {
            let _ = tx.send(ev);
        }
    }

    swallow
}

/// Global Windows keyboard shortcut monitor backed by `SetWindowsHookExW(WH_KEYBOARD_LL)`.
pub struct ShortcutManager {
    shared: Arc<HookShared>,
    hook_thread_id: Option<u32>,
    hook_thread: Option<JoinHandle<()>>,
    dispatch_thread: Option<JoinHandle<()>>,
}

impl ShortcutManager {
    pub fn start(
        config: &AppConfig,
        on_event: Box<dyn Fn(YapEvent) + Send + Sync + 'static>,
    ) -> Result<Self, String> {
        let (event_tx, event_rx) = mpsc::channel::<YapEvent>();

        let shared = Arc::new(HookShared {
            core: Mutex::new(ShortcutCore::new(config)),
            event_tx: Mutex::new(Some(event_tx)),
        });

        let dispatch_thread = thread::Builder::new()
            .name("yap-shortcut-dispatch".to_string())
            .spawn(move || {
                while let Ok(ev) = event_rx.recv() {
                    on_event(ev);
                }
            })
            .map_err(|e| format!("failed to spawn shortcut dispatch thread: {e}"))?;

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let shared_for_hook = Arc::clone(&shared);

        let hook_thread = thread::Builder::new()
            .name("yap-shortcuts".to_string())
            .spawn(move || {
                unsafe {
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);

                    let tid = GetCurrentThreadId();
                    LOCAL_HOOK.with(|hook| *hook.borrow_mut() = Some(shared_for_hook));
                    let hook = match SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(low_level_keyboard_proc),
                        HINSTANCE::default(),
                        0,
                    ) {
                        Ok(h) => h,
                        Err(err) => {
                            let _ = ready_tx.send(Err(format!(
                                "SetWindowsHookExW(WH_KEYBOARD_LL) failed: {err}"
                            )));
                            return;
                        }
                    };

                    let _ = ready_tx.send(Ok(tid));

                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    let _ = UnhookWindowsHookEx(hook);
                    LOCAL_HOOK.with(|hook| hook.borrow_mut().take());
                }
            })
            .map_err(|e| format!("failed to spawn shortcut hook thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(tid)) => Ok(Self {
                shared,
                hook_thread_id: Some(tid),
                hook_thread: Some(hook_thread),
                dispatch_thread: Some(dispatch_thread),
            }),
            Ok(Err(err)) => {
                let _ = hook_thread.join();
                {
                    let mut tx_guard = match shared.event_tx.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    tx_guard.take();
                }
                let _ = dispatch_thread.join();
                Err(err)
            }
            Err(_) => Err("shortcut hook thread exited unexpectedly during startup".to_string()),
        }
    }

    pub fn update_config(&self, config: &AppConfig) {
        let mut core = match self.shared.core.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        core.update_config(config);
    }

    pub fn set_hud_visible(&self, visible: bool) {
        let mut core = match self.shared.core.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        core.set_hud_visible(visible);
    }

    pub fn set_paused(&self, paused: bool) {
        let mut core = match self.shared.core.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        core.set_paused(paused);
    }

    pub fn stop(&mut self) {
        if let Some(tid) = self.hook_thread_id.take() {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.hook_thread.take() {
            let _ = handle.join();
        }
        {
            let mut tx_guard = match self.shared.event_tx.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            tx_guard.take();
        }
        if let Some(handle) = self.dispatch_thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ShortcutManager {
    fn drop(&mut self) {
        self.stop();
    }
}
