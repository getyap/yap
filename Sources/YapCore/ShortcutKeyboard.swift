import Foundation

/// Pure state machine for recording a macOS shortcut in Settings.
/// Supports regular combos (`⌃Space`, `⌃⌥V`), function keys (`F5`), solo modifiers
/// with side preservation (`Fn`, `Right ⌥`), and multi-modifier chords (`⌃⌥`, `⌃⇧`)
/// regardless of key release order.
public struct ShortcutRecorder: Sendable {
    public enum Action: Equatable, Sendable {
        case none
        case updated
        case cancelled
        case recorded(ShortcutBinding)
    }

    public let allowModifierOnly: Bool
    private var peakModifiers: ModifierFlags = []
    private var activeModifierKeyCodes: Set<UInt16> = []
    private var seenModifierKeyCodes: Set<UInt16> = []
    private var pendingSoloKeyCode: UInt16?

    public init(allowModifierOnly: Bool) {
        self.allowModifierOnly = allowModifierOnly
    }

    /// Live modifier preview label while holding modifiers (e.g. `"⌃⌥…"`), or `nil` when idle.
    public var previewLabel: String? {
        guard !peakModifiers.isEmpty else { return nil }
        return "\(peakModifiers.displayString)…"
    }

    public mutating func handleKeyDown(keyCode: UInt16, modifiers: ModifierFlags) -> Action {
        let code = ShortcutBinding.normalizedModifierKeyCode(keyCode)
        if code == 53 && modifiers.isEmpty {
            reset()
            return .cancelled
        }

        clearModifierGesture()
        guard !ShortcutBinding.isModifierKeyCode(code) else { return .updated }

        let isFnKey = (96...122).contains(code)
        if !modifiers.isEmpty || isFnKey {
            let binding = ShortcutBinding(keyCode: code, modifiers: modifiers, isModifierOnly: false)
            return .recorded(binding)
        }
        return .none
    }

    public mutating func handleFlagsChanged(
        keyCode: UInt16,
        modifiers: ModifierFlags,
        rawFlags: UInt64 = 0
    ) -> Action {
        let code = ShortcutBinding.normalizedModifierKeyCode(keyCode)
        guard ShortcutBinding.isModifierKeyCode(code) else { return .none }

        let prevPreview = previewLabel
        let isDown = ShortcutBinding.isModifierKeyDown(keyCode: code, rawFlags: rawFlags, modifiers: modifiers)

        // Prune any tracked modifier keyCodes whose aggregate flag is no longer active.
        activeModifierKeyCodes = activeModifierKeyCodes.filter { tracked in
            guard let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: tracked) else { return false }
            return modifiers.contains(flag)
        }

        if isDown {
            activeModifierKeyCodes.insert(code)
            seenModifierKeyCodes.insert(code)
            peakModifiers.formUnion(modifiers)
            if let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: code) {
                peakModifiers.insert(flag)
            }
            if seenModifierKeyCodes.count == 1 && peakModifiers.count == 1 {
                pendingSoloKeyCode = code
            } else {
                pendingSoloKeyCode = nil
            }
        } else {
            activeModifierKeyCodes.remove(code)
        }

        if modifiers.isEmpty && activeModifierKeyCodes.isEmpty {
            let peak = peakModifiers
            let solo = pendingSoloKeyCode
            let seenCount = seenModifierKeyCodes.count
            clearModifierGesture()

            if allowModifierOnly {
                if peak.count >= 2 {
                    return .recorded(.modifierChord(peak))
                }
                if seenCount == 1, let solo {
                    return .recorded(ShortcutBinding(keyCode: solo, modifiers: [], isModifierOnly: true))
                }
            }
            return prevPreview != previewLabel ? .updated : .none
        }

        return prevPreview != previewLabel ? .updated : .none
    }

    public mutating func reset() {
        clearModifierGesture()
    }

    private mutating func clearModifierGesture() {
        peakModifiers = []
        activeModifierKeyCodes.removeAll()
        seenModifierKeyCodes.removeAll()
        pendingSoloKeyCode = nil
    }
}

