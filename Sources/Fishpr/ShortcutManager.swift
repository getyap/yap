import AppKit
import ApplicationServices
import Carbon
import FishprCore
import Foundation

/// Global keyboard shortcut monitor using `CGEventTap`.
/// Supports hold-to-talk, press-to-toggle, modifier-only shortcuts (e.g. Right ⌥, Fn),
/// paste-last, and conditional Esc interception only while the HUD is visible.
final class ShortcutManager: @unchecked Sendable {
    private let lock = NSLock()
    private var pushToTalk: ShortcutBinding
    private var pasteLast: ShortcutBinding
    private var toggleMode: Bool
    private var hudVisible = false
    private var paused = false

    private var stateMachine = ShortcutStateMachine()
    /// Tracks whether the modifier-only or combo push-to-talk key is physically held.
    private var pttActive = false
    /// For solo-modifier shortcuts in toggle mode, defer firing until clean key-up (no chord key pressed).
    private var soloModifierPendingToggle = false
    /// Timestamp when a solo-modifier hold started, used to auto-cancel if the user hits a chord (e.g. ⌥+Tab).
    private var soloHoldStartedAt: CFAbsoluteTime = 0
    private var pasteLastDown = false

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private let onEvent: @Sendable (FishprEvent) -> Void

    init(
        config: AppConfig,
        onEvent: @escaping @Sendable (FishprEvent) -> Void
    ) {
        self.pushToTalk = config.pushToTalk
        self.pasteLast = config.pasteLast
        self.toggleMode = config.shortcutMode.isToggle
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
        pasteLast = config.pasteLast
        toggleMode = config.shortcutMode.isToggle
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
            soloModifierPendingToggle = false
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
        let paste = pasteLast
        let toggle = toggleMode
        let visible = hudVisible
        lock.unlock()

        var emitEvent: FishprEvent?
        var swallow = false

        // 1. Esc (only while HUD is visible)
        if visible && keyCode == 53 && mods.isEmpty {
            if type == .keyDown {
                lock.lock()
                emitEvent = stateMachine.handle(.pressed, action: .dismiss, toggleMode: toggle)
                lock.unlock()
                swallow = true
            } else if type == .keyUp {
                lock.lock()
                emitEvent = stateMachine.handle(.released, action: .dismiss, toggleMode: toggle)
                lock.unlock()
                swallow = true
            }
        }

        // 2. Push-to-Talk shortcut
        if !swallow {
            if ptt.isModifierOnly {
                let normCode = ShortcutBinding.normalizedModifierKeyCode(keyCode)
                let normTarget = ShortcutBinding.normalizedModifierKeyCode(ptt.keyCode)
                if type == .flagsChanged && normCode == normTarget,
                   let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: normTarget) {
                    let isDown = mods.contains(flag)
                    let extraMods = mods.subtracting(flag)
                    lock.lock()
                    if isDown && extraMods.isEmpty && !pttActive && !soloModifierPendingToggle {
                        if toggle {
                            // In toggle mode, wait for clean release without another key so chords like ⌥+Tab don't trigger.
                            soloModifierPendingToggle = true
                        } else {
                            pttActive = true
                            soloHoldStartedAt = CFAbsoluteTimeGetCurrent()
                            emitEvent = stateMachine.handle(.pressed, action: .pushToTalk, toggleMode: false)
                        }
                    } else if !isDown {
                        if soloModifierPendingToggle {
                            soloModifierPendingToggle = false
                            _ = stateMachine.handle(.pressed, action: .pushToTalk, toggleMode: true)
                            _ = stateMachine.handle(.released, action: .pushToTalk, toggleMode: true)
                            emitEvent = .toggle
                        } else if pttActive {
                            pttActive = false
                            emitEvent = stateMachine.handle(.released, action: .pushToTalk, toggleMode: false)
                        }
                    } else if isDown && !extraMods.isEmpty {
                        // Another modifier was pressed alongside our solo modifier (chord) -> abort.
                        if soloModifierPendingToggle {
                            soloModifierPendingToggle = false
                        } else if pttActive {
                            pttActive = false
                            _ = stateMachine.handle(.released, action: .pushToTalk, toggleMode: false)
                            emitEvent = .dismiss
                        }
                    }
                    lock.unlock()
                } else if type == .flagsChanged {
                    // Different modifier pressed while holding solo modifier -> cancel chord cleanly.
                    lock.lock()
                    if soloModifierPendingToggle {
                        soloModifierPendingToggle = false
                    } else if pttActive && (CFAbsoluteTimeGetCurrent() - soloHoldStartedAt) < 0.8 {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk, toggleMode: false)
                        emitEvent = .dismiss
                    }
                    lock.unlock()
                } else if type == .keyDown {
                    // User pressed a regular key while holding a solo modifier (e.g. Right ⌥ + E, Fn + Delete):
                    // cancel dictation instead of polluting the app.
                    lock.lock()
                    if soloModifierPendingToggle {
                        soloModifierPendingToggle = false
                    } else if pttActive {
                        pttActive = false
                        _ = stateMachine.handle(.released, action: .pushToTalk, toggleMode: false)
                        emitEvent = .dismiss
                    }
                    lock.unlock()
                }
            } else {
                // Modifier + key combo
                if type == .keyDown && keyCode == ptt.keyCode && mods == ptt.modifiers {
                    swallow = true
                    if !isRepeat {
                        lock.lock()
                        pttActive = true
                        emitEvent = stateMachine.handle(.pressed, action: .pushToTalk, toggleMode: toggle)
                        lock.unlock()
                    }
                } else if type == .keyUp && keyCode == ptt.keyCode {
                    lock.lock()
                    if pttActive {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk, toggleMode: toggle)
                        swallow = true
                    }
                    lock.unlock()
                } else if type == .flagsChanged {
                    // In hold mode, if user releases the modifier before releasing the main key (e.g. releases Ctrl before Space),
                    // treat that as releasing push-to-talk!
                    lock.lock()
                    if pttActive && !mods.isSuperset(of: ptt.modifiers) {
                        pttActive = false
                        emitEvent = stateMachine.handle(.released, action: .pushToTalk, toggleMode: toggle)
                    }
                    lock.unlock()
                }
            }
        }

        // 3. Paste-Last shortcut (acts on release, matching fishpr)
        if !swallow && !paste.isModifierOnly {
            if type == .keyDown && keyCode == paste.keyCode && mods == paste.modifiers {
                swallow = true
                if !isRepeat {
                    lock.lock()
                    pasteLastDown = true
                    _ = stateMachine.handle(.pressed, action: .pasteLast, toggleMode: toggle)
                    lock.unlock()
                }
            } else if type == .keyUp && keyCode == paste.keyCode {
                lock.lock()
                if pasteLastDown {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast, toggleMode: toggle)
                    swallow = true
                }
                lock.unlock()
            } else if type == .flagsChanged {
                lock.lock()
                if pasteLastDown && !mods.isSuperset(of: paste.modifiers) {
                    pasteLastDown = false
                    emitEvent = stateMachine.handle(.released, action: .pasteLast, toggleMode: toggle)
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
        if flags.contains(.maskControl)   { result.insert(.control) }
        if flags.contains(.maskAlternate) { result.insert(.option) }
        if flags.contains(.maskShift)     { result.insert(.shift) }
        if flags.contains(.maskCommand)   { result.insert(.command) }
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
