import AppKit
import ApplicationServices
import Carbon
import FishprCore
import Foundation

/// Global keyboard shortcut monitor using `CGEventTap`.
/// Supports simultaneous Push-to-Talk (hold) and Hands-Free (toggle) shortcuts,
/// solo modifiers (Fn/Globe, Right ⌥, etc.), seamless hold → hands-free lock-in when
/// shortcuts share a modifier (e.g. `Fn` + `Fn+Space`), paste-last, and conditional Esc.
final class ShortcutManager: @unchecked Sendable {
    private let lock = NSLock()
    private var pushToTalk: ShortcutBinding?
    private var handsFree: ShortcutBinding?
    private var pasteLast: ShortcutBinding
    private var hudVisible = false
    private var paused = false

    private var stateMachine = ShortcutStateMachine()
    /// Tracks whether the Push-to-Talk (hold) shortcut is actively holding a gesture.
    private var pttActive = false
    /// Timestamp when a solo-modifier hold started (used for chord-abort protection).
    private var soloHoldStartedAt: CFAbsoluteTime = 0
    /// Tracks whether a combo Hands-Free key is down so its keyUp/autorepeats are cleanly swallowed.
    private var handsFreeComboDown = false
    /// Tracks currently held non-modifier keyCodes so adding a modifier mid-hold (e.g. Fn+Space -> +⌃)
    /// matches a combo Hands-Free shortcut on `flagsChanged` without requiring a new keyDown.
    private var heldKeyCodes: Set<UInt16> = []
    /// Tracks a solo-modifier Hands-Free press until clean release without any chord key.
    private var handsFreeSoloPending = false
    private var pasteLastDown = false

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private let onEvent: @Sendable (FishprEvent) -> Void

    init(
        config: AppConfig,
        onEvent: @escaping @Sendable (FishprEvent) -> Void
    ) {
        self.pushToTalk = config.pushToTalk
        self.handsFree = config.handsFree
        self.pasteLast = config.pasteLast
        self.onEvent = onEvent
    }

    static func hasAccessibilityPermission(prompt: Bool = false) -> Bool {
        let key = "AXTrustedCheckOptionPrompt" as CFString
        let options = [key: prompt ? kCFBooleanTrue! : kCFBooleanFalse!] as CFDictionary
        return AXIsProcessTrustedWithOptions(options)
    }