/// Platform-independent keyboard event fed into `ShortcutEngine` from `CGEventTap` or tests.
public struct ShortcutKeyEvent: Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case keyDown
        case keyUp
        case flagsChanged
    }

    public var kind: Kind
    public var keyCode: UInt16
    public var modifiers: ModifierFlags
    public var rawFlags: UInt64
    public var isRepeat: Bool
    public var timestamp: Double

    public init(
        kind: Kind,
        keyCode: UInt16,
        modifiers: ModifierFlags = [],
        rawFlags: UInt64 = 0,
        isRepeat: Bool = false,
        timestamp: Double = 0
    ) {
        self.kind = kind
        self.keyCode = keyCode
        self.modifiers = modifiers
        self.rawFlags = rawFlags
        self.isRepeat = isRepeat
        self.timestamp = timestamp
    }
}

public struct ShortcutDecision: Equatable, Sendable {
    public var event: YapEvent?
    public var swallow: Bool

    public init(event: YapEvent? = nil, swallow: Bool = false) {
        self.event = event
        self.swallow = swallow
    }
}

/// Set of virtual key codes. macOS key codes are 0...127, so membership is a bit test with no
/// hashing or allocation; anything else falls back to a regular set.
struct KeyCodeSet: Sendable {
    private var low: UInt64 = 0
    private var high: UInt64 = 0
    private var other: Set<UInt16> = []

    var isEmpty: Bool { low == 0 && high == 0 && other.isEmpty }

    func contains(_ code: UInt16) -> Bool {
        switch code {
        case 0..<64: return low & (1 << UInt64(code)) != 0
        case 64..<128: return high & (1 << UInt64(code - 64)) != 0
        default: return other.contains(code)
        }
    }

    mutating func insert(_ code: UInt16) {
        switch code {
        case 0..<64: low |= 1 << UInt64(code)
        case 64..<128: high |= 1 << UInt64(code - 64)
        default: other.insert(code)
        }
    }

    @discardableResult
    mutating func remove(_ code: UInt16) -> Bool {
        guard contains(code) else { return false }
        switch code {
        case 0..<64: low &= ~(1 << UInt64(code))
        case 64..<128: high &= ~(1 << UInt64(code - 64))
        default: other.remove(code)
        }
        return true
    }

    mutating func removeAll() {
        self = KeyCodeSet()
    }
}

/// Pure global shortcut dispatcher for macOS supporting solo modifiers, multi-modifier chords,
/// regular combos, seamless Hold → Hands-Free lock-in, paired keyDown/keyUp consumption,
/// and side-specific modifier release tracking.
public struct ShortcutEngine: Sendable {
    public static let chordAbortWindow: Double = 0.8

    public var pushToTalk: ShortcutBinding? { didSet { updateTriggerKeys() } }
    public var handsFree: ShortcutBinding? { didSet { updateTriggerKeys() } }
    public var pasteLast: ShortcutBinding { didSet { updateTriggerKeys() } }
    public var hudVisible: Bool = false
    public var paused: Bool = false

    private var stateMachine = ShortcutStateMachine()
    private var pttActive = false
    private var soloHoldStartedAt: Double = 0
    private var handsFreeComboDown = false
    private var handsFreeModifierPending = false
    private var pasteLastDown = false

    private var heldKeyCodes = KeyCodeSet()
    private var pressedModifierKeyCodes = KeyCodeSet()
    private var swallowedKeyCodes = KeyCodeSet()
    /// Non-modifier keys that can trigger something: Esc plus the main key of each combo.
    private var triggerKeyCodes = KeyCodeSet()

    public init(config: AppConfig) {
        self.pushToTalk = config.pushToTalk?.normalized
        self.handsFree = config.handsFree?.normalized
        self.pasteLast = config.pasteLast.normalized
        updateTriggerKeys()
    }

