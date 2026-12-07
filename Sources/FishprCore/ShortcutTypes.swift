import Foundation

/// App-level events driven by global shortcuts, menu bar, CLI, and HUD.
public enum FishprEvent: Equatable, Sendable {
    /// Press Push-to-Talk (hold) shortcut.
    case startHold
    /// Release Push-to-Talk (hold) shortcut.
    case stopHold
    /// Press Hands-Free (toggle) shortcut: starts hands-free from idle, locks in from hold, or stops hands-free.
    case toggleHandsFree
    /// Generic toggle (used by CLI `--toggle` and menu bar Start/Stop Recording).
    case toggle
    /// Explicit stop (used by the HUD Stop button).
    case stop
    case retry
    case pasteLast
    case copyLast
    case dismiss
    case quit
}

/// Modifier flags stored independently of AppKit/CoreGraphics so FishprCore stays portable & testable.
public struct ModifierFlags: OptionSet, Codable, Hashable, Sendable {
    public let rawValue: UInt32
    public init(rawValue: UInt32) { self.rawValue = rawValue }

    public static let control = ModifierFlags(rawValue: 1 << 0)
    public static let option  = ModifierFlags(rawValue: 1 << 1)
    public static let shift   = ModifierFlags(rawValue: 1 << 2)
    public static let command = ModifierFlags(rawValue: 1 << 3)
    public static let fn      = ModifierFlags(rawValue: 1 << 4)
}

/// A keyboard shortcut: either a modifier+key combo (e.g. Fn+Space, ⌃Space) or a single modifier key
/// (e.g. Fn/Globe, Right ⌥).
public struct ShortcutBinding: Codable, Hashable, Sendable {
    /// macOS virtual key code (CGKeyCode).
    public var keyCode: UInt16
    /// Required modifiers for a regular key combo; empty when `isModifierOnly` is true.
    public var modifiers: ModifierFlags
    /// True when the shortcut triggers on pressing/releasing a single modifier key itself (e.g. Right Option, Fn).
    public var isModifierOnly: Bool

    public init(keyCode: UInt16, modifiers: ModifierFlags = [], isModifierOnly: Bool = false) {
        self.keyCode = keyCode
        self.modifiers = modifiers
        self.isModifierOnly = isModifierOnly
    }

    // Standard macOS virtual key codes:
    // Space = 49, V = 9, Escape = 53, Right Option = 61, Fn/Globe = 63
    public static let defaultPushToTalk = ShortcutBinding(keyCode: 63, modifiers: [], isModifierOnly: true)
    public static let defaultHandsFree  = ShortcutBinding(keyCode: 49, modifiers: [.fn], isModifierOnly: false)
    public static let defaultPasteLast  = ShortcutBinding(keyCode: 9, modifiers: [.control, .option], isModifierOnly: false)

    /// Human-readable label like "Fn", "Fn+Space", "⌃Space", "⌃⌥V", or "Right ⌥".
    public var displayString: String {
        if isModifierOnly {
            return Self.modifierOnlyName(for: keyCode) ?? "Key \(keyCode)"
        }
        var out = ""
        if modifiers.contains(.control) { out += "⌃" }
        if modifiers.contains(.option)  { out += "⌥" }
        if modifiers.contains(.shift)   { out += "⇧" }
        if modifiers.contains(.command) { out += "⌘" }
        if modifiers.contains(.fn)      { out += "Fn+" }
        out += Self.keyName(for: keyCode)
        return out
    }

    public static func modifierOnlyName(for keyCode: UInt16) -> String? {
        switch keyCode {
        case 54: return "Right ⌘"
        case 55: return "Left ⌘"
        case 56: return "Left ⇧"
        case 58: return "Left ⌥"
        case 59: return "Left ⌃"
        case 60: return "Right ⇧"
        case 61: return "Right ⌥"
        case 62: return "Right ⌃"
        case 63, 179: return "Fn"
        default: return nil
        }
    }

    public static func isModifierKeyCode(_ keyCode: UInt16) -> Bool {
        modifierOnlyName(for: keyCode) != nil
    }