    /// Prompts macOS to register fishpr in Accessibility and opens System Settings directly
    /// (macOS often suppresses repeat modal prompts, especially for menu-bar apps).
    @MainActor
    static func requestAccessibilityAccess() {
        _ = hasAccessibilityPermission(prompt: true)
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
            NSWorkspace.shared.open(url)
        }
    }

    @discardableResult
    func start() -> Bool {
        guard eventTap == nil else { return true }
        let mask: CGEventMask =
            (1 << CGEventType.keyDown.rawValue) |
            (1 << CGEventType.keyUp.rawValue) |
            (1 << CGEventType.flagsChanged.rawValue)

        let refcon = Unmanaged.passUnretained(self).toOpaque()
        guard let tap = CGEvent.tapCreate(
            tap: .cgSessionEventTap,
            place: .headInsertEventTap,
            options: .defaultTap,
            eventsOfInterest: mask,
            callback: { proxy, type, event, userInfo in
                guard let userInfo else { return Unmanaged.passUnretained(event) }
                let mgr = Unmanaged<ShortcutManager>.fromOpaque(userInfo).takeUnretainedValue()
                return mgr.handleTap(proxy: proxy, type: type, event: event)
            },
            userInfo: refcon
        ) else {
            return false
        }

        let source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0)
        CFRunLoopAddSource(CFRunLoopGetMain(), source, .commonModes)
        CGEvent.tapEnable(tap: tap, enable: true)
        self.eventTap = tap
        self.runLoopSource = source
        return true
    }

    func stop() {
        if let tap = eventTap {
            CGEvent.tapEnable(tap: tap, enable: false)
        }
        if let source = runLoopSource {
            CFRunLoopRemoveSource(CFRunLoopGetMain(), source, .commonModes)
        }
        eventTap = nil
        runLoopSource = nil
    }

    func update(config: AppConfig) {
        lock.lock()
        pushToTalk = config.pushToTalk
        handsFree = config.handsFree
        pasteLast = config.pasteLast
        lock.unlock()
    }

    func setHudVisible(_ visible: Bool) {
        lock.lock()
        hudVisible = visible
        if !visible {
            stateMachine.escDown = false
        }
        lock.unlock()
    }

    /// Pauses global shortcut interception while the user is recording a new shortcut in the window.
    func setPaused(_ isPaused: Bool) {
        lock.lock()
        paused = isPaused
        if isPaused {
            pttActive = false
            handsFreeComboDown = false
            handsFreeSoloPending = false
            heldKeyCodes.removeAll()
            pasteLastDown = false
            stateMachine = ShortcutStateMachine()
        }
        lock.unlock()
    }

    // MARK: - CGEventTap Callback

    private func handleTap(proxy: CGEventTapProxy, type: CGEventType, event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap = eventTap {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            return Unmanaged.passUnretained(event)
        }

        let keyCode = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
        let mods = Self.modifiers(from: event.flags)
        let isRepeat = event.getIntegerValueField(.keyboardEventAutorepeat) != 0

        lock.lock()
        if paused {
            lock.unlock()
            return Unmanaged.passUnretained(event)
        }
        let ptt = pushToTalk
        let hf = handsFree
        let paste = pasteLast
        let visible = hudVisible
        if type == .keyDown && !ShortcutBinding.isModifierKeyCode(keyCode) {
            heldKeyCodes.insert(keyCode)
        } else if type == .keyUp {
            heldKeyCodes.remove(keyCode)
        }
        let currentHeldKeys = heldKeyCodes
        lock.unlock()

        var emitEvent: FishprEvent?
        var swallow = false

        // 1. Esc (only while HUD is visible)
        if visible && keyCode == 53 && mods.isEmpty {
            if type == .keyDown {
                lock.lock()
                emitEvent = stateMachine.handle(.pressed, action: .dismiss)
                lock.unlock()
                swallow = true
            } else if type == .keyUp {
                lock.lock()
                emitEvent = stateMachine.handle(.released, action: .dismiss)
                lock.unlock()
                swallow = true
            }
        }

        // 2. Hands-Free shortcut (checked before Push-to-Talk so lock-in works both when adding a key
        //    like Fn -> Fn+Space AND when adding a modifier mid-hold like Fn+Space -> +⌃)
        if !swallow, let hf {
            if hf.isModifierOnly {
                let normCode = ShortcutBinding.normalizedModifierKeyCode(keyCode)
                let normHF = ShortcutBinding.normalizedModifierKeyCode(hf.keyCode)
                if type == .flagsChanged && normCode == normHF,
                   let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: normHF) {
                    let isDown = mods.contains(flag)
                    let extraMods = mods.subtracting(flag)
                    lock.lock()
                    if isDown && extraMods.isEmpty && !handsFreeSoloPending {
                        handsFreeSoloPending = true
                    } else if !isDown && handsFreeSoloPending {
                        handsFreeSoloPending = false
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                    } else if isDown && !extraMods.isEmpty {
                        handsFreeSoloPending = false
                    }
                    lock.unlock()
                } else if type == .flagsChanged || type == .keyDown {
                    lock.lock()
                    handsFreeSoloPending = false
                    lock.unlock()
                }
            } else {
                if type == .keyDown && keyCode == hf.keyCode && mods == hf.modifiers {
                    swallow = true
                    if !isRepeat {
                        lock.lock()
                        handsFreeComboDown = true
                        // Disarm active Push-to-Talk hold so releasing the shared keys won't fire .stopHold.
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                        lock.unlock()
                    }
                } else if type == .flagsChanged && currentHeldKeys.contains(hf.keyCode) && mods == hf.modifiers {
                    // User held Push-to-Talk combo (e.g. Fn+Space) and added a modifier (e.g. ⌃) -> lock into Hands-Free!
                    lock.lock()
                    if !handsFreeComboDown {
                        handsFreeComboDown = true
                        pttActive = false
                        emitEvent = stateMachine.handle(.pressed, action: .handsFree)
                    }
                    lock.unlock()
                } else if type == .keyDown && isRepeat && keyCode == hf.keyCode {
                    // Swallow lingering autorepeats while user releases keys after locking into Hands-Free.
                    lock.lock()
                    if handsFreeComboDown {
                        swallow = true
                    }
                    lock.unlock()
                } else if type == .keyUp && keyCode == hf.keyCode {
                    lock.lock()
                    if handsFreeComboDown {
                        handsFreeComboDown = false
                        swallow = true
                    }
                    lock.unlock()
                }
            }
        }

        // 3. Push-to-Talk (hold) shortcut
        if !swallow && emitEvent == nil, let ptt {
            if ptt.isModifierOnly {
                let normCode = ShortcutBinding.normalizedModifierKeyCode(keyCode)
                let normPTT = ShortcutBinding.normalizedModifierKeyCode(ptt.keyCode)
                if type == .flagsChanged && normCode == normPTT,
                   let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: normPTT) {
                    let isDown = mods.contains(flag)
                    let extraMods = mods.subtracting(flag)
                    lock.lock()
                    if isDown && extraMods.isEmpty && !pttActive {
                        pttActive = true
                        soloHoldStartedAt = CFAbsoluteTimeGetCurrent()
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk)
                    } else if !isDown && pttActive {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                    } else if isDown && !extraMods.isEmpty && pttActive {
                        let partOfHandsFree = hf.map { !$0.isModifierOnly && $0.modifiers.isSuperset(of: mods) } ?? false
                        if !partOfHandsFree {
                            pttActive = false
                            _ = stateMachine.handle(.released, action: .pushToTalk)
                            emitEvent = .dismiss
                        }
                    }
                    lock.unlock()
                } else if type == .flagsChanged {
                    let partOfHandsFree = hf.map { !$0.isModifierOnly && $0.modifiers.isSuperset(of: mods) } ?? false
                    lock.lock()
                    if pttActive && !partOfHandsFree && (CFAbsoluteTimeGetCurrent() - soloHoldStartedAt) < 0.8 {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk)
                        emitEvent = .dismiss
                    }
                    lock.unlock()
                } else if type == .keyDown {
                    // A non-handsFree key was pressed while holding the solo modifier (e.g. ⌥+Tab, Fn+Delete):
                    // cancel dictation so normal chords don't trigger recording.
                    lock.lock()
                    if pttActive {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk)
                        emitEvent = .dismiss
                    }
                    lock.unlock()
                }
            } else {
                // Modifier + key combo for Push-to-Talk
                if type == .keyDown && keyCode == ptt.keyCode && mods == ptt.modifiers {
                    swallow = true
                    if !isRepeat {
                        lock.lock()
                        pttActive = true
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk)
                        lock.unlock()
                    }
                } else if type == .keyDown && isRepeat && keyCode == ptt.keyCode {
                    lock.lock()
                    if pttActive { swallow = true }
                    lock.unlock()
                } else if type == .keyUp && keyCode == ptt.keyCode {
                    lock.lock()
                    if pttActive {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                        swallow = true
                    }
                    lock.unlock()
                } else if type == .flagsChanged {
                    // Release modifier before main key (e.g. release Ctrl before Space) stops Push-to-Talk.
                    lock.lock()
                    if pttActive && !mods.isSuperset(of: ptt.modifiers) {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk)
                    }
                    lock.unlock()
                }
            }
        }

        // 4. Paste-Last shortcut (acts on release, matching fishpr)
        if !swallow && !paste.isModifierOnly {
            if type == .keyDown && keyCode == paste.keyCode && mods == paste.modifiers {
                swallow = true
                if !isRepeat {
                    lock.lock()
                    pasteLastDown = true
                    _ = stateMachine.handle(.pressed, action: .pasteLast)
                    lock.unlock()
                }
            } else if type == .keyUp && keyCode == paste.keyCode {
                lock.lock()
                if pasteLastDown {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast)
                    swallow = true
                }
                lock.unlock()
            } else if type == .flagsChanged {
                lock.lock()
                if pasteLastDown && !mods.isSuperset(of: paste.modifiers) {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast)
                }
                lock.unlock()
            }
        }

        if let emitEvent {
            onEvent(emitEvent)
        }
        return swallow ? nil : Unmanaged.passUnretained(event)
    }

    static func modifiers(from flags: CGEventFlags) -> ModifierFlags {
        var result: ModifierFlags = []
        if flags.contains(.maskControl)     { result.insert(.control) }
        if flags.contains(.maskAlternate)   { result.insert(.option) }
        if flags.contains(.maskShift)       { result.insert(.shift) }
        if flags.contains(.maskCommand)     { result.insert(.command) }
        if flags.contains(.maskSecondaryFn) { result.insert(.fn) }
        return result
    }

    static func modifiers(from flags: NSEvent.ModifierFlags) -> ModifierFlags {
        var result: ModifierFlags = []
        if flags.contains(.control)  { result.insert(.control) }
        if flags.contains(.option)   { result.insert(.option) }
        if flags.contains(.shift)    { result.insert(.shift) }
        if flags.contains(.command)  { result.insert(.command) }
        if flags.contains(.function) { result.insert(.fn) }
        return result
    }
}