    private mutating func updateTriggerKeys() {
        triggerKeyCodes.removeAll()
        triggerKeyCodes.insert(53)
        for case let binding? in [pushToTalk, handsFree, pasteLast] where !binding.isModifierOnly {
            triggerKeyCodes.insert(binding.keyCode)
        }
    }

    /// Fast path for ordinary typing, which is nearly every event the global tap sees. Returns true
    /// when `handle` would pass the event through with no effect beyond tracking the held key, so
    /// the caller can skip decoding flags, autorepeat, and time. Must stay equivalent to `handle`.
    public mutating func passesThrough(kind: ShortcutKeyEvent.Kind, keyCode: UInt16) -> Bool {
        if paused { return true }
        guard kind != .flagsChanged,
              !pttActive, !handsFreeModifierPending,
              !triggerKeyCodes.contains(keyCode),
              !swallowedKeyCodes.contains(keyCode),
              !ShortcutBinding.isModifierKeyCode(keyCode)
        else { return false }
        if kind == .keyDown {
            heldKeyCodes.insert(keyCode)
        } else {
            heldKeyCodes.remove(keyCode)
        }
        return true
    }

    public mutating func update(config: AppConfig) {
        pushToTalk = config.pushToTalk?.normalized
        handsFree = config.handsFree?.normalized
        pasteLast = config.pasteLast.normalized
    }

    public mutating func setHudVisible(_ visible: Bool) {
        hudVisible = visible
        if !visible {
            stateMachine.escDown = false
        }
    }

    public mutating func setPaused(_ isPaused: Bool) {
        paused = isPaused
        if isPaused {
            resetTracking()
        }
    }

    public mutating func resetTracking() {
        pttActive = false
        soloHoldStartedAt = 0
        handsFreeComboDown = false
        handsFreeModifierPending = false
        pasteLastDown = false
        heldKeyCodes.removeAll()
        pressedModifierKeyCodes.removeAll()
        swallowedKeyCodes.removeAll()
        stateMachine = ShortcutStateMachine()
    }

