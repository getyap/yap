#![cfg(windows)]

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self as async_mpsc, UnboundedSender};
use tokio::task::JoinHandle as TaskHandle;
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP,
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
const WM_APPLY_SHORTCUT_UPDATES: u32 = WM_APP + 1;

thread_local! {
    // WH_KEYBOARD_LL always runs on the installing thread.
    static LOCAL_HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

struct HookState {
    core: ShortcutCore,
    updates: Arc<HookUpdates>,
    event_tx: UnboundedSender<YapEvent>,
}

enum HookUpdate {
    Config(AppConfig),
    HudVisible(bool),
    Paused(bool),
}

#[derive(Default)]
struct HookUpdates {
    pending: AtomicBool,
    queue: Mutex<Vec<HookUpdate>>,
}

impl HookUpdates {
    fn push(&self, update: HookUpdate) {
        let mut queue = self.queue.lock().unwrap_or_else(|err| err.into_inner());
        queue.push(update);
        self.pending.store(true, Ordering::Release);
    }

    fn apply(&self, core: &mut ShortcutCore) {
        if !self.pending.load(Ordering::Acquire) {
            return;
        }
        let updates = {
            let mut queue = match self.queue.try_lock() {
                Ok(queue) => queue,
                Err(TryLockError::Poisoned(err)) => err.into_inner(),
                // A concurrent update can be applied on the next key. Never wait inside the hook.
                Err(TryLockError::WouldBlock) => return,
            };
            self.pending.store(false, Ordering::Relaxed);
            std::mem::take(&mut *queue)
        };
        for update in updates {
            match update {
                HookUpdate::Config(config) => core.update_config(&config),
                HookUpdate::HudVisible(visible) => core.set_hud_visible(visible),
                HookUpdate::Paused(paused) => core.set_paused(paused),
            }
        }
    }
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
        hook.borrow_mut()
            .as_mut()
            .is_some_and(|state| handle_key(state, vk, is_down))
    });

    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
    }
}

/// Feeds one key to the shortcut core. Returns `true` if the key must not reach other apps.
fn handle_key(state: &mut HookState, vk: u16, is_down: bool) -> bool {
    state.updates.apply(&mut state.core);
    let (emit_event, swallow) =
        state
            .core
            .handle_key(vk, is_down, Instant::now(), is_async_key_down);

    // The runtime delivers the event outside the hook thread.
    if let Some(ev) = emit_event {
        let _ = state.event_tx.send(ev);
    }

    swallow
}

/// Global Windows keyboard shortcut monitor backed by `SetWindowsHookExW(WH_KEYBOARD_LL)`.
pub struct ShortcutManager {
    updates: Arc<HookUpdates>,
    hook_thread_id: Option<u32>,
    hook_thread: Option<JoinHandle<()>>,
    dispatch_task: Option<TaskHandle<()>>,
}

impl ShortcutManager {
    pub fn start(
        rt: &Runtime,
        config: &AppConfig,
        on_event: Box<dyn Fn(YapEvent) + Send + Sync + 'static>,
    ) -> Result<Self, String> {
        let (event_tx, mut event_rx) = async_mpsc::unbounded_channel();

        let updates = Arc::new(HookUpdates::default());
        let hook_state = HookState {
            core: ShortcutCore::new(config),
            updates: Arc::clone(&updates),
            event_tx,
        };
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);

        let hook_thread = thread::Builder::new()
            .name("yap-shortcuts".to_string())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);

                let tid = GetCurrentThreadId();
                LOCAL_HOOK.with(|hook| *hook.borrow_mut() = Some(hook_state));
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
                    if msg.hwnd.0.is_null() && msg.message == WM_APPLY_SHORTCUT_UPDATES {
                        LOCAL_HOOK.with(|hook| {
                            if let Some(state) = hook.borrow_mut().as_mut() {
                                state.updates.apply(&mut state.core);
                            }
                        });
                        continue;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }

                let _ = UnhookWindowsHookEx(hook);
                LOCAL_HOOK.with(|hook| hook.borrow_mut().take());
            })
            .map_err(|e| format!("failed to spawn shortcut hook thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(tid)) => Ok(Self {
                updates,
                hook_thread_id: Some(tid),
                hook_thread: Some(hook_thread),
                dispatch_task: Some(rt.spawn(async move {
                    while let Some(ev) = event_rx.recv().await {
                        on_event(ev);
                    }
                })),
            }),
            Ok(Err(err)) => {
                let _ = hook_thread.join();
                Err(err)
            }
            Err(_) => Err("shortcut hook thread exited unexpectedly during startup".to_string()),
        }
    }

    pub fn update_config(&self, config: &AppConfig) {
        self.update(HookUpdate::Config(config.clone()));
    }

    pub fn set_hud_visible(&self, visible: bool) {
        self.update(HookUpdate::HudVisible(visible));
    }

    pub fn set_paused(&self, paused: bool) {
        self.update(HookUpdate::Paused(paused));
    }

    fn update(&self, update: HookUpdate) {
        self.updates.push(update);
        // Apply changes even if no user is typing (for example after CLI dictation).
        if let Some(tid) = self.hook_thread_id {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_APPLY_SHORTCUT_UPDATES, WPARAM(0), LPARAM(0));
            }
        }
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
        if let Some(task) = self.dispatch_task.take() {
            task.abort();
        }
    }
}

impl Drop for ShortcutManager {
    fn drop(&mut self) {
        self.stop();
    }
}