    public static func modifierFlag(forModifierKeyCode keyCode: UInt16) -> ModifierFlags? {
        switch keyCode {
        case 54, 55: return .command
        case 56, 60: return .shift
        case 58, 61: return .option
        case 59, 62: return .control
        case 63, 179: return .fn
        default: return nil
        }
    }

    /// Normalizes alternate Globe/Fn hardware key code (179) to canonical Fn (63).
    public static func normalizedModifierKeyCode(_ keyCode: UInt16) -> UInt16 {
        keyCode == 179 ? 63 : keyCode
    }

    public static func keyName(for keyCode: UInt16) -> String {
        switch keyCode {
        case 0: return "A"
        case 1: return "S"
        case 2: return "D"
        case 3: return "F"
        case 4: return "H"
        case 5: return "G"
        case 6: return "Z"
        case 7: return "X"
        case 8: return "C"
        case 9: return "V"
        case 11: return "B"
        case 12: return "Q"
        case 13: return "W"
        case 14: return "E"
        case 15: return "R"
        case 16: return "Y"
        case 17: return "T"
        case 18: return "1"
        case 19: return "2"
        case 20: return "3"
        case 21: return "4"
        case 22: return "6"
        case 23: return "5"
        case 24: return "="
        case 25: return "9"
        case 26: return "7"
        case 27: return "-"
        case 28: return "8"
        case 29: return "0"
        case 30: return "]"
        case 31: return "O"
        case 32: return "U"
        case 33: return "["
        case 34: return "I"
        case 35: return "P"
        case 36: return "Return"
        case 37: return "L"
        case 38: return "J"
        case 39: return "'"
        case 40: return "K"
        case 41: return ";"
        case 42: return "\\"
        case 43: return ","
        case 44: return "/"
        case 45: return "N"
        case 46: return "M"
        case 47: return "."
        case 48: return "Tab"
        case 49: return "Space"
        case 50: return "`"
        case 51: return "Delete"
        case 53: return "Esc"
        case 96: return "F5"
        case 97: return "F6"
        case 98: return "F7"
        case 99: return "F3"
        case 100: return "F8"
        case 101: return "F9"
        case 103: return "F11"
        case 105: return "F13"
        case 107: return "F14"
        case 109: return "F10"
        case 111: return "F12"
        case 113: return "F15"
        case 115: return "Home"
        case 116: return "PgUp"
        case 117: return "FwdDel"
        case 118: return "F4"
        case 119: return "End"
        case 120: return "F2"
        case 121: return "PgDn"
        case 122: return "F1"
        case 123: return "←"
        case 124: return "→"
        case 125: return "↓"
        case 126: return "↑"
        default: return "Key\(keyCode)"
        }
    }
}

public enum ShortcutAction: Equatable, Sendable {
    case pushToTalk
    case handsFree
    case pasteLast
    case dismiss
}

public enum ShortcutSignal: Equatable, Sendable {
    case pressed
    case released
}

/// Pure dual-shortcut press/release state machine supporting simultaneous
/// Hold-to-Talk + Hands-Free shortcuts and seamless hold → hands-free lock-in.
public struct ShortcutStateMachine: Sendable {
    public var escDown = false
    /// True while Push-to-Talk is actively holding a recording gesture.
    public var holdDown = false

    public init() {}

    public mutating func handle(_ signal: ShortcutSignal, action: ShortcutAction) -> FishprEvent? {
        switch (signal, action) {
        case (.pressed, .pushToTalk):
            guard !holdDown else { return nil }
            holdDown = true
            return .startHold
        case (.released, .pushToTalk):
            guard holdDown else { return nil }
            holdDown = false
            return .stopHold
        case (.pressed, .handsFree):
            // Upgrading from an active hold gesture disarms holdDown so releasing the held key won't stop hands-free.
            holdDown = false
            return .toggleHandsFree
        case (.released, .handsFree):
            return nil
        case (.pressed, .dismiss):
            guard !escDown else { return nil }
            escDown = true
            return .dismiss
        case (.released, .dismiss):
            escDown = false
            return nil
        case (.released, .pasteLast):
            return .pasteLast
        case (.pressed, .pasteLast):
            return nil
        }
    }
}
