import AppKit
import ApplicationServices
import Carbon
import YapCore
import Foundation
import os

/// Global keyboard shortcut monitor using `CGEventTap`.
/// Supports simultaneous Push-to-Talk (hold) and Hands-Free (toggle) shortcuts,
/// solo modifiers (Fn/Globe, Right ⌥, etc.), seamless hold → hands-free lock-in when
/// shortcuts share a modifier (e.g. `Fn` + `Fn+Space`), paste-last, and conditional Esc.
final class ShortcutManager: @unchecked Sendable {
    private let engine: OSAllocatedUnfairLock<ShortcutEngine>

    private var eventTap: CFMachPort?
    private var runLoopSource: CFRunLoopSource?
    private let onEvent: @Sendable (YapEvent) -> Void

    init(
        config: AppConfig,
        onEvent: @escaping @Sendable (YapEvent) -> Void
    ) {
        self.engine = OSAllocatedUnfairLock(initialState: ShortcutEngine(config: config))
        self.onEvent = onEvent
    }

    static func hasAccessibilityPermission(prompt: Bool = false) -> Bool {
        let key = "AXTrustedCheckOptionPrompt" as CFString
        let options = [key: prompt ? kCFBooleanTrue! : kCFBooleanFalse!] as CFDictionary
        return AXIsProcessTrustedWithOptions(options)
    }

    /// Prompts macOS to register Yap in Accessibility and opens System Settings directly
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
        engine.withLock { $0.update(config: config) }
    }

    func setHudVisible(_ visible: Bool) {
        engine.withLock { $0.setHudVisible(visible) }
    }

    /// Pauses global shortcut interception while the user is recording a new shortcut in the window.
    func setPaused(_ isPaused: Bool) {
        engine.withLock { $0.setPaused(isPaused) }
    }

    // MARK: - CGEventTap Callback

    private func handleTap(proxy: CGEventTapProxy, type: CGEventType, event: CGEvent) -> Unmanaged<CGEvent>? {
        if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
            if let tap = eventTap {
                CGEvent.tapEnable(tap: tap, enable: true)
            }
            return Unmanaged.passUnretained(event)
        }

        let kind: ShortcutKeyEvent.Kind
        switch type {
        case .keyDown: kind = .keyDown
        case .keyUp: kind = .keyUp
        case .flagsChanged: kind = .flagsChanged
        default: return Unmanaged.passUnretained(event)
        }

        // Runs for every keystroke on the Mac: ordinary typing leaves here without decoding the rest.
        let keyCode = UInt16(truncatingIfNeeded: event.getIntegerValueField(.keyboardEventKeycode))
        if engine.withLock({ $0.passesThrough(kind: kind, keyCode: keyCode) }) {
            return Unmanaged.passUnretained(event)
        }

        let flags = event.flags
        let input = ShortcutKeyEvent(
            kind: kind,
            keyCode: keyCode,
            modifiers: Self.modifiers(from: flags),
            rawFlags: flags.rawValue,
            isRepeat: event.getIntegerValueField(.keyboardEventAutorepeat) != 0,
            timestamp: CFAbsoluteTimeGetCurrent()
        )

        return process(input) ? nil : Unmanaged.passUnretained(event)
    }

    /// Runs one decoded key event through the engine and returns whether to swallow it.
    /// Also the entry point for scripted key events, which bypass only the `CGEventTap`.
    func process(_ input: ShortcutKeyEvent) -> Bool {
        let decision = engine.withLock { $0.handle(input) }

        if let emitEvent = decision.event {
            onEvent(emitEvent)
        }
        return decision.swallow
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
