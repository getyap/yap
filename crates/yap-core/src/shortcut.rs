use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::AppConfig;

/// App-level events driven by global shortcuts, tray menu, CLI, and HUD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum YapEvent {
    /// Press Push-to-Talk (hold) shortcut.
    StartHold,
    /// Release Push-to-Talk (hold) shortcut.
    StopHold,
    /// Press Hands-Free (toggle) shortcut: starts hands-free from idle, locks in from hold, or stops hands-free.
    ToggleHandsFree,
    /// Generic toggle (used by CLI `--toggle` and tray Start/Stop Recording).
    Toggle,
    /// Explicit stop (used by the HUD Stop button).
    Stop,
    Retry,
    PasteLast,
    CopyLast,
    Dismiss,
    Quit,
}

/// Modifier flags stored independently of Win32 APIs so `yap-core` stays portable & testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct ModifierFlags(pub u32);

impl ModifierFlags {
    pub const NONE: Self = Self(0);
    pub const CTRL: Self = Self(1 << 0);
    pub const ALT: Self = Self(1 << 1);
    pub const SHIFT: Self = Self(1 << 2);
    pub const WIN: Self = Self(1 << 3);

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn bits(self) -> u32 {
        self.0
    }
}

impl BitOr for ModifierFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

impl BitAnd for ModifierFlags {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

impl BitOrAssign for ModifierFlags {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl BitAndAssign for ModifierFlags {
    fn bitand_assign(&mut self, rhs: Self) {
        self.0 &= rhs.0;
    }
}

/// A keyboard shortcut: a modifier+key combo (e.g. `Ctrl+Space`, `Ctrl+Alt+V`),
/// a single modifier key (e.g. `Right Ctrl`), or a multi-modifier chord (e.g. `Ctrl+Shift`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ShortcutBinding {
    /// Windows virtual-key code (`VK_*`), or `0` for a multi-modifier chord.
    pub vk_code: u16,
    /// Required modifiers for a key combo or multi-modifier chord; empty for a single-key modifier.
    pub modifiers: ModifierFlags,
    /// True when the shortcut triggers on modifier key(s) only (single modifier or multi-modifier chord).
    pub is_modifier_only: bool,
}

impl ShortcutBinding {
    pub const fn new(vk_code: u16, modifiers: ModifierFlags, is_modifier_only: bool) -> Self {
        Self {
            vk_code,
            modifiers,
            is_modifier_only,
        }
    }

    /// Multi-modifier-only chord such as `Ctrl+Shift` or `Ctrl+Alt`.
    pub const fn modifier_chord(modifiers: ModifierFlags) -> Self {
        Self {
            vk_code: 0,
            modifiers,
            is_modifier_only: true,
        }
    }

    /// True when this binding is a multi-modifier-only chord (e.g. `Ctrl+Shift`).
    pub const fn is_modifier_chord(&self) -> bool {
        self.is_modifier_only && !self.modifiers.is_empty()
    }

    /// `VK_RCONTROL` (`0xA3`), modifier-only -> `"Right Ctrl"`.
    pub fn default_push_to_talk() -> Self {
        Self {
            vk_code: 0xA3,
            modifiers: ModifierFlags::NONE,
            is_modifier_only: true,
        }
    }

    /// `VK_SPACE` (`0x20`) + `Ctrl` -> `"Ctrl+Space"`.
    pub fn default_hands_free() -> Self {
        Self {
            vk_code: 0x20,
            modifiers: ModifierFlags::CTRL,
            is_modifier_only: false,
        }
    }

    /// `'V'` (`0x56`) + `Ctrl+Alt` -> `"Ctrl+Alt+V"`.
    pub fn default_paste_last() -> Self {
        Self {
            vk_code: 0x56,
            modifiers: ModifierFlags::CTRL | ModifierFlags::ALT,
            is_modifier_only: false,
        }
    }

    /// Human-readable label like `"Right Ctrl"`, `"Ctrl+Shift"`, `"Ctrl+Space"`, or `"Ctrl+Alt+V"`.
    pub fn display_string(&self) -> String {
        if self.is_modifier_only {
            if !self.modifiers.is_empty() {
                let mut parts: Vec<&'static str> = Vec::with_capacity(4);
                if self.modifiers.contains(ModifierFlags::CTRL) {
                    parts.push("Ctrl");
                }
                if self.modifiers.contains(ModifierFlags::ALT) {
                    parts.push("Alt");
                }
                if self.modifiers.contains(ModifierFlags::SHIFT) {
                    parts.push("Shift");
                }
                if self.modifiers.contains(ModifierFlags::WIN) {
                    parts.push("Win");
                }
                return parts.join("+");
            }
            return Self::modifier_only_name(self.vk_code)
                .map(str::to_string)
                .unwrap_or_else(|| format!("Key {}", self.vk_code));
        }

        let mut parts: Vec<String> = Vec::with_capacity(5);
        if self.modifiers.contains(ModifierFlags::CTRL) {
            parts.push("Ctrl".to_string());
        }
        if self.modifiers.contains(ModifierFlags::ALT) {
            parts.push("Alt".to_string());
        }
        if self.modifiers.contains(ModifierFlags::SHIFT) {
            parts.push("Shift".to_string());
        }
        if self.modifiers.contains(ModifierFlags::WIN) {
            parts.push("Win".to_string());
        }
        parts.push(Self::key_name(self.vk_code));
        parts.join("+")
    }

