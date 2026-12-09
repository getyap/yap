use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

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
}