    public mutating func handle(_ input: ShortcutKeyEvent) -> ShortcutDecision {
        if paused {
            return ShortcutDecision()
        }

        let keyCode = input.keyCode
        let normCode = ShortcutBinding.normalizedModifierKeyCode(keyCode)
        let mods = input.modifiers
        let rawFlags = input.rawFlags
        let isRepeat = input.isRepeat
        let now = input.timestamp

        switch input.kind {
        case .keyDown:
            if !ShortcutBinding.isModifierKeyCode(normCode) {
                heldKeyCodes.insert(keyCode)
            }
        case .keyUp:
            heldKeyCodes.remove(keyCode)
        case .flagsChanged:
            reconcileModifiers(changedKeyCode: normCode, modifiers: mods, rawFlags: rawFlags)
        }

        var emitEvent: YapEvent?
        var swallow = false

        // 1. Esc (while HUD is visible, or matching release of an already-swallowed Esc)
        if keyCode == 53 {
            if input.kind == .keyDown && hudVisible && (mods.isEmpty || pttActive) {
                if pttActive {
                    pttActive = false
                    stateMachine.holdDown = false
                }
                emitEvent = stateMachine.handle(.pressed, action: .dismiss)
                swallow = true
            } else if input.kind == .keyUp && (swallowedKeyCodes.contains(53) || (hudVisible && mods.isEmpty)) {
                emitEvent = stateMachine.handle(.released, action: .dismiss)
                swallow = true
            }
        }

        // 2. Hands-Free shortcut (checked before Push-to-Talk so lock-in works cleanly)
        if !swallow, let hf = handsFree {
            if hf.isModifierChord {
                if input.kind == .flagsChanged {
                    if mods == hf.modifiers && heldKeyCodes.isEmpty {
                        handsFreeModifierPending = true
                    } else if handsFreeModifierPending {
                        if !hf.modifiers.isSuperset(of: mods) {
                            // Extra modifier added outside the chord -> abort.
                            handsFreeModifierPending = false
                        } else if mods != hf.modifiers {
                            // First clean release of a required chord modifier -> toggle Hands-Free.
                            handsFreeModifierPending = false
                            pttActive = false
                            emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                        }
                    }
                } else if input.kind == .keyDown {
                    // Any regular key (e.g. ⌃⌥V, ⌃⇧T) cancels the modifier-only chord cleanly.
                    handsFreeModifierPending = false
                }
            } else if hf.isModifierOnly {
                let normHF = ShortcutBinding.normalizedModifierKeyCode(hf.keyCode)
                if input.kind == .flagsChanged && normCode == normHF,
                   let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: normHF) {
                    let isDown = ShortcutBinding.isModifierKeyDown(keyCode: normHF, rawFlags: rawFlags, modifiers: mods)
                    let hasExtra = hasOtherModifierDown(besides: normHF, flag: flag, modifiers: mods)
                    if isDown && !hasExtra && heldKeyCodes.isEmpty && !handsFreeModifierPending {
                        handsFreeModifierPending = true
                    } else if !isDown && handsFreeModifierPending {
                        handsFreeModifierPending = false
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                    } else if isDown && hasExtra {
                        handsFreeModifierPending = false
                    }
                } else if input.kind == .flagsChanged || input.kind == .keyDown {
                    handsFreeModifierPending = false
                }
            } else {
                if input.kind == .keyDown && keyCode == hf.keyCode && mods == hf.modifiers {
                    swallow = true
                    if !isRepeat {
                        handsFreeComboDown = true
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                    }
                } else if input.kind == .flagsChanged
                            && pttActive
                            && heldKeyCodes.contains(hf.keyCode)
                            && mods == hf.modifiers {
                    // User held Push-to-Talk combo (e.g. Fn+Space) and added a modifier (e.g. ⌃) -> lock in.
                    if !handsFreeComboDown {
                        handsFreeComboDown = true
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                    }
                } else if input.kind == .keyDown && isRepeat && keyCode == hf.keyCode {
                    if handsFreeComboDown {
                        swallow = true
                    }
                } else if input.kind == .keyUp && keyCode == hf.keyCode {
                    if handsFreeComboDown {
                        handsFreeComboDown = false
                        swallow = true
                    }
                }
            }
        }