    pub fn is_modifier_vk(vk: u16) -> bool {
        Self::modifier_only_name(vk).is_some()
    }

    pub fn modifier_only_name(vk: u16) -> Option<&'static str> {
        match vk {
            0xA2 => Some("Left Ctrl"),
            0xA3 => Some("Right Ctrl"),
            0x11 => Some("Ctrl"),
            0xA4 => Some("Left Alt"),
            0xA5 => Some("Right Alt"),
            0x12 => Some("Alt"),
            0xA0 => Some("Left Shift"),
            0xA1 => Some("Right Shift"),
            0x10 => Some("Shift"),
            0x5B => Some("Left Win"),
            0x5C => Some("Right Win"),
            _ => None,
        }
    }

    pub fn modifier_flag_for_vk(vk: u16) -> Option<ModifierFlags> {
        match vk {
            0x11 | 0xA2 | 0xA3 => Some(ModifierFlags::CTRL),
            0x12 | 0xA4 | 0xA5 => Some(ModifierFlags::ALT),
            0x10 | 0xA0 | 0xA1 => Some(ModifierFlags::SHIFT),
            0x5B | 0x5C => Some(ModifierFlags::WIN),
            _ => None,
        }
    }

    pub fn key_name(vk: u16) -> String {
        if let Some(mod_name) = Self::modifier_only_name(vk) {
            return mod_name.to_string();
        }
        match vk {
            0x41..=0x5A => ((vk as u8) as char).to_string(),
            0x30..=0x39 => ((vk as u8) as char).to_string(),
            0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
            0x60..=0x69 => format!("Num{}", vk - 0x60),
            0x6A => "Num*".to_string(),
            0x6B => "Num+".to_string(),
            0x6D => "Num-".to_string(),
            0x6E => "Num.".to_string(),
            0x6F => "Num/".to_string(),
            0x20 => "Space".to_string(),
            0x0D => "Enter".to_string(),
            0x1B => "Esc".to_string(),
            0x09 => "Tab".to_string(),
            0x08 => "Backspace".to_string(),
            0x2E => "Delete".to_string(),
            0x2D => "Insert".to_string(),
            0x24 => "Home".to_string(),
            0x23 => "End".to_string(),
            0x21 => "PgUp".to_string(),
            0x22 => "PgDn".to_string(),
            0x25 => "Left".to_string(),
            0x26 => "Up".to_string(),
            0x27 => "Right".to_string(),
            0x28 => "Down".to_string(),
            0x14 => "CapsLock".to_string(),
            0x90 => "NumLock".to_string(),
            0x91 => "ScrollLock".to_string(),
            0x13 => "Pause".to_string(),
            0x2C => "PrintScreen".to_string(),
            0x5D => "Menu".to_string(),
            0xBA => ";".to_string(),
            0xBB => "=".to_string(),
            0xBC => ",".to_string(),
            0xBD => "-".to_string(),
            0xBE => ".".to_string(),
            0xBF => "/".to_string(),
            0xC0 => "`".to_string(),
            0xDB => "[".to_string(),
            0xDC => "\\".to_string(),
            0xDD => "]".to_string(),
            0xDE => "'".to_string(),
            _ => format!("Key{vk}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutAction {
    PushToTalk,
    HandsFree,
    PasteLast,
    Dismiss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutSignal {
    Pressed,
    Released,
}

/// Pure dual-shortcut press/release state machine supporting simultaneous
/// Hold-to-Talk + Hands-Free shortcuts and seamless hold -> hands-free lock-in.
#[derive(Debug, Default)]
pub struct ShortcutStateMachine {
    pub esc_down: bool,
    /// True while Push-to-Talk is actively holding a recording gesture.
    pub hold_down: bool,
}

impl ShortcutStateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn handle(&mut self, signal: ShortcutSignal, action: ShortcutAction) -> Option<YapEvent> {
        match (signal, action) {
            (ShortcutSignal::Pressed, ShortcutAction::PushToTalk) => {
                if self.hold_down {
                    return None;
                }
                self.hold_down = true;
                Some(YapEvent::StartHold)
            }
            (ShortcutSignal::Released, ShortcutAction::PushToTalk) => {
                if !self.hold_down {
                    return None;
                }
                self.hold_down = false;
                Some(YapEvent::StopHold)
            }
            (ShortcutSignal::Pressed, ShortcutAction::HandsFree) => {
                // Upgrading from an active hold gesture disarms hold_down so releasing the held key won't stop hands-free.
                self.hold_down = false;
                Some(YapEvent::ToggleHandsFree)
            }
            (ShortcutSignal::Released, ShortcutAction::HandsFree) => None,
            (ShortcutSignal::Pressed, ShortcutAction::Dismiss) => {
                if self.esc_down {
                    return None;
                }
                self.esc_down = true;
                Some(YapEvent::Dismiss)
            }
            (ShortcutSignal::Released, ShortcutAction::Dismiss) => {
                self.esc_down = false;
                None
            }
            (ShortcutSignal::Released, ShortcutAction::PasteLast) => Some(YapEvent::PasteLast),
            (ShortcutSignal::Pressed, ShortcutAction::PasteLast) => None,
        }
    }
}

/// Window during which pressing another key while holding a solo-modifier or
/// modifier-chord PTT shortcut cancels the accidental hold so normal shortcuts
/// (e.g. Right Ctrl+C or Ctrl+Shift+T) never misfire.
pub const CHORD_ABORT_WINDOW: Duration = Duration::from_millis(450);

pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;

const ALL_MODIFIER_VKS: [u16; 8] = [
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

/// Normalizes a low-level Windows key event into a side-specific VK, returning `None`
/// for AltGr's synthetic Left Ctrl prefix (`scan_code == 0x21D`).
#[inline]
pub fn normalize_windows_vk(raw_vk: u16, scan_code: u32, is_extended: bool) -> Option<u16> {
    if (raw_vk == VK_LCONTROL || raw_vk == VK_CONTROL) && scan_code == 0x21D {
        return None;
    }
    Some(match raw_vk {
        VK_CONTROL => {
            if is_extended {
                VK_RCONTROL
            } else {
                VK_LCONTROL
            }
        }
        VK_MENU => {
            if is_extended {
                VK_RMENU
            } else {
                VK_LMENU
            }
        }
        VK_SHIFT => {
            if scan_code == 0x36 {
                VK_RSHIFT
            } else {
                VK_LSHIFT
            }
        }
        _ => raw_vk,
    })
}

/// Fixed 256-bit inline bitset for Windows virtual-key codes (`0x00..=0xFF`).
/// Zero heap allocation, zero hashing, O(1) bit ops inside `WH_KEYBOARD_LL`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct VkBitSet([u64; 4]);

impl VkBitSet {
    #[inline]
    fn clear(&mut self) {
        self.0 = [0; 4];
    }

    #[inline]
    fn is_empty(&self) -> bool {
        (self.0[0] | self.0[1] | self.0[2] | self.0[3]) == 0
    }

    #[inline]
    fn contains(&self, vk: u16) -> bool {
        let idx = vk as usize;
        idx < 256 && (self.0[idx >> 6] & (1u64 << (idx & 63))) != 0
    }

    /// Inserts `vk`, returning `true` if it was not already present (matching `HashSet::insert`).
    #[inline]
    fn insert(&mut self, vk: u16) -> bool {
        let idx = vk as usize;
        if idx >= 256 {
            return false;
        }
        let word = &mut self.0[idx >> 6];
        let mask = 1u64 << (idx & 63);
        let was_absent = (*word & mask) == 0;
        *word |= mask;
        was_absent
    }

    /// Removes `vk`, returning `true` if it was present (matching `HashSet::remove`).
    #[inline]
    fn remove(&mut self, vk: u16) -> bool {
        let idx = vk as usize;
        if idx >= 256 {
            return false;
        }
        let word = &mut self.0[idx >> 6];
        let mask = 1u64 << (idx & 63);
        let was_present = (*word & mask) != 0;
        *word &= !mask;
        was_present
    }
}

#[inline]
fn modifier_vk_bit(vk: u16) -> u8 {
    match vk {
        VK_LCONTROL => 1 << 0,
        VK_RCONTROL => 1 << 1,
        VK_LMENU => 1 << 2,
        VK_RMENU => 1 << 3,
        VK_LSHIFT => 1 << 4,
        VK_RSHIFT => 1 << 5,
        VK_LWIN => 1 << 6,
        VK_RWIN => 1 << 7,
        _ => 0,
    }
}

/// Pure keyboard shortcut engine shared by the Windows `WH_KEYBOARD_LL` hook and unit tests.
pub struct ShortcutCore {
    push_to_talk: Option<ShortcutBinding>,
    hands_free: Option<ShortcutBinding>,
    paste_last: ShortcutBinding,
    hud_visible: bool,
    paused: bool,

    state_machine: ShortcutStateMachine,
    ptt_active: bool,
    solo_hold_started_at: Option<Instant>,
    hands_free_combo_down: bool,
    hands_free_solo_pending: bool,
    paste_last_down: bool,

    pressed_vks: VkBitSet,
    held_non_mod_keys: VkBitSet,
    /// Non-modifier VKs whose keyDown was swallowed, kept paired through repeats and keyUp.
    swallowed_non_mod_keys: VkBitSet,
    /// Bitmask over `ALL_MODIFIER_VKS` (`modifier_vk_bit`) for O(1) modifier queries & idle-typing fast path.
    pressed_mods_mask: u8,
}

impl ShortcutCore {
    pub fn new(config: &AppConfig) -> Self {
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
            pressed_vks: VkBitSet::default(),
            held_non_mod_keys: VkBitSet::default(),
            swallowed_non_mod_keys: VkBitSet::default(),
            pressed_mods_mask: 0,
        }
    }

    pub fn update_config(&mut self, config: &AppConfig) {
        self.push_to_talk = config.push_to_talk;
        self.hands_free = config.hands_free;
        self.paste_last = config.paste_last;
    }

    pub fn set_hud_visible(&mut self, visible: bool) {
        self.hud_visible = visible;
        if !visible {
            self.state_machine.esc_down = false;
        }
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.reset_tracking();
        }
    }

    pub fn reset_tracking(&mut self) {
        self.ptt_active = false;
        self.solo_hold_started_at = None;
        self.hands_free_combo_down = false;
        self.hands_free_solo_pending = false;
        self.paste_last_down = false;
        self.pressed_vks.clear();
        self.held_non_mod_keys.clear();
        self.swallowed_non_mod_keys.clear();
        self.pressed_mods_mask = 0;
        self.state_machine = ShortcutStateMachine::new();
    }

    /// Discards stale modifier keys whose key-up was missed (e.g. across UAC or lock screen).
    /// Never inserts unseen modifiers so AltGr's synthetic Left Ctrl is never reintroduced.
    fn reconcile_other_modifiers(&mut self, current_vk: u16, is_key_down_fn: impl Fn(u16) -> bool) {
        let mut mask = self.pressed_mods_mask & !modifier_vk_bit(current_vk);
        while mask != 0 {
            let bit_idx = mask.trailing_zeros() as usize;
            let bit = 1u8 << bit_idx;
            mask &= !bit;
            let mod_vk = ALL_MODIFIER_VKS[bit_idx];
            if !is_key_down_fn(mod_vk) {
                self.pressed_vks.remove(mod_vk);
                self.pressed_mods_mask &= !bit;
            }
        }
    }

    #[inline]
    fn current_modifiers(&self) -> ModifierFlags {
        let m = self.pressed_mods_mask;
        let mut bits = 0u32;
        if (m & 0b0000_0011) != 0 {
            bits |= ModifierFlags::CTRL.0;
        }
        if (m & 0b0000_1100) != 0 {
            bits |= ModifierFlags::ALT.0;
        }
        if (m & 0b0011_0000) != 0 {
            bits |= ModifierFlags::SHIFT.0;
        }
        if (m & 0b1100_0000) != 0 {
            bits |= ModifierFlags::WIN.0;
        }
        ModifierFlags(bits)
    }

    #[inline]
    fn has_other_modifier_vk_down(&self, vk: u16) -> bool {
        (self.pressed_mods_mask & !modifier_vk_bit(vk)) != 0
    }

    /// Processes one low-level key event. Returns `(Option<YapEvent>, should_swallow)`.
    pub fn handle_key(
        &mut self,
        vk: u16,
        is_down: bool,
        now: Instant,
        is_key_down_fn: impl Fn(u16) -> bool,
    ) -> (Option<YapEvent>, bool) {
        if self.paused {
            return (None, false);
        }

        self.reconcile_other_modifiers(vk, is_key_down_fn);

        let is_mod = ShortcutBinding::is_modifier_vk(vk);
        let mod_bit = modifier_vk_bit(vk);
        let is_repeat = if is_down {
            self.pressed_mods_mask |= mod_bit;
            !self.pressed_vks.insert(vk)
        } else {
            self.pressed_mods_mask &= !mod_bit;
            self.pressed_vks.remove(vk);
            false
        };

        if !is_mod {
            if is_down {
                self.held_non_mod_keys.insert(vk);
            } else {
                self.held_non_mod_keys.remove(vk);
            }
        }

        if is_mod && is_down && is_repeat {
            return (None, false);
        }

        let mods = self.current_modifiers();
        let ptt = self.push_to_talk;
        let hf = self.hands_free;
        let paste = self.paste_last;

        let mut emit_event: Option<YapEvent> = None;
        let mut swallow = false;

        // 1. Esc dismiss while HUD is visible (or matching release of swallowed Esc).
        if vk == VK_ESCAPE {
            if is_down && self.hud_visible && (mods.is_empty() || self.ptt_active) {
                if self.ptt_active {
                    self.ptt_active = false;
                    self.solo_hold_started_at = None;
                    self.state_machine.hold_down = false;
                }
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Pressed, ShortcutAction::Dismiss);
                swallow = true;
            } else if !is_down
                && (self.swallowed_non_mod_keys.contains(VK_ESCAPE)
                    || (self.hud_visible && mods.is_empty()))
            {
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Released, ShortcutAction::Dismiss);
                swallow = true;
            }
        }

        // 2. Hands-Free shortcut (checked before Push-to-Talk for seamless lock-in).
        if !swallow {
            if let Some(hf) = hf {
                if hf.is_modifier_chord() {
                    // Multi-modifier chord (e.g. Ctrl+Shift):
                    // Arms when exact required modifier set is held with no regular keys down.
                    // Fires ToggleHandsFree on the first clean release of a required modifier so
                    // normal chords like Ctrl+Shift+T reach the focused app without toggling dictation.
                    if is_mod {
                        if is_down {
                            if mods == hf.modifiers && self.held_non_mod_keys.is_empty() {
                                self.hands_free_solo_pending = true;
                            } else if !is_superset(hf.modifiers, mods) {
                                self.hands_free_solo_pending = false;
                            }
                        } else if self.hands_free_solo_pending && !is_superset(mods, hf.modifiers) {
                            self.hands_free_solo_pending = false;
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                        }
                    } else if is_down {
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
                        self.hands_free_solo_pending = false;
                    }
                } else if !is_mod && is_down && vk == hf.vk_code && mods == hf.modifiers {
                    swallow = true;
                    if !is_repeat {
                        self.hands_free_combo_down = true;
                        self.ptt_active = false;
                        self.solo_hold_started_at = None;
                        emit_event = self
                            .state_machine
                            .handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree);
                    }
                } else if is_mod
                    && is_down
                    && self.ptt_active
                    && self.held_non_mod_keys.contains(hf.vk_code)
                    && mods == hf.modifiers
                {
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
                } else if !is_mod && !is_down && vk == hf.vk_code && self.hands_free_combo_down {
                    self.hands_free_combo_down = false;
                    swallow = true;
                }
            }
        }

