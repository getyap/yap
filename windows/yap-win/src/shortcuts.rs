#![cfg(windows)]

use std::collections::HashSet;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU,
    VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_EXTENDED, LLKHF_INJECTED, MSG, PM_NOREMOVE, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use yap_core::config::AppConfig;
use yap_core::shortcut::{
    ModifierFlags, ShortcutAction, ShortcutBinding, ShortcutSignal, ShortcutStateMachine, YapEvent,
};

/// Window during which pressing another key while holding a solo-modifier PTT key
/// cancels the accidental hold so normal shortcuts (e.g. Right Ctrl+C) never misfire.
const CHORD_ABORT_WINDOW: Duration = Duration::from_millis(450);

/// Lower-IL injected flag bit (0x02) alongside `LLKHF_INJECTED` (0x10).
const LLKHF_LOWER_IL_INJECTED_BIT: u32 = 0x0000_0002;

const ALL_MODIFIER_VKS: [u16; 8] = [
    VK_LCONTROL.0,
    VK_RCONTROL.0,
    VK_LMENU.0,
    VK_RMENU.0,
    VK_LSHIFT.0,
    VK_RSHIFT.0,
    VK_LWIN.0,
    VK_RWIN.0,
];

/// Global slot pointing to the active hook context so the Win32 `WH_KEYBOARD_LL` callback can reach it.
static ACTIVE_HOOK: Mutex<Option<Arc<HookShared>>> = Mutex::new(None);

struct HookShared {
    core: Mutex<ShortcutCore>,
    event_tx: Mutex<Option<Sender<YapEvent>>>,
}

/// Pure keyboard shortcut state machine and tracking state (protected by `HookShared::core`).
struct ShortcutCore {
    push_to_talk: Option<ShortcutBinding>,
    hands_free: Option<ShortcutBinding>,
    paste_last: ShortcutBinding,
    hud_visible: bool,
    paused: bool,

    state_machine: ShortcutStateMachine,
    /// True while Push-to-Talk (hold) is actively holding a gesture.
    ptt_active: bool,
    /// Timestamp when a solo-modifier PTT hold started (for chord-abort protection).
    solo_hold_started_at: Option<Instant>,
    /// True while a combo Hands-Free key is down so autorepeats and keyUp are swallowed.
    hands_free_combo_down: bool,
    /// True while a solo-modifier Hands-Free key is pressed and no other key has been pressed.
    hands_free_solo_pending: bool,
    /// True while Paste-Last combo is held down (fires on release).
    paste_last_down: bool,
    /// True if Paste-Last main keyDown was swallowed (so its matching keyUp is also swallowed).
    paste_last_key_swallowed: bool,
    /// True if Esc keyDown was swallowed while HUD was visible (so matching keyUp is also swallowed).
    esc_swallowed: bool,

    /// Currently pressed VKs (both modifier and non-modifier) for autorepeat detection and modifier tracking.
    pressed_vks: HashSet<u16>,
    /// Currently held non-modifier VKs (for mid-hold modifier addition matching a Hands-Free combo).
    held_non_mod_keys: HashSet<u16>,
}

impl ShortcutCore {
    fn new(config: &AppConfig) -> Self {
        Self {
            push_to_talk: config.push_to_talk,
            hands_free: config.hands_free,
            paste_last: config.paste_last,
            hud_visible: false,
            paused: false,
            state_machine: ShortcutStateMachine::new(),
            ptt_active: false,
            solo_hold_started_at: None,
            hands_free_combo_down: false,
            hands_free_solo_pending: false,
            paste_last_down: false,
            paste_last_key_swallowed: false,
            esc_swallowed: false,
            pressed_vks: HashSet::new(),
            held_non_mod_keys: HashSet::new(),
        }
    }

    fn update_config(&mut self, config: &AppConfig) {
        self.push_to_talk = config.push_to_talk;
        self.hands_free = config.hands_free;
        self.paste_last = config.paste_last;
    }

    fn set_hud_visible(&mut self, visible: bool) {
        self.hud_visible = visible;
        if !visible {
            self.state_machine.esc_down = false;
        }
    }

    fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.reset_tracking();
        }
    }

    fn reset_tracking(&mut self) {
        self.ptt_active = false;
        self.solo_hold_started_at = None;
        self.hands_free_combo_down = false;
        self.hands_free_solo_pending = false;
        self.paste_last_down = false;
        self.paste_last_key_swallowed = false;
        self.esc_swallowed = false;
        self.pressed_vks.clear();
        self.held_non_mod_keys.clear();
        self.state_machine = ShortcutStateMachine::new();
    }

    /// Reconciles all modifier VKs other than `current_vk` against OS async key state
    /// to heal any missed key-up events (e.g., after UAC prompts or lock screen).
    fn reconcile_other_modifiers(&mut self, current_vk: u16, is_key_down_fn: impl Fn(u16) -> bool) {
        for &mod_vk in &ALL_MODIFIER_VKS {
            if mod_vk == current_vk {
                continue;
            }
            if is_key_down_fn(mod_vk) {
                self.pressed_vks.insert(mod_vk);
            } else {
                self.pressed_vks.remove(&mod_vk);
            }
        }
    }

    fn current_modifiers(&self) -> ModifierFlags {
        let mut flags = ModifierFlags::NONE;
        if self.pressed_vks.contains(&VK_LCONTROL.0) || self.pressed_vks.contains(&VK_RCONTROL.0) {
            flags.insert(ModifierFlags::CTRL);
        }
        if self.pressed_vks.contains(&VK_LMENU.0) || self.pressed_vks.contains(&VK_RMENU.0) {
            flags.insert(ModifierFlags::ALT);
        }
        if self.pressed_vks.contains(&VK_LSHIFT.0) || self.pressed_vks.contains(&VK_RSHIFT.0) {
            flags.insert(ModifierFlags::SHIFT);
        }
        if self.pressed_vks.contains(&VK_LWIN.0) || self.pressed_vks.contains(&VK_RWIN.0) {
            flags.insert(ModifierFlags::WIN);
        }
        flags
    }

    fn has_other_modifier_vk_down(&self, vk: u16) -> bool {
        ALL_MODIFIER_VKS
            .iter()
            .any(|&m| m != vk && self.pressed_vks.contains(&m))
    }

    /// Processes one low-level key event. Returns `(Option<YapEvent>, should_swallow)`.
    fn handle_key(
        &mut self,
        vk: u16,
        is_down: bool,
        now: Instant,
        is_key_down_fn: impl Fn(u16) -> bool,
    ) -> (Option<YapEvent>, bool) {
        if self.paused {
            return (None, false);
        }

        // Reconcile other modifier keys from GetAsyncKeyState before updating current `vk`.
        self.reconcile_other_modifiers(vk, is_key_down_fn);

        let is_mod = ShortcutBinding::is_modifier_vk(vk);
        let is_repeat = if is_down {
            !self.pressed_vks.insert(vk)
        } else {
            self.pressed_vks.remove(&vk);
            false
        };

        if !is_mod {
            if is_down {
                self.held_non_mod_keys.insert(vk);
            } else {
                self.held_non_mod_keys.remove(&vk);
            }
        }

        // Windows sends repeated WM_KEYDOWN messages while a modifier key is held down.
        // Ignore modifier autorepeats so they don't re-trigger or trigger chord-abort.
        if is_mod && is_down && is_repeat {
            return (None, false);
        }

        let mods = self.current_modifiers();
        let ptt = self.push_to_talk;
        let hf = self.hands_free;
        let paste = self.paste_last;

        let mut emit_event: Option<YapEvent> = None;
        let mut swallow = false;

        // 1. Esc dismiss (only while HUD is visible, or swallowing the matching keyUp of a swallowed Esc).
        //    Also allow Esc to dismiss while actively holding PTT so users can cancel mid-hold.
        if vk == VK_ESCAPE.0 {
            if is_down && self.hud_visible && (mods.is_empty() || self.ptt_active) {
                if self.ptt_active {
                    self.ptt_active = false;
                    self.solo_hold_started_at = None;
                    self.state_machine.hold_down = false;
                }
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Pressed, ShortcutAction::Dismiss);
                self.esc_swallowed = true;
                swallow = true;
            } else if !is_down && (self.esc_swallowed || (self.hud_visible && mods.is_empty())) {
                self.esc_swallowed = false;
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Released, ShortcutAction::Dismiss);
                swallow = true;
            }
        }

        // 2. Hands-Free shortcut (checked before Push-to-Talk so seamless hold -> hands-free lock-in works
        //    both when adding a key like Right Ctrl -> Ctrl+Space AND when adding a modifier mid-hold like Right Ctrl -> Ctrl+Shift).
        if !swallow {
            if let Some(hf) = hf {
                if hf.is_modifier_chord() {
                    // Multi-modifier-only chord (e.g. Ctrl+Shift):
                    // - Arms when exact required modifier set is held with no regular keys down.
                    // - If already in a Push-to-Talk hold (e.g. holding Right Ctrl then tapping Shift),
                    //   immediately locks into Hands-Free seamlessly.
                    // - Cancels if any regular key (e.g. Ctrl+Shift+T) or extra modifier is pressed.
                    // - Fires ToggleHandsFree on releasing the first modifier of the chord.
                    if is_mod {
                        if is_down {
                            if mods == hf.modifiers && self.held_non_mod_keys.is_empty() {
                                if self.ptt_active {
                                    self.hands_free_solo_pending = false;
                                    self.ptt_active = false;
                                    self.solo_hold_started_at = None;
                                    emit_event = self
                                        .state_machine
                                        .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                                } else {
                                    self.hands_free_solo_pending = true;
                                }
                            } else if !is_superset(hf.modifiers, mods) {
                                self.hands_free_solo_pending = false;
                            }
                        } else if self.hands_free_solo_pending {
                            self.hands_free_solo_pending = false;
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                        }
                    } else if is_down {
                        // Any regular key (e.g. Ctrl+Shift+T / Ctrl+Shift+P) aborts the modifier chord.
                        self.hands_free_solo_pending = false;
                    }
                } else if hf.is_modifier_only {
                    if is_mod && vk == hf.vk_code {
                        let extra_mods = self.has_other_modifier_vk_down(vk);
                        if is_down {
                            if !extra_mods
                                && !self.hands_free_solo_pending
                                && self.held_non_mod_keys.is_empty()
                            {
                                self.hands_free_solo_pending = true;
                            } else if extra_mods {
                                self.hands_free_solo_pending = false;
                            }
                        } else if self.hands_free_solo_pending {
                            self.hands_free_solo_pending = false;
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                        }
                    } else if is_down {
                        // Another key or modifier was pressed while solo Hands-Free modifier was pending.
                        self.hands_free_solo_pending = false;
                    }
                } else {
                    if !is_mod && is_down && vk == hf.vk_code && mods == hf.modifiers {
                        swallow = true;
                        if !is_repeat {
                            self.hands_free_combo_down = true;
                            // Disarm active Push-to-Talk hold so releasing the shared modifier won't fire StopHold.
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                        }
                    } else if is_mod
                        && is_down
                        && self.held_non_mod_keys.contains(&hf.vk_code)
                        && mods == hf.modifiers
                    {
                        // User held a combo key and added a modifier mid-hold -> lock into Hands-Free!
                        if !self.hands_free_combo_down {
                            self.hands_free_combo_down = true;
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                        }
                    } else if !is_mod && is_down && is_repeat && vk == hf.vk_code {
                        if self.hands_free_combo_down {
                            swallow = true;
                        }
                    } else if !is_mod && !is_down && vk == hf.vk_code {
                        if self.hands_free_combo_down {
                            self.hands_free_combo_down = false;
                            swallow = true;
                        }
                    }
                }
            }
        }

        // 3. Push-to-Talk (hold) shortcut
        if !swallow && emit_event.is_none() {
            if let Some(ptt) = ptt {
                if ptt.is_modifier_chord() {
                    // Multi-modifier chord for Push-to-Talk (e.g. hold Ctrl+Shift, release either to stop).
                    if is_mod {
                        if is_down {
                            if mods == ptt.modifiers
                                && !self.ptt_active
                                && self.held_non_mod_keys.is_empty()
                            {
                                self.ptt_active = true;
                                self.solo_hold_started_at = Some(now);
                                emit_event = self
                                    .state_machine
                                    .handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk);
                            } else if self.ptt_active && !is_superset(ptt.modifiers, mods) {
                                // Extra modifier added outside the chord within abort window -> dismiss.
                                if self
                                    .solo_hold_started_at
                                    .map(|t| now.saturating_duration_since(t) <= CHORD_ABORT_WINDOW)
                                    .unwrap_or(false)
                                {
                                    self.ptt_active = false;
                                    self.solo_hold_started_at = None;
                                    let _ = self.state_machine.handle(
                                        ShortcutSignal::Released,
                                        ShortcutAction::PushToTalk,
                                    );
                                    emit_event = Some(YapEvent::Dismiss);
                                }
                            }
                        } else if self.ptt_active && !is_superset(mods, ptt.modifiers) {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        }
                    } else if is_down && self.ptt_active {
                        if self
                            .solo_hold_started_at
                            .map(|t| now.saturating_duration_since(t) <= CHORD_ABORT_WINDOW)
                            .unwrap_or(false)
                        {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            let _ = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                            emit_event = Some(YapEvent::Dismiss);
                        }
                    }
                } else if ptt.is_modifier_only {
                    let part_of_hands_free = hf
                        .map(|h| !h.modifiers.is_empty() && is_superset(h.modifiers, mods))
                        .unwrap_or(false);

                    if is_mod && vk == ptt.vk_code {
                        let extra_mods = self.has_other_modifier_vk_down(vk);
                        if is_down {
                            if !extra_mods
                                && !self.ptt_active
                                && self.held_non_mod_keys.is_empty()
                            {
                                self.ptt_active = true;
                                self.solo_hold_started_at = Some(now);
                                emit_event = self
                                    .state_machine
                                    .handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk);
                            } else if extra_mods && self.ptt_active && !part_of_hands_free {
                                self.ptt_active = false;
                                self.solo_hold_started_at = None;
                                let _ = self
                                    .state_machine
                                    .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                                emit_event = Some(YapEvent::Dismiss);
                            }
                        } else if self.ptt_active {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        }
                    } else if is_mod && is_down {
                        // Another modifier was pressed while holding the solo PTT modifier.
                        // Cancel/dismiss if within chord-abort window and not building toward Hands-Free.
                        if self.ptt_active
                            && !part_of_hands_free
                            && self
                                .solo_hold_started_at
                                .map(|t| now.saturating_duration_since(t) <= CHORD_ABORT_WINDOW)
                                .unwrap_or(false)
                        {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            let _ = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                            emit_event = Some(YapEvent::Dismiss);
                        }
                    } else if !is_mod && is_down {
                        // A non-Hands-Free key was pressed while holding the solo PTT modifier
                        // (e.g. Right Ctrl+C): abort the accidental hold within the chord-abort window.
                        if self.ptt_active
                            && self
                                .solo_hold_started_at
                                .map(|t| now.saturating_duration_since(t) <= CHORD_ABORT_WINDOW)
                                .unwrap_or(false)
                        {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            let _ = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                            emit_event = Some(YapEvent::Dismiss);
                        }
                    }
                } else {
                    // Modifier + key combo for Push-to-Talk
                    if !is_mod && is_down && vk == ptt.vk_code && mods == ptt.modifiers {
                        swallow = true;
                        if !is_repeat {
                            self.ptt_active = true;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk);
                        }
                    } else if !is_mod && is_down && is_repeat && vk == ptt.vk_code {
                        if self.ptt_active {
                            swallow = true;
                        }
                    } else if !is_mod && !is_down && vk == ptt.vk_code {
                        if self.ptt_active {
                            self.ptt_active = false;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                            swallow = true;
                        }
                    } else if is_mod && !is_down {
                        // Releasing a required modifier before the main key ends Push-to-Talk.
                        if self.ptt_active && !is_superset(mods, ptt.modifiers) {
                            self.ptt_active = false;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        }
                    }
                }
            }
        }

        // 4. Paste-Last shortcut (fires on release)
        if !swallow && !paste.is_modifier_only {
            if !is_mod && is_down && vk == paste.vk_code && mods == paste.modifiers {
                swallow = true;
                self.paste_last_key_swallowed = true;
                if !is_repeat {
                    self.paste_last_down = true;
                    let _ = self
                        .state_machine
                        .handle(ShortcutSignal::Pressed, ShortcutAction::PasteLast);
                }
            } else if !is_mod && is_down && is_repeat && vk == paste.vk_code {
                if self.paste_last_down || self.paste_last_key_swallowed {
                    swallow = true;
                }
            } else if !is_mod && !is_down && vk == paste.vk_code {
                if self.paste_last_down {
                    self.paste_last_down = false;
                    self.paste_last_key_swallowed = false;
                    emit_event = self
                        .state_machine
                        .handle(ShortcutSignal::Released, ShortcutAction::PasteLast);
                    swallow = true;
                } else if self.paste_last_key_swallowed {
                    self.paste_last_key_swallowed = false;
                    swallow = true;
                }
            } else if is_mod && !is_down {
                if self.paste_last_down && !is_superset(mods, paste.modifiers) {
                    self.paste_last_down = false;
                    emit_event = self
                        .state_machine
                        .handle(ShortcutSignal::Released, ShortcutAction::PasteLast);
                }
            }
        }

        (emit_event, swallow)
    }
}