        // 3. Push-to-Talk (hold) shortcut
        if !swallow && emitEvent == nil, let ptt = pushToTalk {
            let partOfHandsFree = handsFree.map {
                !$0.modifiers.isEmpty && $0.modifiers.isSuperset(of: mods)
            } ?? false

            if ptt.isModifierChord {
                if input.kind == .flagsChanged {
                    if mods == ptt.modifiers && !pttActive && heldKeyCodes.isEmpty {
                        pttActive = true
                        soloHoldStartedAt = now
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk)
                    } else if pttActive {
                        if !mods.isSuperset(of: ptt.modifiers) {
                            pttActive = false
                            emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                        } else if !ptt.modifiers.isSuperset(of: mods)
                                    && !partOfHandsFree
                                    && (now - soloHoldStartedAt) < Self.chordAbortWindow {
                            pttActive = false
                            _ = stateMachine.handle(.released, action: .pushToTalk)
                            emitEvent = .dismiss
                        }
                    }
                } else if input.kind == .keyDown && pttActive && (now - soloHoldStartedAt) < Self.chordAbortWindow {
                    // Regular key pressed right after starting a modifier-chord hold (e.g. ⌃⌥V):
                    // abort the accidental hold so normal shortcuts work cleanly.
                    pttActive = false
                    _ = stateMachine.handle(.released, action: .pushToTalk)
                    emitEvent = .dismiss
                }
            } else if ptt.isModifierOnly {
                let normPTT = ShortcutBinding.normalizedModifierKeyCode(ptt.keyCode)
                if input.kind == .flagsChanged && normCode == normPTT,
                   let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: normPTT) {
                    let isDown = ShortcutBinding.isModifierKeyDown(keyCode: normPTT, rawFlags: rawFlags, modifiers: mods)
                    let hasExtra = hasOtherModifierDown(besides: normPTT, flag: flag, modifiers: mods)
                    if isDown && !hasExtra && heldKeyCodes.isEmpty && !pttActive {
                        pttActive = true
                        soloHoldStartedAt = now
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk)
                    } else if !isDown && pttActive {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                    } else if isDown && hasExtra && pttActive && !partOfHandsFree {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk)
                        emitEvent = .dismiss
                    }
                } else if input.kind == .flagsChanged {
                    if pttActive && !partOfHandsFree && (now - soloHoldStartedAt) < Self.chordAbortWindow {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk)
                        emitEvent = .dismiss
                    }
                } else if input.kind == .keyDown {
                    // A non-handsFree key was pressed while holding the solo modifier (e.g. ⌥+Tab, Fn+Delete).
                    if pttActive {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk)
                        emitEvent = .dismiss
                    }
                }
            } else {
                // Modifier + key combo for Push-to-Talk
                if input.kind == .keyDown && keyCode == ptt.keyCode && mods == ptt.modifiers {
                    swallow = true
                    if !isRepeat {
                        pttActive = true
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk)
                    }
                } else if input.kind == .keyDown && isRepeat && keyCode == ptt.keyCode {
                    if pttActive { swallow = true }
                } else if input.kind == .keyUp && keyCode == ptt.keyCode {
                    if pttActive {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                        swallow = true
                    }
                } else if input.kind == .flagsChanged {
                    // Releasing a required modifier before the main key ends Push-to-Talk.
                    if pttActive && !mods.isSuperset(of: ptt.modifiers) {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                    }
                }
            }
        }

        // 4. Paste-Last shortcut (fires on release)
        if !swallow && !pasteLast.isModifierOnly {
            if input.kind == .keyDown && keyCode == pasteLast.keyCode && mods == pasteLast.modifiers {
                swallow = true
                if !isRepeat {
                    pasteLastDown = true
                    _ = stateMachine.handle(.pressed, action: .pasteLast)
                }
            } else if input.kind == .keyUp && keyCode == pasteLast.keyCode {
                if pasteLastDown {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast)
                    swallow = true
                }
            } else if input.kind == .flagsChanged {
                if pasteLastDown && !mods.isSuperset(of: pasteLast.modifiers) {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast)
                }
            }
        }

        // Keep consumed keyDown / autorepeat / keyUp strictly paired so releasing a modifier
        // before the main key (or hiding the HUD before Esc keyUp) never leaks an orphan keyUp.
        switch input.kind {
        case .keyDown:
            if swallow {
                swallowedKeyCodes.insert(keyCode)
            } else if isRepeat && swallowedKeyCodes.contains(keyCode) {
                swallow = true
            }
        case .keyUp:
            if swallowedKeyCodes.remove(keyCode) {
                swallow = true
            }
        case .flagsChanged:
            break
        }

        return ShortcutDecision(event: emitEvent, swallow: swallow)
    }

    private mutating func reconcileModifiers(changedKeyCode: UInt16, modifiers: ModifierFlags, rawFlags: UInt64) {
        for tracked: UInt16 in 54...63 where pressedModifierKeyCodes.contains(tracked) {
            guard let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: tracked), modifiers.contains(flag) else {
                pressedModifierKeyCodes.remove(tracked)
                continue
            }
        }
        if ShortcutBinding.isModifierKeyCode(changedKeyCode) {
            if ShortcutBinding.isModifierKeyDown(keyCode: changedKeyCode, rawFlags: rawFlags, modifiers: modifiers) {
                pressedModifierKeyCodes.insert(changedKeyCode)
            } else {
                pressedModifierKeyCodes.remove(changedKeyCode)
            }
        }
    }

    private func hasOtherModifierDown(besides keyCode: UInt16, flag: ModifierFlags, modifiers: ModifierFlags) -> Bool {
        if !modifiers.subtracting(flag).isEmpty {
            return true
        }
        var others = pressedModifierKeyCodes
        others.remove(keyCode)
        return !others.isEmpty
    }
}