        // 3. Push-to-Talk (hold) shortcut.
        if !swallow && emit_event.is_none() {
            if let Some(ptt) = ptt {
                let part_of_hands_free = hf
                    .map(|h| !h.modifiers.is_empty() && is_superset(h.modifiers, mods))
                    .unwrap_or(false);

                if ptt.is_modifier_chord() {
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
                            } else if self.ptt_active
                                && !is_superset(ptt.modifiers, mods)
                                && !part_of_hands_free
                                && self.within_abort_window(now)
                            {
                                self.ptt_active = false;
                                self.solo_hold_started_at = None;
                                let _ = self.state_machine.handle(
                                    ShortcutSignal::Released,
                                    ShortcutAction::PushToTalk,
                                );
                                emit_event = Some(YapEvent::Dismiss);
                            }
                        } else if self.ptt_active && !is_superset(mods, ptt.modifiers) {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            emit_event = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        }
                    } else if is_down && self.ptt_active && self.within_abort_window(now) {
                        self.ptt_active = false;
                        self.solo_hold_started_at = None;
                        let _ = self
                            .state_machine
                            .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        emit_event = Some(YapEvent::Dismiss);
                    }
                } else if ptt.is_modifier_only {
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
                                let _ = self.state_machine.handle(
                                    ShortcutSignal::Released,
                                    ShortcutAction::PushToTalk,
                                );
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
                        if self.ptt_active && !part_of_hands_free && self.within_abort_window(now) {
                            self.ptt_active = false;
                            self.solo_hold_started_at = None;
                            let _ = self
                                .state_machine
                                .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                            emit_event = Some(YapEvent::Dismiss);
                        }
                    } else if !is_mod && is_down && self.ptt_active && self.within_abort_window(now)
                    {
                        self.ptt_active = false;
                        self.solo_hold_started_at = None;
                        let _ = self
                            .state_machine
                            .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                        emit_event = Some(YapEvent::Dismiss);
                    }
                } else if !is_mod && is_down && vk == ptt.vk_code && mods == ptt.modifiers {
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
                } else if !is_mod && !is_down && vk == ptt.vk_code && self.ptt_active {
                    self.ptt_active = false;
                    emit_event = self
                        .state_machine
                        .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                    swallow = true;
                } else if is_mod && !is_down && self.ptt_active && !is_superset(mods, ptt.modifiers)
                {
                    self.ptt_active = false;
                    emit_event = self
                        .state_machine
                        .handle(ShortcutSignal::Released, ShortcutAction::PushToTalk);
                }
            }
        }

        // 4. Paste-Last shortcut (fires on release).
        if !swallow && !paste.is_modifier_only {
            if !is_mod && is_down && vk == paste.vk_code && mods == paste.modifiers {
                swallow = true;
                if !is_repeat {
                    self.paste_last_down = true;
                    let _ = self
                        .state_machine
                        .handle(ShortcutSignal::Pressed, ShortcutAction::PasteLast);
                }
            } else if !is_mod && !is_down && vk == paste.vk_code && self.paste_last_down {
                self.paste_last_down = false;
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Released, ShortcutAction::PasteLast);
                swallow = true;
            } else if is_mod
                && !is_down
                && self.paste_last_down
                && !is_superset(mods, paste.modifiers)
            {
                self.paste_last_down = false;
                emit_event = self
                    .state_machine
                    .handle(ShortcutSignal::Released, ShortcutAction::PasteLast);
            }
        }

        // Keep swallowed non-modifier keyDown / autorepeat / keyUp strictly paired.
        if !is_mod {
            if is_down {
                if swallow {
                    self.swallowed_non_mod_keys.insert(vk);
                } else if is_repeat && self.swallowed_non_mod_keys.contains(vk) {
                    swallow = true;
                }
            } else if self.swallowed_non_mod_keys.remove(vk) {
                swallow = true;
            }
        }

        (emit_event, swallow)
    }

    fn within_abort_window(&self, now: Instant) -> bool {
        self.solo_hold_started_at
            .map(|t| now.saturating_duration_since(t) <= CHORD_ABORT_WINDOW)
            .unwrap_or(false)
    }
}