#[inline]
fn is_superset(superset: ModifierFlags, subset: ModifierFlags) -> bool {
    (superset.bits() & subset.bits()) == subset.bits()
}

/// Normalizes generic modifier VKs to side-specific VKs when possible.
#[inline]
fn normalize_vk(raw_vk: u16, scan_code: u32, is_extended: bool) -> u16 {
    if raw_vk == VK_CONTROL.0 {
        if is_extended {
            VK_RCONTROL.0
        } else {
            VK_LCONTROL.0
        }
    } else if raw_vk == VK_MENU.0 {
        if is_extended {
            VK_RMENU.0
        } else {
            VK_LMENU.0
        }
    } else if raw_vk == VK_SHIFT.0 {
        if scan_code == 0x36 {
            VK_RSHIFT.0
        } else {
            VK_LSHIFT.0
        }
    } else {
        raw_vk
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
    if (kbd.flags.0 & (LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED_BIT)) != 0 {
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    }

    let msg = w_param.0 as u32;
    let is_down = match msg {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param),
    };

    // Ignore synthetic Left Ctrl prefix emitted by Windows AltGr (scanCode 0x21D).
    if kbd.vkCode as u16 == VK_LCONTROL.0 && kbd.scanCode == 0x21D {
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    }

    let is_extended = (kbd.flags.0 & LLKHF_EXTENDED.0) != 0;
    let vk = normalize_vk(kbd.vkCode as u16, kbd.scanCode, is_extended);

    // Clone the Arc out quickly without holding the global mutex during processing.
    let shared = {
        let guard = match ACTIVE_HOOK.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.clone()
    };

    let Some(shared) = shared else {
        return CallNextHookEx(HHOOK::default(), n_code, w_param, l_param);
    };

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

    if swallow {
        LRESULT(1)
    } else {
        CallNextHookEx(HHOOK::default(), n_code, w_param, l_param)
    }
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

        // Publish our shared context for the Win32 hook callback.
        {
            let mut active = match ACTIVE_HOOK.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            *active = Some(Arc::clone(&shared));
        }

        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<u32, String>>(1);
        let shared_for_hook = Arc::clone(&shared);

        let hook_thread = thread::Builder::new()
            .name("yap-shortcuts".to_string())
            .spawn(move || {
                unsafe {
                    // Force creation of this thread's message queue before reporting the thread ID.
                    let mut msg = MSG::default();
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);

                    let tid = GetCurrentThreadId();
                    let hook = match SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(low_level_keyboard_proc),
                        HINSTANCE::default(),
                        0,
                    ) {
                        Ok(h) => h,
                        Err(err) => {
                            let _ = ready_tx
                                .send(Err(format!("SetWindowsHookExW(WH_KEYBOARD_LL) failed: {err}")));
                            return;
                        }
                    };

                    let _ = ready_tx.send(Ok(tid));

                    // Standard Win32 message loop required for WH_KEYBOARD_LL callbacks.
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    let _ = UnhookWindowsHookEx(hook);
                }

                // Clear global active pointer if it still points to this instance.
                let mut active = match ACTIVE_HOOK.lock() {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
                if active
                    .as_ref()
                    .map(|curr| Arc::ptr_eq(curr, &shared_for_hook))
                    .unwrap_or(false)
                {
                    *active = None;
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
                // Clean up global slot and threads on hook install failure.
                {
                    let mut active = match ACTIVE_HOOK.lock() {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    if active
                        .as_ref()
                        .map(|curr| Arc::ptr_eq(curr, &shared))
                        .unwrap_or(false)
                    {
                        *active = None;
                    }
                }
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
        // Clear global hook slot defensively in case thread exit didn't run.
        {
            let mut active = match ACTIVE_HOOK.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            if active
                .as_ref()
                .map(|curr| Arc::ptr_eq(curr, &self.shared))
                .unwrap_or(false)
            {
                *active = None;
            }
        }
        // Close the event channel so the dispatch thread exits cleanly.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn press(core: &mut ShortcutCore, vk: u16, now: Instant) -> (Option<YapEvent>, bool) {
        let held = core.pressed_vks.clone();
        core.handle_key(vk, true, now, |k| held.contains(&k))
    }

    fn release(core: &mut ShortcutCore, vk: u16, now: Instant) -> (Option<YapEvent>, bool) {
        let held = core.pressed_vks.clone();
        core.handle_key(vk, false, now, |k| held.contains(&k))
    }

    #[test]
    fn ctrl_shift_hands_free_toggles_on_clean_tap_and_ignores_ctrl_shift_t() {
        let mut cfg = AppConfig::default();
        cfg.hands_free = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::SHIFT,
        ));
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        // Clean Ctrl+Shift tap fires ToggleHandsFree on release of first modifier, not second.
        assert_eq!(press(&mut core, VK_LCONTROL.0, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT.0, t0), (None, false));
        assert_eq!(
            release(&mut core, VK_LSHIFT.0, t0),
            (Some(YapEvent::ToggleHandsFree), false)
        );
        assert_eq!(release(&mut core, VK_LCONTROL.0, t0), (None, false));

        // Pressing Ctrl+Shift+T (e.g. reopen Chrome tab) must NOT trigger Hands-Free.
        assert_eq!(press(&mut core, VK_LCONTROL.0, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT.0, t0), (None, false));
        assert_eq!(press(&mut core, 0x54, t0), (None, false)); // 'T'
        assert_eq!(release(&mut core, 0x54, t0), (None, false));
        assert_eq!(release(&mut core, VK_LSHIFT.0, t0), (None, false));
        assert_eq!(release(&mut core, VK_LCONTROL.0, t0), (None, false));

        // Adding Alt (Ctrl+Shift+Alt) must NOT trigger Ctrl+Shift.
        assert_eq!(press(&mut core, VK_LCONTROL.0, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT.0, t0), (None, false));
        assert_eq!(press(&mut core, VK_LMENU.0, t0), (None, false));
        assert_eq!(release(&mut core, VK_LMENU.0, t0), (None, false));
        assert_eq!(release(&mut core, VK_LSHIFT.0, t0), (None, false));
        assert_eq!(release(&mut core, VK_LCONTROL.0, t0), (None, false));
    }

    #[test]
    fn right_ctrl_ptt_locks_into_ctrl_shift_hands_free_mid_hold() {
        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::default_push_to_talk()); // Right Ctrl
        cfg.hands_free = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::SHIFT,
        ));
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        assert_eq!(
            press(&mut core, VK_RCONTROL.0, t0),
            (Some(YapEvent::StartHold), false)
        );
        // Pressing Shift while holding Right Ctrl upgrades seamlessly into Hands-Free!
        assert_eq!(
            press(&mut core, VK_LSHIFT.0, t0 + Duration::from_millis(200)),
            (Some(YapEvent::ToggleHandsFree), false)
        );
        // Releasing both keys must NOT fire StopHold or double-toggle Hands-Free.
        assert_eq!(
            release(&mut core, VK_LSHIFT.0, t0 + Duration::from_millis(250)),
            (None, false)
        );
        assert_eq!(
            release(&mut core, VK_RCONTROL.0, t0 + Duration::from_millis(300)),
            (None, false)
        );
    }

    #[test]
    fn ctrl_shift_push_to_talk_starts_stops_and_aborts_on_chord() {
        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::SHIFT,
        ));
        cfg.hands_free = None;
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        assert_eq!(press(&mut core, VK_LCONTROL.0, t0), (None, false));
        assert_eq!(
            press(&mut core, VK_LSHIFT.0, t0),
            (Some(YapEvent::StartHold), false)
        );
        assert_eq!(
            release(&mut core, VK_LSHIFT.0, t0 + Duration::from_millis(600)),
            (Some(YapEvent::StopHold), false)
        );
        assert_eq!(
            release(&mut core, VK_LCONTROL.0, t0 + Duration::from_millis(650)),
            (None, false)
        );

        // Quick Ctrl+Shift+C within chord-abort window dismisses accidental hold.
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(press(&mut core, VK_LCONTROL.0, t1), (None, false));
        assert_eq!(
            press(&mut core, VK_LSHIFT.0, t1),
            (Some(YapEvent::StartHold), false)
        );
        assert_eq!(
            press(&mut core, 0x43, t1 + Duration::from_millis(100)),
            (Some(YapEvent::Dismiss), false)
        );
    }
}