#[inline]
fn is_superset(superset: ModifierFlags, subset: ModifierFlags) -> bool {
    (superset.bits() & subset.bits()) == subset.bits()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_to_talk_starts_on_press_and_stops_on_release() {
        let mut sm = ShortcutStateMachine::new();
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk),
            Some(YapEvent::StartHold)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::PushToTalk),
            Some(YapEvent::StopHold)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::PushToTalk),
            None
        );
    }

    #[test]
    fn hands_free_toggles_once_per_press() {
        let mut sm = ShortcutStateMachine::new();
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree),
            Some(YapEvent::ToggleHandsFree)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::HandsFree),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree),
            Some(YapEvent::ToggleHandsFree)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::HandsFree),
            None
        );
    }

    #[test]
    fn seamless_lock_in_upgrades_hold_to_hands_free_without_stopping_on_release() {
        let mut sm = ShortcutStateMachine::new();
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::PushToTalk),
            Some(YapEvent::StartHold)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree),
            Some(YapEvent::ToggleHandsFree)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::HandsFree),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::PushToTalk),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::HandsFree),
            Some(YapEvent::ToggleHandsFree)
        );
    }

    #[test]
    fn escape_and_paste_last_keep_release_semantics() {
        let mut sm = ShortcutStateMachine::new();
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::Dismiss),
            Some(YapEvent::Dismiss)
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::Dismiss),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::Dismiss),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::Dismiss),
            Some(YapEvent::Dismiss)
        );

        assert_eq!(
            sm.handle(ShortcutSignal::Pressed, ShortcutAction::PasteLast),
            None
        );
        assert_eq!(
            sm.handle(ShortcutSignal::Released, ShortcutAction::PasteLast),
            Some(YapEvent::PasteLast)
        );
    }

    #[test]
    fn shortcut_display_strings_and_vk_maps() {
        assert_eq!(
            ShortcutBinding::default_push_to_talk().display_string(),
            "Right Ctrl"
        );
        assert_eq!(
            ShortcutBinding::default_hands_free().display_string(),
            "Ctrl+Space"
        );
        assert_eq!(
            ShortcutBinding::default_paste_last().display_string(),
            "Ctrl+Alt+V"
        );
        assert_eq!(
            ShortcutBinding::new(0xA5, ModifierFlags::NONE, true).display_string(),
            "Right Alt"
        );
        assert_eq!(
            ShortcutBinding::modifier_chord(ModifierFlags::CTRL | ModifierFlags::SHIFT)
                .display_string(),
            "Ctrl+Shift"
        );
        assert!(ShortcutBinding::modifier_chord(ModifierFlags::CTRL | ModifierFlags::SHIFT)
            .is_modifier_chord());
        assert!(!ShortcutBinding::default_push_to_talk().is_modifier_chord());
        assert_eq!(
            ShortcutBinding::new(0x70, ModifierFlags::SHIFT | ModifierFlags::WIN, false)
                .display_string(),
            "Shift+Win+F1"
        );
        assert_eq!(ShortcutBinding::key_name(0x87), "F24");
        assert_eq!(ShortcutBinding::key_name(0x41), "A");
        assert_eq!(ShortcutBinding::key_name(0x39), "9");
        assert_eq!(ShortcutBinding::key_name(0x0D), "Enter");
        assert_eq!(ShortcutBinding::key_name(0x1B), "Esc");
        assert_eq!(ShortcutBinding::key_name(0xBA), ";");

        assert!(ShortcutBinding::is_modifier_vk(0xA3));
        assert!(ShortcutBinding::is_modifier_vk(0x5B));
        assert!(!ShortcutBinding::is_modifier_vk(0x20));
        assert_eq!(
            ShortcutBinding::modifier_flag_for_vk(0xA3),
            Some(ModifierFlags::CTRL)
        );
        assert_eq!(
            ShortcutBinding::modifier_flag_for_vk(0xA5),
            Some(ModifierFlags::ALT)
        );
        assert_eq!(
            ShortcutBinding::modifier_flag_for_vk(0xA0),
            Some(ModifierFlags::SHIFT)
        );
        assert_eq!(
            ShortcutBinding::modifier_flag_for_vk(0x5C),
            Some(ModifierFlags::WIN)
        );
        assert_eq!(ShortcutBinding::modifier_flag_for_vk(0x41), None);
    }

    #[test]
    fn modifier_flags_operations() {
        let mut flags = ModifierFlags::NONE;
        assert!(flags.is_empty());
        flags.insert(ModifierFlags::CTRL);
        flags |= ModifierFlags::ALT;
        assert!(flags.contains(ModifierFlags::CTRL));
        assert!(flags.contains(ModifierFlags::CTRL | ModifierFlags::ALT));
        assert!(!flags.contains(ModifierFlags::SHIFT));
        assert_eq!((flags & ModifierFlags::CTRL).bits(), ModifierFlags::CTRL.bits());
        flags.remove(ModifierFlags::CTRL);
        assert!(!flags.contains(ModifierFlags::CTRL));
        assert!(flags.contains(ModifierFlags::ALT));
    }

    fn press(core: &mut ShortcutCore, vk: u16, now: Instant) -> (Option<YapEvent>, bool) {
        let held = core.pressed_vks;
        core.handle_key(vk, true, now, |k| held.contains(k))
    }

    fn release(core: &mut ShortcutCore, vk: u16, now: Instant) -> (Option<YapEvent>, bool) {
        let held = core.pressed_vks;
        core.handle_key(vk, false, now, |k| held.contains(k))
    }

    #[test]
    fn ctrl_shift_hands_free_toggles_on_clean_tap_and_ignores_ctrl_shift_t() {
        let mut cfg = AppConfig::default();
        cfg.hands_free = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::SHIFT,
        ));
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT, t0), (None, false));
        assert_eq!(
            release(&mut core, VK_LSHIFT, t0),
            (Some(YapEvent::ToggleHandsFree), false)
        );
        assert_eq!(release(&mut core, VK_LCONTROL, t0), (None, false));

        // Ctrl+Shift+T must NOT trigger Hands-Free.
        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT, t0), (None, false));
        assert_eq!(press(&mut core, 0x54, t0), (None, false));
        assert_eq!(release(&mut core, 0x54, t0), (None, false));
        assert_eq!(release(&mut core, VK_LSHIFT, t0), (None, false));
        assert_eq!(release(&mut core, VK_LCONTROL, t0), (None, false));

        // Adding Alt (Ctrl+Shift+Alt) must NOT trigger Ctrl+Shift.
        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(press(&mut core, VK_LSHIFT, t0), (None, false));
        assert_eq!(press(&mut core, VK_LMENU, t0), (None, false));
        assert_eq!(release(&mut core, VK_LMENU, t0), (None, false));
        assert_eq!(release(&mut core, VK_LSHIFT, t0), (None, false));
        assert_eq!(release(&mut core, VK_LCONTROL, t0), (None, false));
    }

    #[test]
    fn right_ctrl_ptt_locks_into_ctrl_shift_on_clean_release_and_aborts_on_t() {
        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::default_push_to_talk()); // Right Ctrl
        cfg.hands_free = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::SHIFT,
        ));
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        // Clean Right Ctrl -> +Shift -> release Shift locks into Hands-Free without StopHold.
        assert_eq!(
            press(&mut core, VK_RCONTROL, t0),
            (Some(YapEvent::StartHold), false)
        );
        assert_eq!(
            press(&mut core, VK_LSHIFT, t0 + Duration::from_millis(150)),
            (None, false)
        );
        assert_eq!(
            release(&mut core, VK_LSHIFT, t0 + Duration::from_millis(200)),
            (Some(YapEvent::ToggleHandsFree), false)
        );
        assert_eq!(
            release(&mut core, VK_RCONTROL, t0 + Duration::from_millis(250)),
            (None, false)
        );

        // Right Ctrl + Shift + T aborts the accidental PTT hold and does NOT toggle Hands-Free.
        let t1 = t0 + Duration::from_secs(2);
        assert_eq!(
            press(&mut core, VK_RCONTROL, t1),
            (Some(YapEvent::StartHold), false)
        );
        assert_eq!(
            press(&mut core, VK_LSHIFT, t1 + Duration::from_millis(50)),
            (None, false)
        );
        assert_eq!(
            press(&mut core, 0x54, t1 + Duration::from_millis(100)),
            (Some(YapEvent::Dismiss), false)
        );
        assert_eq!(
            release(&mut core, 0x54, t1 + Duration::from_millis(150)),
            (None, false)
        );
        assert_eq!(
            release(&mut core, VK_LSHIFT, t1 + Duration::from_millis(200)),
            (None, false)
        );
        assert_eq!(
            release(&mut core, VK_RCONTROL, t1 + Duration::from_millis(250)),
            (None, false)
        );
    }

    #[test]
    fn altgr_synthetic_ctrl_is_filtered_and_not_reintroduced_by_reconciliation() {
        assert_eq!(normalize_windows_vk(VK_LCONTROL, 0x21D, false), None);
        assert_eq!(normalize_windows_vk(VK_CONTROL, 0x21D, false), None);
        assert_eq!(
            normalize_windows_vk(VK_MENU, 0x38, true),
            Some(VK_RMENU)
        );

        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::new(VK_RMENU, ModifierFlags::NONE, true));
        cfg.hands_free = Some(ShortcutBinding::modifier_chord(
            ModifierFlags::CTRL | ModifierFlags::ALT,
        ));
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        // OS async key state reports VK_LCONTROL down (Windows AltGr quirk), but our hook never saw
        // a real Ctrl press -> reconciliation must NOT inject VK_LCONTROL.
        let res = core.handle_key(VK_RMENU, true, t0, |k| k == VK_LCONTROL || k == VK_RMENU);
        assert_eq!(res, (Some(YapEvent::StartHold), false));
        let rel = core.handle_key(
            VK_RMENU,
            false,
            t0 + Duration::from_millis(300),
            |_| false,
        );
        assert_eq!(rel, (Some(YapEvent::StopHold), false));
    }

    #[test]
    fn swallowed_combo_key_up_stays_paired_when_modifier_released_first() {
        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::new(0x20, ModifierFlags::CTRL, false)); // Ctrl+Space
        cfg.hands_free = None;
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(
            press(&mut core, 0x20, t0),
            (Some(YapEvent::StartHold), true)
        );
        // Release Ctrl before Space -> stops hold, and Space keyUp must STILL be swallowed.
        assert_eq!(
            release(&mut core, VK_LCONTROL, t0 + Duration::from_millis(300)),
            (Some(YapEvent::StopHold), false)
        );
        assert_eq!(
            release(&mut core, 0x20, t0 + Duration::from_millis(350)),
            (None, true)
        );
    }

    #[test]
    fn adding_modifier_to_bare_key_without_active_ptt_does_not_lock_hands_free() {
        let mut cfg = AppConfig::default();
        cfg.push_to_talk = Some(ShortcutBinding::default_push_to_talk());
        cfg.hands_free = Some(ShortcutBinding::default_hands_free()); // Ctrl+Space
        let mut core = ShortcutCore::new(&cfg);
        let t0 = Instant::now();

        assert_eq!(press(&mut core, 0x20, t0), (None, false));
        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(release(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(release(&mut core, 0x20, t0), (None, false));
    }

    #[test]
    fn vk_bitset_boundaries_and_stale_modifier_reconciliation() {
        let mut set = VkBitSet::default();
        assert!(set.is_empty());
        for vk in [0u16, 1, 63, 64, 127, 128, 191, 192, 255] {
            assert!(!set.contains(vk));
            assert!(set.insert(vk));
            assert!(!set.insert(vk));
            assert!(set.contains(vk));
        }
        assert!(!set.is_empty());
        assert!(!set.insert(256));
        assert!(!set.contains(256));
        for vk in [0u16, 1, 63, 64, 127, 128, 191, 192, 255] {
            assert!(set.remove(vk));
            assert!(!set.remove(vk));
            assert!(!set.contains(vk));
        }
        assert!(set.is_empty());

        // Missed key-up on Left Ctrl (e.g. across UAC) must be cleared by reconciliation.
        let mut core = ShortcutCore::new(&AppConfig::default());
        let t0 = Instant::now();
        assert_eq!(press(&mut core, VK_LCONTROL, t0), (None, false));
        assert_eq!(core.current_modifiers(), ModifierFlags::CTRL);
        // Next key arrives with OS reporting Left Ctrl is no longer down.
        let _ = core.handle_key(0x41, true, t0 + Duration::from_millis(50), |_| false);
        assert_eq!(core.current_modifiers(), ModifierFlags::NONE);
        assert!(!core.pressed_vks.contains(VK_LCONTROL));
    }
}
