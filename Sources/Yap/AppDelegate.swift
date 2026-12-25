import AppKit
import Foundation
import SwiftUI
import YapCore

extension Notification.Name {
    static let yapToggle = Notification.Name("io.github.mohiwalla.yap.toggle")
    static let yapOpenWindow = Notification.Name("io.github.mohiwalla.yap.openWindow")
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuDelegate {
    private enum AppState {
        case idle
        case recording(handsFree: Bool)
        case transcribing
        case failed(HudFailure)
    }

    private var config: AppConfig = ConfigStore.load()
    private var state: AppState = .idle
    private let microphone = MicrophoneStartup<AudioRecorder>(queue: AudioRecorder.hardwareQueue)
    private var pendingStartHandsFree: Bool?
    private var pendingSession: GoogleSpeechSession?
    private var startID = UUID()
    private var statusItem: NSStatusItem?
    private var statusItemVisibilityObservation: NSKeyValueObservation?
    private var menu: NSMenu!

    private var hud: HudController!
    private var shortcutManager: ShortcutManager!
    private let paster = ClipboardPaster()
    private let sounds = SoundEffects()
    private let mediaMuter = MediaMuter()
    private var audioDevices: AudioDeviceManager!

    /// `session` is nil when an on-device model transcribes, so no audio is streamed anywhere.
    private var activeRecording: (recorder: AudioRecorder, session: GoogleSpeechSession?, plan: TranscriptionPlan)?
    private let localModels = LocalModelManager()
    private var activeTranscriptionTask: Task<Void, Never>?
    private var delayedMuteTask: Task<Void, Never>?
    private var failedSamples: [Int16]?
    private var lastTranscript: String?

    private var viewModel: AppViewModel!
    private var mainWindow: NSWindow?
    private var mainTabVC: MainTabViewController?
    private var onboardingWindow: NSWindow?
    /// Runs only while a permission is missing.
    private lazy var permissionWatcher = PermissionWatcher { [weak self] in self?.viewModel.readPermissions() }
    private var shortcutRetry: Task<Void, Never>?
    private var isMenuOpen = false
    private var hasMainMenu = false
    /// The app icon trimmed to its artwork: `icon.png` without its transparent border, at 256 px.
    private var appLogo: NSImage?
    private var isSnapshotMode = false
    /// Held from the start of a dictation until its text is pasted. Otherwise macOS slows the timers of an
    /// app in the background, and with them the paste.
    private var dictationActivity: NSObjectProtocol?
    /// Test-only state, untouched unless telemetry or the control socket is on.
    private var testControl: TestControlServer?
    private var testTrace = TestTrace()

    private let hadMicrophoneAtLaunch: HeadStart<Bool>

    init(hasMicrophone: HeadStart<Bool>) {
        hadMicrophoneAtLaunch = hasMicrophone
        super.init()
    }

    @MainActor
    private final class TestTrace {
        var releasedAt: Date?
        var rawText: String?
        var historyID: String?

        init(releasedAt: Date? = nil, rawText: String? = nil) {
            self.releasedAt = releasedAt
            self.rawText = rawText
        }
    }

    private func ensureAppLogo() -> NSImage? {
        if appLogo == nil {
            appLogo = Self.image(named: "logo")
        }
        return appLogo
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        // What a returning user waits for: the menu bar icon and the shortcuts.
        NSApp.setActivationPolicy(.accessory)
        setupMenuBar()
        shortcutManager = ShortcutManager(config: config) { [weak self] event in
            Task { @MainActor [weak self] in
                self?.handle(event)
            }
        }
        viewModel = AppViewModel(
            config: config,
            hasMicrophone: hadMicrophoneAtLaunch.value,
            appIconProvider: { [weak self] in
                self?.ensureAppLogo()
            },
            localModels: localModels,
            onConfigChanged: { [weak self] newConfig in
                self?.applyConfig(newConfig)
            },
            onShortcutCaptureChanged: { [weak self] capturing in
                self?.shortcutManager?.setPaused(capturing)
            },
            onTabChanged: { [weak self] tab in
                self?.mainTabVC?.select(tab)
                self?.mainWindow?.title = tab.title
            },
            onRefreshDevices: { [weak self] in
                self?.audioDevices.refresh(notifySwitch: false)
            },
            onPermissionsRead: { [weak self] in
                self?.updateShortcutMonitor()
            }
        )
        updateShortcutMonitor()

        hud = HudController(
            logoProvider: { [weak self] in
                self?.ensureAppLogo()
            },
            onEvent: { [weak self] event in
                self?.handle(event)
            },
            onVisibilityChanged: { [weak self] visible in
                self?.shortcutManager?.setHudVisible(visible)
            }
        )

        // Off the main thread so a cold disk can't delay the menu bar icon and shortcuts.
        Task { @MainActor [weak self] in
            let text = await Task.detached(priority: .userInitiated) {
                Self.disableResponseCache()
                return HistoryStore.latest()?.text
            }.value
            if let self, self.lastTranscript == nil { self.lastTranscript = text }
        }

        audioDevices = AudioDeviceManager(selectedUID: config.selectedMicUID)

        viewModel.inputDevices = audioDevices.devices

        audioDevices.onDevicesChanged = { [weak self] devices in
            guard let self else { return }
            if self.viewModel.inputDevices != devices {
                self.viewModel.inputDevices = devices
            }
            self.refreshOpenMenu()
        }
        audioDevices.onActiveDeviceChanged = { [weak self] device in
            guard let self else { return }
            self.refreshOpenMenu()
            // Match Wispr Flow's MicSwitched mini HUD pill whenever the active audio input changes.
            if case .idle = self.state {
                self.hud.showNotice("Using \(device.name)", icon: "mic.fill")
            }
        }

        // Listen for CLI `--toggle` and `--window` commands from other invocations. These reach every
        // running Yap, so an isolated instance ignores them and leaves them to the user's own.
        if TestSeams.dataDir == nil {
            let dnc = DistributedNotificationCenter.default()
            dnc.addObserver(forName: .yapToggle, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.handle(.toggle)
                }
            }
            dnc.addObserver(forName: .yapOpenWindow, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor [weak self] in
                    self?.openMainWindow()
                }
            }
        }

        // Refresh permissions/login-item status when returning from System Settings (event-driven, zero idle polling).
        NotificationCenter.default.addObserver(
            forName: NSApplication.didBecomeActiveNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self, self.mainWindow?.isVisible == true || self.onboardingWindow?.isVisible == true else { return }
                self.viewModel.refreshPermissions(coalesced: true)
            }
        }

        // Optional visual verification hook: renders live UI views to PNGs and exits.
        if let snapDir = ProcessInfo.processInfo.environment["YAP_SNAPSHOT_DIR"] {
            isSnapshotMode = true
            runVisualSnapshots(to: URL(fileURLWithPath: snapDir))
            return
        }

        // Onboarding: show the dedicated welcome window on first launch; if a returning
        // user later revokes Microphone or Accessibility, fall back to Settings.
        let defaults = AppPaths.defaults
        let hasCompletedOnboarding = defaults.bool(forKey: FirstLaunch.completedKey)
        let needsPermissions = !viewModel.hasMicrophone || !viewModel.hasAccessibility
        if !hasCompletedOnboarding {
            openOnboardingWindow()
        } else if needsPermissions {
            openMainWindow(tab: .settings)
        }

        scheduleStartupUpdateCheck()

        if TestSeams.isAutomated { TestParentWatch.start() }
        if let dir = TestSeams.controlDir {
            testControl = TestControlServer(directory: dir) { [weak self] line in
                await self?.runTestCommand(line) ?? Data("{\"ok\":false}".utf8)
            }
        }
        TestTelemetry.emit(event: "app_ready", data: [
            "startup_ms": TestProcessInfo.millisecondsSinceLaunch(),
            "rss_kb": TestProcessInfo.memoryKB().rss,
        ])
    }

    /// Keeps linked frameworks from collecting HTTP responses in memory or on disk (Yap's own sessions have
    /// no cache), and deletes the ones that versions before 0.9 collected. Nothing ever read those.
    nonisolated private static func disableResponseCache() {
        URLCache.shared = URLCache(memoryCapacity: 0, diskCapacity: 0)
        guard TestSeams.dataDir == nil, let id = Bundle.main.bundleIdentifier,
              let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
        else { return }
        for name in ["Cache.db", "Cache.db-shm", "Cache.db-wal", "fsCachedData"] {
            try? FileManager.default.removeItem(at: caches.appendingPathComponent(id).appendingPathComponent(name))
        }
    }

    /// Checks for an update once, shortly after launch. Never repeats, so an idle Yap has no timer.
    private func scheduleStartupUpdateCheck() {
        guard !isSnapshotMode else { return }
        Task(priority: .background) { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(6), tolerance: .seconds(1))
            guard let self, let release = await self.viewModel.checkForUpdatesSilently() else { return }
            // Don't replace a recording, a retry, or a copy card, and don't float over an open Yap
            // window. About offers the update either way.
            guard case .idle = self.state, self.pendingStartHandsFree == nil, !self.hud.isVisible,
                  self.mainWindow?.isVisible != true, self.onboardingWindow?.isVisible != true
            else { return }
            self.hud.showNotice("Update v\(release.version) available — open About to install", icon: "info.circle")
        }
    }

    private func runVisualSnapshots(to dir: URL) {
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.openOnboardingWindow()
            self.permissionWatcher.stop()
            self.viewModel.hasMicrophone = false
            self.viewModel.hasAccessibility = false
            self.viewModel.onboardingTestText = ""
            try? await Task.sleep(nanoseconds: 350_000_000)
            self.snapshotWindow(self.onboardingWindow, to: dir.appendingPathComponent("onboarding_pending.png"))

            self.viewModel.hasMicrophone = true
            self.viewModel.hasAccessibility = true
            self.viewModel.onboardingTestText = "Hey, this feels super fast."
            try? await Task.sleep(nanoseconds: 350_000_000)
            self.snapshotWindow(self.onboardingWindow, to: dir.appendingPathComponent("onboarding_ready.png"))
            self.onboardingWindow?.orderOut(nil)

            self.openMainWindow()
            self.viewModel.selectedTab = .settings
            try? await Task.sleep(nanoseconds: 500_000_000)
            self.snapshotWindow(self.mainWindow, to: dir.appendingPathComponent("window_settings.png"))

            self.viewModel.selectedTab = .models
            try? await Task.sleep(nanoseconds: 500_000_000)
            self.snapshotWindow(self.mainWindow, to: dir.appendingPathComponent("window_models.png"))

            self.viewModel.selectedTab = .history
            self.viewModel.selectedID = self.viewModel.entries.first?.id
            self.viewModel.isWindowKey = true
            try? await Task.sleep(nanoseconds: 450_000_000)
            self.snapshotWindow(self.mainWindow, to: dir.appendingPathComponent("window_history.png"))

            self.viewModel.selectedTab = .about
            try? await Task.sleep(nanoseconds: 450_000_000)
            self.snapshotWindow(self.mainWindow, to: dir.appendingPathComponent("window_about.png"))

            self.hud.show(isToggleMode: false)
            self.hud.setLevel(0.65)
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_recording_hold.png"))

            self.hud.show(isToggleMode: true)
            self.hud.setLevel(0.65)
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_recording_toggle.png"))

            self.hud.busy()
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_busy.png"))

            self.hud.fail(.noSpeech)
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_nospeech.png"))

            self.hud.fail(.error)
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_error.png"))

            self.hud.offer("Hey, this is a quick dictation test to verify the floating HUD card on macOS.")
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_offer.png"))

            self.hud.showNotice("Using MacBook Pro Microphone", icon: "mic.fill")
            try? await Task.sleep(nanoseconds: 150_000_000)
            self.hud.snapshotPNG(to: dir.appendingPathComponent("hud_mic_switched.png"))

            NSApp.terminate(nil)
        }
    }

    private func snapshotWindow(_ window: NSWindow?, to url: URL) {
        guard let targetView = window?.contentView?.superview ?? window?.contentView else { return }
        targetView.layoutSubtreeIfNeeded()
        let bounds = targetView.bounds
        guard bounds.width > 0, bounds.height > 0,
              let rep = targetView.bitmapImageRepForCachingDisplay(in: bounds)
        else { return }
        targetView.cacheDisplay(in: bounds, to: rep)
        if let png = rep.representation(using: .png, properties: [:]) {
            try? png.write(to: url)
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        cancelPendingStart()
        delayedMuteTask?.cancel()
        mediaMuter.restore()
        paster.giveBack()
        permissionWatcher.stop()
        shortcutManager?.stop()
        if let active = activeRecording {
            _ = try? active.recorder.stop()
            active.session?.cancel()
        }
        activeTranscriptionTask?.cancel()
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        openMainWindow()
        return true
    }

    // MARK: - Permissions & Global Shortcut

    /// Listens for shortcuts as soon as Accessibility allows it, and watches for whatever is still missing.
    private func updateShortcutMonitor() {
        let isListening = viewModel.hasAccessibility && shortcutManager.start()
        if isListening && viewModel.hasMicrophone {
            permissionWatcher.stop()
        } else if !isSnapshotMode {
            permissionWatcher.start()
        }
        if viewModel.hasAccessibility && !isListening && shortcutRetry == nil {
            // Allowed, but macOS refused the event tap. Try again, less and less often.
            shortcutRetry = Task { [weak self] in
                for seconds in [1, 1, 2, 5, 10, 30, 60] {
                    try? await Task.sleep(for: .seconds(seconds))
                    guard let self, !Task.isCancelled else { return }
                    if self.shortcutManager.start() { break }
                }
                self?.shortcutRetry = nil
            }
        }
    }

    // MARK: - Main Menu (enables standard macOS Cmd+H / Cmd+W / Cmd+Q / Cmd+M / Edit shortcuts)

    /// Only once there's a window. AppKit adds Writing Tools to any Edit menu, and loads about 480
    /// frameworks for it (28 MB of resident memory) even in an app whose menus never show.
    private func setupMainMenu() {
        guard !hasMainMenu else { return }
        hasMainMenu = true
        let mainMenu = NSMenu()

        let appMenuItem = NSMenuItem()
        let appMenu = NSMenu(title: "Yap")
        let settingsMenuItem = appMenu.addItem(withTitle: "Settings…", action: #selector(menuOpenSettings), keyEquivalent: ",")
        settingsMenuItem.target = self
        appMenu.addItem(.separator())
        let hideItem = appMenu.addItem(withTitle: "Hide Yap", action: #selector(menuHideWindow), keyEquivalent: "h")
        hideItem.target = self
        let hideOthers = appMenu.addItem(
            withTitle: "Hide Others",
            action: #selector(NSApplication.hideOtherApplications(_:)),
            keyEquivalent: "h"
        )
        hideOthers.keyEquivalentModifierMask = [.command, .option]
        appMenu.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "Quit Yap", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        appMenuItem.submenu = appMenu
        mainMenu.addItem(appMenuItem)

        let fileMenuItem = NSMenuItem()
        let fileMenu = NSMenu(title: "File")
        fileMenu.addItem(withTitle: "Close Window", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        fileMenuItem.submenu = fileMenu
        mainMenu.addItem(fileMenuItem)

        let editMenuItem = NSMenuItem()
        let editMenu = NSMenu(title: "Edit")
        editMenu.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        let redo = editMenu.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        editMenu.addItem(.separator())
        editMenu.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        editMenu.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        editMenu.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        editMenu.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        editMenuItem.submenu = editMenu
        mainMenu.addItem(editMenuItem)

        let windowMenuItem = NSMenuItem()
        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        windowMenu.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        windowMenuItem.submenu = windowMenu
        mainMenu.addItem(windowMenuItem)

        NSApp.mainMenu = mainMenu
        NSApp.windowsMenu = windowMenu
    }

    // MARK: - Menu Bar

    private func setupMenuBar() {
        menu = NSMenu()
        menu.delegate = self
        if config.showMenuBarIcon {
            installMenuBarIcon()
        }
    }

    private func installMenuBarIcon() {
        guard !TestSeams.isInvisible else { return }
        removeMenuBarIcon()

        // Clear any stale AppKit/ControlCenter visibility keys from earlier builds so
        // re-enabling the icon after a Command-drag removal always shows immediately.
        let defaults = AppPaths.defaults
        defaults.removeObject(forKey: "NSStatusItem Visible YapStatusItem")
        defaults.removeObject(forKey: "NSStatusItem VisibleCC YapStatusItem")

        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.behavior = .removalAllowed
        item.isVisible = true
        if let button = item.button {
            button.image = Self.loadMenuBarTemplateIcon()
                ?? NSImage(systemSymbolName: "waveform", accessibilityDescription: "Yap")
            button.toolTip = "Yap"
        }
        item.menu = menu // Filled in when it opens.
        statusItem = item

        statusItemVisibilityObservation = item.observe(\.isVisible, options: [.new]) { [weak self] observed, _ in
            guard !observed.isVisible else { return }
            let observedID = ObjectIdentifier(observed)
            Task { @MainActor [weak self] in
                guard let self, let current = self.statusItem, ObjectIdentifier(current) == observedID else { return }
                self.removeMenuBarIcon()
                if self.config.showMenuBarIcon {
                    self.config.showMenuBarIcon = false
                    self.viewModel?.config.showMenuBarIcon = false
                    try? ConfigStore.save(self.config)
                }
            }
        }
    }

    private func removeMenuBarIcon() {
        statusItemVisibilityObservation?.invalidate()
        statusItemVisibilityObservation = nil
        if let item = statusItem {
            NSStatusBar.system.removeStatusItem(item)
            statusItem = nil
        }
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        rebuildMenu()
    }

    func menuWillOpen(_ menu: NSMenu) {
        isMenuOpen = true
    }

    func menuDidClose(_ menu: NSMenu) {
        isMenuOpen = false
    }

    private func refreshOpenMenu() {
        if isMenuOpen { rebuildMenu() }
    }

    private func rebuildMenu() {
        menu.removeAllItems()

        let isRecording: Bool
        let isBusy: Bool
        switch state {
        case .recording:
            isRecording = true; isBusy = false
        case .transcribing:
            isRecording = false; isBusy = true
        case .idle, .failed:
            isRecording = pendingStartHandsFree != nil; isBusy = false
        }

        let recTitle = isRecording ? "Stop Recording" : "Start Recording"
        let recItem = NSMenuItem(title: recTitle, action: #selector(menuToggleRecording), keyEquivalent: "")
        recItem.target = self
        recItem.isEnabled = !isBusy
        Self.applyShortcut(config.pushToTalk ?? config.handsFree, to: recItem, isEnabled: !isBusy) { [weak self] in
            self?.menuToggleRecording()
        }
        menu.addItem(recItem)

        let pasteEnabled = (lastTranscript != nil && !isRecording && !isBusy)
        let pasteItem = NSMenuItem(title: "Paste Last Transcription", action: #selector(menuPasteLast), keyEquivalent: "")
        pasteItem.target = self
        pasteItem.isEnabled = pasteEnabled
        Self.applyShortcut(config.pasteLast, to: pasteItem, isEnabled: pasteEnabled) { [weak self] in
            self?.menuPasteLast()
        }
        menu.addItem(pasteItem)

        menu.addItem(.separator())

        // Microphone submenu
        let micSubmenu = NSMenu()
        let autoMic = NSMenuItem(title: "System Default (Auto)", action: #selector(menuSelectMic(_:)), keyEquivalent: "")
        autoMic.target = self
        autoMic.representedObject = nil
        autoMic.state = config.selectedMicUID == nil ? .on : .off
        micSubmenu.addItem(autoMic)
        if let devices = audioDevices?.devices, !devices.isEmpty {
            micSubmenu.addItem(.separator())
            for dev in devices {
                let title = dev.isDefault ? "\(dev.name) (Default)" : dev.name
                let item = NSMenuItem(title: title, action: #selector(menuSelectMic(_:)), keyEquivalent: "")
                item.target = self
                item.representedObject = dev.id
                item.state = config.selectedMicUID == dev.id ? .on : .off
                micSubmenu.addItem(item)
            }
        }
        let activeMicName = audioDevices?.activeDevice()?.name
        let micRootTitle = activeMicName.map { "Microphone (\($0))" } ?? "Microphone"
        let micRoot = NSMenuItem(title: micRootTitle, action: nil, keyEquivalent: "")
        micRoot.submenu = micSubmenu
        menu.addItem(micRoot)

        menu.addItem(.separator())

        let historyItem = NSMenuItem(title: "History…", action: #selector(menuOpenHistory), keyEquivalent: "")
        historyItem.target = self
        menu.addItem(historyItem)

        let settingsItem = NSMenuItem(title: "Settings…", action: #selector(menuOpenSettings), keyEquivalent: ",")
        settingsItem.target = self
        menu.addItem(settingsItem)

        let updateItem = NSMenuItem(title: "Check for Updates…", action: #selector(menuCheckForUpdates), keyEquivalent: "")
        updateItem.target = self
        menu.addItem(updateItem)

        menu.addItem(.separator())

        let quitItem = NSMenuItem(title: "Quit", action: #selector(menuQuit), keyEquivalent: "q")
        quitItem.target = self
        menu.addItem(quitItem)
    }

    @objc private func menuToggleRecording() { handle(.toggle) }

    private static func applyShortcut(
        _ binding: ShortcutBinding?,
        to item: NSMenuItem,
        isEnabled: Bool,
        onAction: @escaping @MainActor () -> Void
    ) {
        item.badge = nil
        item.view = nil
        guard let binding else {
            item.keyEquivalent = ""
            item.keyEquivalentModifierMask = []
            return
        }

        // AppKit rejects NSEvent.ModifierFlags.function on third-party NSMenuItems (silently
        // stripping Fn and leaving bare Space). Render Fn / modifier-only shortcuts with a
        // lightweight borderless view so the shortcut sits flush-right in plain muted text
        // matching native key equivalents (⌃⌥V, ⌘Q) without a pill badge.
        if binding.isModifierOnly || binding.modifiers.contains(.fn) {
            item.keyEquivalent = ""
            item.keyEquivalentModifierMask = []
            item.view = ShortcutMenuItemView(
                title: item.title,
                shortcut: binding.displayString,
                isEnabled: isEnabled,
                onAction: onAction
            )
            return
        }

        guard let keyEq = menuKeyEquivalent(for: binding.keyCode) else {
            item.keyEquivalent = ""
            item.keyEquivalentModifierMask = []
            return
        }
        var mask: NSEvent.ModifierFlags = []
        if binding.modifiers.contains(.control) { mask.insert(.control) }
        if binding.modifiers.contains(.option)  { mask.insert(.option) }
        if binding.modifiers.contains(.shift)   { mask.insert(.shift) }
        if binding.modifiers.contains(.command) { mask.insert(.command) }
        item.keyEquivalent = keyEq
        item.keyEquivalentModifierMask = mask
    }

    private static func menuKeyEquivalent(for keyCode: UInt16) -> String? {
        switch keyCode {
        case 36:  return "\r"
        case 48:  return "\t"
        case 49:  return " "
        case 51:  return "\u{8}"
        case 53:  return "\u{1b}"
        case 96:  return String(UnicodeScalar(NSF5FunctionKey)!)
        case 97:  return String(UnicodeScalar(NSF6FunctionKey)!)
        case 98:  return String(UnicodeScalar(NSF7FunctionKey)!)
        case 99:  return String(UnicodeScalar(NSF3FunctionKey)!)
        case 100: return String(UnicodeScalar(NSF8FunctionKey)!)
        case 101: return String(UnicodeScalar(NSF9FunctionKey)!)
        case 103: return String(UnicodeScalar(NSF11FunctionKey)!)
        case 105: return String(UnicodeScalar(NSF13FunctionKey)!)
        case 107: return String(UnicodeScalar(NSF14FunctionKey)!)
        case 109: return String(UnicodeScalar(NSF10FunctionKey)!)
        case 111: return String(UnicodeScalar(NSF12FunctionKey)!)
        case 113: return String(UnicodeScalar(NSF15FunctionKey)!)
        case 115: return String(UnicodeScalar(NSHomeFunctionKey)!)
        case 116: return String(UnicodeScalar(NSPageUpFunctionKey)!)
        case 117: return String(UnicodeScalar(NSDeleteFunctionKey)!)
        case 118: return String(UnicodeScalar(NSF4FunctionKey)!)
        case 119: return String(UnicodeScalar(NSEndFunctionKey)!)
        case 120: return String(UnicodeScalar(NSF2FunctionKey)!)
        case 121: return String(UnicodeScalar(NSPageDownFunctionKey)!)
        case 122: return String(UnicodeScalar(NSF1FunctionKey)!)
        case 123: return String(UnicodeScalar(NSLeftArrowFunctionKey)!)
        case 124: return String(UnicodeScalar(NSRightArrowFunctionKey)!)
        case 125: return String(UnicodeScalar(NSDownArrowFunctionKey)!)
        case 126: return String(UnicodeScalar(NSUpArrowFunctionKey)!)
        default:
            let name = ShortcutBinding.keyName(for: keyCode)
            guard name.count == 1 else { return nil }
            return name.lowercased()
        }
    }
    @objc private func menuPasteLast() { handle(.pasteLast) }
    @objc private func menuOpenWindow() { openMainWindow() }
    @objc private func menuOpenHistory() {
        openMainWindow(tab: .history)
    }
    @objc private func menuOpenSettings() {
        openMainWindow(tab: .settings)
    }
    @objc private func menuHideWindow() {
        NSApp.hide(nil)
    }
    @objc private func menuQuit() { handle(.quit) }

    @objc private func menuSelectMic(_ sender: NSMenuItem) {
        let uid = sender.representedObject as? String
        viewModel.updateConfig { $0.selectedMicUID = uid }
    }

    @objc private func menuCheckForUpdates() {
        openMainWindow(tab: .about)
        viewModel.checkForUpdates()
    }

    private func applyConfig(_ newConfig: AppConfig) {
        let micChanged = (config.selectedMicUID != newConfig.selectedMicUID)
        let menuBarChanged = (config.showMenuBarIcon != newConfig.showMenuBarIcon)
        let leftLocalModel = config.transcriptionModel.needsDownload && newConfig.transcriptionModel != config.transcriptionModel
        config = newConfig
        if leftLocalModel {
            localModels.unload()
        }
        shortcutManager.update(config: newConfig)
        if micChanged {
            audioDevices.setSelectedUID(newConfig.selectedMicUID, notifyIfChanged: true)
        }
        if menuBarChanged {
            if newConfig.showMenuBarIcon {
                installMenuBarIcon()
            } else {
                removeMenuBarIcon()
            }
        }
        refreshOpenMenu()
    }

    // MARK: - Dock & Activation Policy

    /// Show Yap in the Dock, Cmd+Tab switcher, and menu bar app label while any window is open.
    /// Leave `NSApp.applicationIconImage` untouched so macOS uses the properly padded `AppIcon.icns`.
    private func showInDockAndActivate() {
        if NSApp.activationPolicy() != .regular {
            NSApp.setActivationPolicy(.regular)
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    private func present(_ window: NSWindow) {
        if TestSeams.isInvisible {
            // Still a real, ordered-in window, so its lifecycle and controls can be tested.
            window.alphaValue = 0
            window.ignoresMouseEvents = true
            window.collectionBehavior = [.transient, .ignoresCycle]
            window.orderBack(nil)
        } else {
            showInDockAndActivate()
            window.makeKeyAndOrderFront(nil)
        }
        // After the window's first frame, which it would otherwise hold up.
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(100)) { [weak self] in self?.setupMainMenu() }
        TestTelemetry.emit(event: "window_opened", data: [
            "window": window === onboardingWindow ? "onboarding" : "main",
            "tab": viewModel.selectedTab.title,
        ])
    }

    /// Return to accessory (menu-bar-only) mode once no normal Yap windows remain visible.
    private func hideFromDockIfNoWindows() {
        let mainVisible = (mainWindow?.isVisible == true) || (mainWindow?.isMiniaturized == true)
        let onboardingVisible = (onboardingWindow?.isVisible == true) || (onboardingWindow?.isMiniaturized == true)
        if !mainVisible && !onboardingVisible && NSApp.activationPolicy() != .accessory {
            NSApp.setActivationPolicy(.accessory)
        }
    }

    // MARK: - Onboarding Window

    func openOnboardingWindow() {
        viewModel.readPermissions(coalesced: true)
        if let existing = onboardingWindow {
            present(existing)
            return
        }

        let content = OnboardingView(
            vm: viewModel,
            onOpenSettings: { [weak self] in
                guard let self else { return }
                if self.viewModel.hasMicrophone && self.viewModel.hasAccessibility {
                    AppPaths.defaults.set(true, forKey: FirstLaunch.completedKey)
                }
                self.openMainWindow(tab: .settings)
                self.onboardingWindow?.close()
            },
            onFinish: { [weak self] in
                guard let self else { return }
                AppPaths.defaults.set(true, forKey: FirstLaunch.completedKey)
                let ready = self.viewModel.hasMicrophone && self.viewModel.hasAccessibility
                let shortcut = (self.config.pushToTalk ?? self.config.handsFree)?.displayString ?? "Fn"
                self.onboardingWindow?.close()
                if ready {
                    self.hud.showNotice("Ready — hold \(shortcut) anywhere", icon: "checkmark.circle.fill")
                }
            }
        )
        let hc = NSHostingController(rootView: content)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 420, height: 486),
            styleMask: [.titled, .closable, .fullSizeContentView], backing: .buffered, defer: false
        )
        window.title = "Welcome to Yap"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.contentViewController = hc
        window.setContentSize(NSSize(width: 420, height: 486)) // Plus the title bar, which SwiftUI adds.
        window.center()
        onboardingWindow = window

        present(window)
    }

    // MARK: - Main Window

    func openMainWindow(tab: MainTab? = nil) {
        viewModel.refreshPermissions()
        if let tab {
            viewModel.selectedTab = tab
        } else if !viewModel.hasMicrophone || !viewModel.hasAccessibility {
            viewModel.selectedTab = .settings
        }
        if let existing = mainWindow {
            viewModel.reloadHistory()
            present(existing)
            return
        }

        let tabVC = MainTabViewController(vm: viewModel)
        mainTabVC = tabVC
        let window = NSWindow(contentViewController: tabVC)
        window.title = viewModel.selectedTab.title
        window.setContentSize(viewModel.selectedTab.defaultContentSize)
        window.minSize = NSSize(width: 440, height: 280)
        window.styleMask = [.titled, .closable, .miniaturizable, .resizable]
        window.toolbarStyle = .preference
        window.isReleasedWhenClosed = false
        window.delegate = self
        window.center()
        mainWindow = window

        viewModel.reloadHistory()
        present(window)
    }

    func windowDidBecomeKey(_ notification: Notification) {
        if let win = notification.object as? NSWindow, win === mainWindow {
            viewModel.isWindowKey = true
        }
        viewModel.refreshPermissions(coalesced: true)
    }

    func windowDidMiniaturize(_ notification: Notification) {
        if mainWindow?.isVisible != true && onboardingWindow?.isVisible != true {
            viewModel.stopShortcutRecording()
        }
    }

    func windowDidDeminiaturize(_ notification: Notification) {
        viewModel.refreshPermissions(coalesced: true)
    }

    func windowDidResignKey(_ notification: Notification) {
        if let win = notification.object as? NSWindow, win === mainWindow {
            viewModel.isWindowKey = false
            viewModel.stopShortcutRecording()
        }
    }

    func windowWillClose(_ notification: Notification) {
        let closed = notification.object as? NSWindow
        TestTelemetry.emit(event: "window_closed", data: [
            "window": closed === onboardingWindow ? "onboarding" : "main",
        ])
        if closed === onboardingWindow {
            if viewModel.hasMicrophone && viewModel.hasAccessibility {
                AppPaths.defaults.set(true, forKey: FirstLaunch.completedKey)
            }
            if !isSnapshotMode {
                onboardingWindow = nil
            }
            if mainWindow?.isVisible != true {
                viewModel.stopShortcutRecording()
            }
        } else if closed === mainWindow {
            viewModel.stopShortcutRecording()
            if !isSnapshotMode {
                mainWindow = nil
                mainTabVC = nil
                viewModel.releaseHistoryCache()
            }
        }
        // Defer one turn so `isVisible` reflects the closed window (and doesn't flicker on Onboarding -> Settings).
        DispatchQueue.main.async { [weak self] in
            self?.hideFromDockIfNoWindows()
        }
    }

    // MARK: - Core State Machine

    private func setState(_ newState: AppState) {
        state = newState
        switch newState {
        case .recording, .transcribing:
            beginDictationActivity()
        case .idle, .failed:
            endDictationActivity()
            paster.discardPreparation()
        }
        switch newState {
        case .idle:
            hud.hide()
        case .recording(let handsFree):
            hud.show(isToggleMode: handsFree)
        case .transcribing:
            hud.busy()
        case .failed(let why):
            hud.fail(why)
        }
    }

    private func beginDictationActivity() {
        guard dictationActivity == nil else { return }
        dictationActivity = ProcessInfo.processInfo.beginActivity(
            options: [.userInitiatedAllowingIdleSystemSleep, .latencyCritical], reason: "Dictation"
        )
    }

    private func endDictationActivity() {
        guard let activity = dictationActivity else { return }
        dictationActivity = nil
        ProcessInfo.processInfo.endActivity(activity)
    }

    private func handle(_ event: YapEvent) {
        switch event {
        case .quit:
            NSApp.terminate(nil)

        case .startHold:
            switch state {
            case .idle, .failed:
                startRecording(handsFree: false)
            case .recording(let handsFree):
                if handsFree {
                    // Pressing Push-to-Talk again while in Hands-Free mode stops and transcribes (matching Wispr Flow).
                    stopRecordingAndTranscribe()
                }
            case .transcribing:
                break
            }

        case .stopHold:
            if pendingStartHandsFree == false {
                cancelPendingStart()
                return
            }
            if case .recording(let handsFree) = state, !handsFree {
                stopRecordingAndTranscribe()
            }

        case .toggleHandsFree:
            if let handsFree = pendingStartHandsFree {
                if handsFree { cancelPendingStart() }
                else { pendingStartHandsFree = true }
                return
            }
            switch state {
            case .recording(let handsFree):
                if handsFree {
                    stopRecordingAndTranscribe()
                } else {
                    // Seamless hold -> hands-free lock-in without dropping audio!
                    setState(.recording(handsFree: true))
                }
            case .idle, .failed:
                startRecording(handsFree: true)
            case .transcribing:
                break
            }

        case .toggle:
            if pendingStartHandsFree != nil { cancelPendingStart(); return }
            switch state {
            case .recording:
                stopRecordingAndTranscribe()
            case .idle, .failed:
                startRecording(handsFree: true)
            case .transcribing:
                break
            }

        case .stop:
            cancelPendingStart()
            if case .recording = state {
                stopRecordingAndTranscribe()
            }

        case .dismiss:
            cancelPendingStart()
            switch state {
            case .recording:
                cancelRecording()
            case .transcribing:
                cancelTranscription()
            case .idle, .failed:
                failedSamples = nil
                setState(.idle)
            }

        case .retry:
            guard pendingStartHandsFree == nil else { return }
            guard case .failed = state, let samples = failedSamples else { return }
            failedSamples = nil
            let plan = currentTranscriptionPlan()
            let session = plan.usesCloud ? GoogleSpeechSession.replay(samples: samples) : nil
            runTranscription(session: session, plan: plan, samples: samples, checkSpeech: false)

        case .pasteLast:
            guard case .idle = state, let text = lastTranscript else { return }
            if TestTelemetry.isEnabled { testTrace = TestTrace(rawText: text) }
            Task { @MainActor [weak self] in
                guard let self else { return }
                await self.deliver(text)
            }

        case .copyLast:
            if let text = lastTranscript {
                paster.copyToClipboard(text)
            }
        }
    }

    private func cancelPendingStart() {
        guard pendingStartHandsFree != nil else { return }
        startID = UUID()
        pendingStartHandsFree = nil
        microphone.cancel()
        pendingSession?.cancel()
        pendingSession = nil
    }

    private func startRecording(handsFree: Bool) {
        guard pendingStartHandsFree == nil else { return }
        pendingStartHandsFree = handsFree
        startID = UUID()
        Task { @MainActor [weak self, startID] in
            let granted = await AudioRecorder.checkPermission()
            guard let self, self.startID == startID else { return }
            // Only when the answer changed: a full refresh here would delay every dictation.
            if self.viewModel.hasMicrophone != granted { self.viewModel.refreshPermissions() }
            guard granted else {
                self.cancelPendingStart()
                self.openMainWindow()
                return
            }
            self.beginCapture()
        }
    }

    private func beginCapture() {
        failedSamples = nil
        let plan = currentTranscriptionPlan()
        let session = plan.usesCloud ? GoogleSpeechSession() : nil
        let device = audioDevices.activeDevice()
        pendingSession = session
        // Nil for on-device models, so nobody copies chunks that aren't read.
        var onChunk: (@Sendable (Data) -> Void)?
        if let session {
            onChunk = { session.sendAudio($0) }
        }
        microphone.start(open: { [onChunk] cancelled in
            try AudioRecorder.start(device: device, cancelled: cancelled, onChunk: onChunk)
        }, discard: { _ = try? $0.stop() }) { [weak self] result in
            guard let self, let handsFree = self.pendingStartHandsFree else { return }
            pendingStartHandsFree = nil
            pendingSession = nil
            guard case .success(let recorder) = result else {
                session?.cancel()
                if case .failure(let error) = result {
                    fputs("yap: couldn't start recording: \(error)\n", stderr)
                }
                TestTelemetry.emit(event: "record_failed", data: ["error": "\(result)"])
                setState(.failed(.error))
                return
            }
            activeRecording = (recorder, session, plan)
            setState(.recording(handsFree: handsFree))
            hud.levelSource = { recorder.level }
            TestTelemetry.emit(event: "record_start", data: [
                "mode": handsFree ? "hands_free" : "hold",
                "model": plan.primary.rawValue,
                "audio_source": TestAudio.wavPath != nil ? "injected_wav" : "microphone",
            ])

            if config.soundEffectsEnabled {
                sounds.playStart()
            }
            delayedMuteTask?.cancel()
            if config.muteMediaWhileDictating {
                if config.soundEffectsEnabled {
                    // Let the subtle start pop finish before muting output.
                    delayedMuteTask = Task { @MainActor [weak self] in
                        try? await Task.sleep(nanoseconds: 80_000_000)
                        guard !Task.isCancelled, let self, case .recording = self.state else { return }
                        self.mediaMuter.muteForDictation()
                    }
                } else {
                    mediaMuter.muteForDictation()
                }
            }
        }
        if plan.primary.isOnDevice {
            // Load while the user speaks so the model is warm when they release.
            localModels.prewarm(plan.primary)
        }
        if config.cleanupEnabled {
            Task.detached(priority: .userInitiated) { [cleanup = localModels.cleanup] in await cleanup.prewarm() }
        }
    }

    private func stopRecordingAndTranscribe() {
        guard let (recorder, session, plan) = activeRecording else { return }
        activeRecording = nil
        if TestTelemetry.isEnabled { testTrace = TestTrace(releasedAt: Date()) }

        // Send the end of the recording before anything else, so nothing below can hold up the transcript.
        let recording = Result { try recorder.stop() }
        hud.levelSource = nil
        if case .success = recording { session?.finishAudio() }

        delayedMuteTask?.cancel()
        delayedMuteTask = nil
        mediaMuter.restore()
        if config.soundEffectsEnabled {
            sounds.playStop()
        }
        switch recording {
        case .success(let samples):
            TestTelemetry.emit(event: "record_stop", data: ["samples": samples.count])
            runTranscription(session: session, plan: plan, samples: samples, checkSpeech: true)
        case .failure(let error):
            session?.cancel()
            fputs("yap: recording failed: \(error.localizedDescription)\n", stderr)
            TestTelemetry.emit(event: "record_failed", data: ["error": error.localizedDescription])
            setState(.idle)
        }
    }

    private func cancelRecording() {
        guard let (recorder, session, _) = activeRecording else { return }
        activeRecording = nil
        delayedMuteTask?.cancel()
        delayedMuteTask = nil
        mediaMuter.restore()
        hud.levelSource = nil
        session?.cancel()
        if let samples = try? recorder.stop() {
            failedSamples = samples
            setState(.failed(.cancelled))
        } else {
            setState(.idle)
        }
        TestTelemetry.emit(event: "cancelled", data: ["stage": "recording", "retained_samples": failedSamples?.count ?? 0])
    }

    private func cancelTranscription() {
        activeTranscriptionTask?.cancel()
        activeTranscriptionTask = nil
        TestTelemetry.emit(event: "cancelled", data: ["stage": "transcribing", "retained_samples": failedSamples?.count ?? 0])
        // failedSamples is already populated when transcription started
        if failedSamples != nil {
            setState(.failed(.cancelled))
        } else {
            setState(.idle)
        }
    }

    private func currentTranscriptionPlan() -> TranscriptionPlan {
        let choices: Set = [config.transcriptionModel, config.fallbackModel]
        return TranscriptionPlan.make(config: config, downloaded: choices.filter(localModels.isReady))
    }

    private func transcribe(
        with model: TranscriptionModelID,
        session: GoogleSpeechSession?,
        samples: [Int16]
    ) async throws -> String {
        switch model {
        case .cloud:
            guard let session else { throw LocalModelError.unsupported }
            return try await session.finish()
        case .appleSpeech:
            return try await OfflineSpeechTranscriber.transcribe(samples: samples)
        default:
            return try await localModels.transcribe(model, samples: samples)
        }
    }

    private func runTranscription(session: GoogleSpeechSession?, plan: TranscriptionPlan, samples: [Int16], checkSpeech: Bool) {
        setState(.transcribing)
        paster.prepare(smartContext: config.smartContextFormatting)
        failedSamples = samples
        TestTelemetry.emit(event: "transcribe_start", data: [
            "model": plan.primary.rawValue, "samples": samples.count, "is_retry": !checkSpeech,
        ])

        activeTranscriptionTask?.cancel()
        activeTranscriptionTask = Task(priority: .userInitiated) { @MainActor [weak self] in
            guard let self else { return }
            defer { self.activeTranscriptionTask = nil }

            do {
                if checkSpeech {
                    let hasSpeech = await Task.detached(priority: .userInitiated) {
                        AudioUtils.hasSpeech(samples: samples)
                    }.value
                    if Task.isCancelled {
                        session?.cancel()
                        return
                    }
                    if !hasSpeech {
                        session?.cancel()
                        self.failedSamples = samples
                        self.setState(.failed(.noSpeech))
                        TestTelemetry.emit(event: "transcribe_failed", data: ["reason": "no_speech", "stage": "local_vad"])
                        return
                    }
                }

                let text: String
                var source = plan.primary
                do {
                    text = try await self.transcribe(with: plan.primary, session: session, samples: samples)
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    if Task.isCancelled { return }
                    guard let fallback = plan.fallback else {
                        throw error
                    }
                    fputs("yap: \(plan.primary.rawValue) failed (\(error.localizedDescription)), trying \(fallback.rawValue)...\n", stderr)
                    TestTelemetry.emit(event: "transcribe_fallback", data: [
                        "from": plan.primary.rawValue, "to": fallback.rawValue, "error": error.localizedDescription,
                    ])
                    source = fallback
                    text = try await self.transcribe(with: fallback, session: nil, samples: samples)
                }
                if Task.isCancelled { return }

                let raw = text.trimmingCharacters(in: .whitespacesAndNewlines)
                guard !raw.isEmpty else {
                    self.failedSamples = samples
                    self.setState(.failed(.noSpeech))
                    TestTelemetry.emit(event: "transcribe_failed", data: ["reason": "no_speech", "stage": "recognizer"])
                    return
                }

                TestTelemetry.emit(event: "transcribe_done", data: ["model": source.rawValue, "raw_text": raw])
                if TestTelemetry.isEnabled { self.testTrace.rawText = raw }

                let trimmed = self.config.cleanupEnabled
                    ? await self.localModels.cleanup.clean(raw, source: source) : raw
                guard !Task.isCancelled else { return }
                TestTelemetry.emit(event: "cleanup_done", data: [
                    "enabled": self.config.cleanupEnabled, "installed": TranscriptCleanup.installed,
                    "changed": trimmed != raw, "text": trimmed,
                ])
                self.failedSamples = nil
                self.lastTranscript = trimmed

                // Save to history in background, then prepend to the open History view in O(1).
                let samplesCopy = samples
                let trace = self.testTrace
                Task.detached(priority: .utility) { [weak self] in
                    do {
                        let entry = try HistoryStore.save(text: trimmed, samples: samplesCopy)
                        await MainActor.run { [weak self] in
                            self?.viewModel.insertSavedEntry(entry)
                            trace.historyID = entry.id
                        }
                        TestTelemetry.emit(event: "history_saved", data: [
                            "history_id": entry.id, "text": entry.text, "audio": entry.audioURL.lastPathComponent,
                        ])
                    } catch {
                        fputs("yap: couldn't save history: \(error)\n", stderr)
                    }
                }

                await self.deliver(trimmed)
            } catch is CancellationError {
                session?.cancel()
            } catch {
                if Task.isCancelled { return }
                fputs("yap: transcription failed: \(error.localizedDescription)\n", stderr)
                self.failedSamples = samples
                self.setState(.failed(.error))
                TestTelemetry.emit(event: "transcribe_failed", data: [
                    "reason": "error", "stage": "recognizer", "error": error.localizedDescription,
                ])
            }
        }
    }

    private func deliver(_ text: String) async {
        beginDictationActivity()
        let pasted = await paster.paste(text, smartContext: config.smartContextFormatting)
        // The text is in place, so Yap is ready for the next dictation. Only the clipboard is still to come back.
        if case .recording = state {
            // Paste Last leaves the shortcuts free, and the user has started speaking since.
        } else if pasted {
            setState(.idle)
        } else {
            state = .idle
            endDictationActivity()
            hud.offer(text)
        }
        guard TestTelemetry.isEnabled else { return }
        let report = paster.report
        Task { [testTrace] in
            await paster.finish()
            emitPasteDone(text: text, pasted: pasted, report: report, testTrace: testTrace)
        }
    }

    private func emitPasteDone(text: String, pasted: Bool, report: ClipboardPaster.Report?, testTrace: TestTrace) {
        var data: [String: Any] = [
            "pasted": pasted,
            "raw_text": testTrace.rawText ?? text,
            "text": text,
            "pasted_text": pasted ? report?.pastedText ?? "" : "",
            "smart_context": report?.smartContext ?? "off",
            "paste_mode": SimulatedPasteTarget.shared != nil ? "simulated_cmd_v" : "live_cmd_v",
            "history_id": testTrace.historyID ?? NSNull(),
        ]
        // Release until the target app read the text, which is when it appears for the user.
        if let released = testTrace.releasedAt, let fetched = report?.fetchedAt {
            data["release_to_paste_ms"] = fetched.timeIntervalSince(released) * 1000
        }
        TestTelemetry.emit(event: "paste_done", data: data)
    }

    // MARK: - Icon Helpers

    /// A PNG from SwiftPM's resource bundle: in the app's Resources folder, or beside a bare binary.
    private static func image(named name: String) -> NSImage? {
        guard let bundle = Bundle.main.resourceURL.flatMap({ Bundle(url: $0.appendingPathComponent("yap_Yap.bundle")) }),
              let url = bundle.url(forResource: name, withExtension: "png")
        else { return nil }
        return NSImage(contentsOf: url)
    }

    /// Loads `menubar-icon.png` as a monochrome macOS template image (`isTemplate = true`)
    /// so macOS automatically tints it to match light/dark menu bars, wallpaper vibrancy,
    /// and inactive displays.
    private static func loadMenuBarTemplateIcon() -> NSImage? {
        guard let img = image(named: "menubar-icon") else { return nil }
        img.size = NSSize(width: 18, height: 18)
        img.isTemplate = true
        img.accessibilityDescription = "Yap"
        return img
    }
}

/// Lightweight borderless menu item view for `Fn` / modifier-only shortcuts where AppKit
/// rejects `.function` on `NSMenuItem.keyEquivalentModifierMask`. Renders plain flush-right
/// muted shortcut text aligned with native key equivalents (`⌃⌥V`, `⌘Q`) and native blue hover.
@MainActor
private final class ShortcutMenuItemView: NSView {
    private let titleLabel: NSTextField
    private let shortcutLabel: NSTextField
    private let isEnabled: Bool
    private let onAction: @MainActor () -> Void
    private var isHovered = false {
        didSet {
            guard oldValue != isHovered else { return }
            updateColors()
            needsDisplay = true
        }
    }

    init(
        title: String,
        shortcut: String,
        isEnabled: Bool,
        onAction: @escaping @MainActor () -> Void
    ) {
        self.isEnabled = isEnabled
        self.onAction = onAction

        let font = NSFont.menuFont(ofSize: 0)
        self.titleLabel = NSTextField(labelWithString: title)
        self.titleLabel.font = font
        self.titleLabel.translatesAutoresizingMaskIntoConstraints = false

        self.shortcutLabel = NSTextField(labelWithString: shortcut)
        self.shortcutLabel.font = font
        self.shortcutLabel.alignment = .right
        self.shortcutLabel.translatesAutoresizingMaskIntoConstraints = false

        super.init(frame: NSRect(x: 0, y: 0, width: 260, height: 22))
        self.autoresizingMask = [.width]

        addSubview(titleLabel)
        addSubview(shortcutLabel)
        NSLayoutConstraint.activate([
            titleLabel.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 14),
            titleLabel.centerYAnchor.constraint(equalTo: centerYAnchor),
            shortcutLabel.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -14),
            shortcutLabel.centerYAnchor.constraint(equalTo: centerYAnchor),
            shortcutLabel.leadingAnchor.constraint(greaterThanOrEqualTo: titleLabel.trailingAnchor, constant: 20),
        ])
        updateColors()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        for area in trackingAreas {
            removeTrackingArea(area)
        }
        addTrackingArea(NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        ))
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            isHovered = false
        }
    }

    override func mouseEntered(with event: NSEvent) {
        if isEnabled { isHovered = true }
    }

    override func mouseExited(with event: NSEvent) {
        isHovered = false
    }

    override func mouseUp(with event: NSEvent) {
        guard isEnabled else { return }
        isHovered = false
        enclosingMenuItem?.menu?.cancelTracking()
        onAction()
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        if isHovered && isEnabled {
            NSColor.selectedContentBackgroundColor.setFill()
            NSBezierPath(roundedRect: bounds.insetBy(dx: 5, dy: 0), xRadius: 5, yRadius: 5).fill()
        }
    }

    private func updateColors() {
        if !isEnabled {
            titleLabel.textColor = .disabledControlTextColor
            shortcutLabel.textColor = .disabledControlTextColor
        } else if isHovered {
            titleLabel.textColor = .white
            shortcutLabel.textColor = .white
        } else {
            titleLabel.textColor = .labelColor
            shortcutLabel.textColor = .tertiaryLabelColor
        }
    }
}

// MARK: - Test Control

/// Commands accepted on `$YAP_TEST_CONTROL_DIR/control.sock`. Each one enters the app where the
/// shortcut, menu, or window would, so the recording, transcription, and paste paths are the real ones.
extension AppDelegate {
    private struct CommandError: LocalizedError {
        let errorDescription: String?
        init(_ message: String) { errorDescription = message }
    }

    fileprivate func runTestCommand(_ line: Data) async -> Data {
        var reply: [String: Any]
        do {
            guard let command = try JSONSerialization.jsonObject(with: line) as? [String: Any],
                  let name = command["cmd"] as? String
            else { throw CommandError("Expected {\"cmd\": ...}") }
            reply = try await perform(name, command)
            reply["ok"] = true
        } catch {
            reply = ["ok": false, "error": error.localizedDescription]
        }
        reply["state"] = stateName
        return (try? JSONSerialization.data(withJSONObject: reply, options: [.sortedKeys])) ?? Data("{\"ok\":false}".utf8)
    }

    private var stateName: String {
        switch state {
        case .idle: return pendingStartHandsFree == nil ? "idle" : "starting"
        case .recording(let handsFree): return handsFree ? "recording_hands_free" : "recording_hold"
        case .transcribing: return "transcribing"
        case .failed(.error): return "failed_error"
        case .failed(.noSpeech): return "failed_no_speech"
        case .failed(.cancelled): return "failed_cancelled"
        }
    }

    private func waitWhileStarting() async {
        while pendingStartHandsFree != nil {
            try? await Task.sleep(nanoseconds: 2_000_000)
        }
    }

    private func perform(_ name: String, _ command: [String: Any]) async throws -> [String: Any] {
        switch name {
        case "start_recording":
            if let wav = command["wav"] as? String { TestAudio.setWAVPath(wav) }
            handle(command["mode"] as? String == "hands_free" ? .toggleHandsFree : .startHold)
            // The start itself is asynchronous (permission check, then opening the input).
            await waitWhileStarting()
            guard case .recording = state else { throw CommandError("Recording didn't start") }
        case "stop_recording":
            if case .recording(false) = state { handle(.stopHold) } else { handle(.stop) }
        case "event":
            let events: [String: YapEvent] = [
                "start_hold": .startHold, "stop_hold": .stopHold, "toggle_hands_free": .toggleHandsFree,
                "toggle": .toggle, "dismiss": .dismiss,
            ]
            guard let event = events[command["name"] as? String ?? ""] else { throw CommandError("Unknown event") }
            handle(event)
            await waitWhileStarting()
        case "key":
            return ["swallowed": try await sendKey(command)]
        case "cancel":
            handle(.dismiss)
        case "retry":
            handle(.retry)
        case "paste_last":
            handle(.pasteLast)
        case "copy_last":
            handle(.copyLast)
        case "set_wav":
            TestAudio.setWAVPath(command["wav"] as? String)
        case "set_fault":
            TestFaults.set(try TestFaults.parse(command["fault"] as? String ?? ""))
            return ["faults": TestFaults.current.map(\.rawValue).sorted()]
        case "set_context":
            let before = command["before"] as? String, after = command["after"] as? String
            paster.simulatedContext = (before ?? after) == nil ? nil : (before, after)
        case "set_config":
            try patchConfig(command["patch"] as? [String: Any] ?? [:])
        case "open_window":
            try openTestWindow(command["tab"] as? String ?? "history")
        case "close_window":
            mainWindow?.close()
            onboardingWindow?.close()
        case "inspect_window":
            guard let window = visibleWindow else { throw CommandError("No window is open") }
            return [
                "title": window.title,
                "tabs": window.toolbar?.items.map(\.label) ?? [],
                "nodes": TestAccessibilityTree.elements(titled: window.title).map(TestAccessibilityTree.describe),
            ]
        case "press":
            return ["pressed": try press(command["label"] as? String ?? "")]
        case "search":
            return try await search(command["query"] as? String ?? "")
        case "history":
            return ["entries": HistoryStore.list().map { ["id": $0.id, "text": $0.text, "audio": $0.audioURL.path] }]
        case "export_audio":
            let entry = try historyEntry(command)
            guard let path = command["path"] as? String else { throw CommandError("Missing path") }
            try AppViewModel.exportAudio(entry, to: URL(fileURLWithPath: path))
        case "request_delete":
            viewModel.requestDelete(try historyEntry(command))
            return ["awaiting_confirmation": viewModel.pendingDelete != nil]
        case "confirm_delete":
            viewModel.confirmPendingDelete()
        case "check_updates":
            viewModel.checkForUpdates()
            while viewModel.updateState == .checking { try? await Task.sleep(nanoseconds: 10_000_000) }
            return ["update_state": "\(viewModel.updateState)"]
        case "install_cleanup":
            // The Models tab's own download, into this instance's data directory.
            localModels.downloadCleanup {}
            await localModels.cleanupTask?.value
            guard localModels.cleanupInstalled else {
                throw CommandError(localModels.cleanupError ?? "The cleanup model wasn't installed")
            }
        case "time_hud_frames":
            guard case .idle = state else { throw CommandError("The HUD is in use") }
            return ["frame_us": hud.timeFrames(command["count"] as? Int ?? 200)]
        case "status":
            return status()
        case "quit":
            // Let the reply reach the runner first.
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { NSApp.terminate(nil) }
        default:
            throw CommandError("Unknown command \"\(name)\"")
        }
        return [:]
    }

    private var visibleWindow: NSWindow? {
        [onboardingWindow, mainWindow].compactMap { $0 }.first { $0.isVisible }
    }

    private func status() -> [String: Any] {
        let memory = TestProcessInfo.memoryKB()
        return [
            "pid": Int(getpid()),
            "rss_kb": memory.rss,
            "footprint_kb": memory.footprint,
            "threads": TestProcessInfo.threadCount(),
            "history_count": HistoryStore.list().count,
            "clipboard_text": NSPasteboard.yap.string(forType: .string) ?? NSNull(),
            "last_transcript": lastTranscript ?? NSNull(),
            "retry_available": failedSamples != nil,
            "hud_visible": hud.isVisible,
            "window": visibleWindow?.title ?? NSNull(),
            "onboarding_completed": AppPaths.defaults.bool(forKey: FirstLaunch.completedKey),
            "ax_trusted": ShortcutManager.hasAccessibilityPermission(prompt: false),
            "audio_source": TestAudio.wavPath != nil ? "injected_wav" : "microphone",
            "paste_mode": SimulatedPasteTarget.shared != nil ? "simulated_cmd_v" : "live_cmd_v",
            "speech_authorized": OfflineSpeechTranscriber.isAuthorized,
            "data_dir": AppPaths.dataDir().path,
            "faults": TestFaults.current.map(\.rawValue).sorted(),
        ]
    }

    /// Merges JSON keys over the current settings and applies them the way the Settings tab does.
    private func patchConfig(_ patch: [String: Any]) throws {
        let current = try JSONSerialization.jsonObject(with: JSONEncoder().encode(config)) as? [String: Any] ?? [:]
        let merged = current.merging(patch) { $1 }
        let updated = try JSONDecoder().decode(AppConfig.self, from: JSONSerialization.data(withJSONObject: merged))
        viewModel.updateConfig { $0 = updated }
    }

    private func openTestWindow(_ name: String) throws {
        if name == "onboarding" {
            openOnboardingWindow()
            return
        }
        guard let tab = MainTab.allCases.first(where: { $0.title.lowercased() == name }) else {
            throw CommandError("Unknown tab \"\(name)\"")
        }
        openMainWindow(tab: tab)
    }

    /// Decodes a scripted key and runs it through the live shortcut engine, skipping only the event tap.
    private func sendKey(_ command: [String: Any]) async throws -> Bool {
        let kinds: [String: ShortcutKeyEvent.Kind] = ["down": .keyDown, "up": .keyUp, "flags": .flagsChanged]
        guard let kind = kinds[command["kind"] as? String ?? ""], let keyCode = command["key_code"] as? Int else {
            throw CommandError("A key needs kind and key_code")
        }
        let modifiers = ModifierFlags(rawValue: UInt32(command["modifiers"] as? Int ?? 0))
        let swallowed = shortcutManager.process(ShortcutKeyEvent(
            kind: kind, keyCode: UInt16(keyCode), modifiers: modifiers,
            rawFlags: UInt64(command["raw_flags"] as? Int ?? 0),
            isRepeat: false, timestamp: CFAbsoluteTimeGetCurrent()
        ))
        // The engine reports events through a main-actor hop, like the event tap does.
        try? await Task.sleep(nanoseconds: 20_000_000)
        await waitWhileStarting()
        return swallowed
    }

    private func press(_ label: String) throws -> String {
        guard let window = visibleWindow else { throw CommandError("No window is open") }
        for element in TestAccessibilityTree.elements(titled: window.title) {
            let node = TestAccessibilityTree.describe(element)
            guard node["title"] == label || node["label"] == label || node["labeled_by"] == label,
                  AXUIElementPerformAction(element, kAXPressAction as CFString) == .success
            else { continue }
            return node["role"] ?? ""
        }
        throw CommandError("Nothing pressable is labeled \"\(label)\"")
    }

    private func historyEntry(_ command: [String: Any]) throws -> HistoryEntry {
        guard let entry = HistoryStore.list().first(where: { $0.id == command["id"] as? String }) else {
            throw CommandError("No such history entry")
        }
        return entry
    }

    /// Types into the History search model and returns what the list now shows.
    private func search(_ query: String) async throws -> [String: Any] {
        guard mainWindow?.isVisible == true else { throw CommandError("Open History first") }
        viewModel.searchQuery = query
        let results: [[String: Any]] = viewModel.historyItems.compactMap { item in
            guard case .entry(let entry, _, _) = item else { return nil }
            let ranges = viewModel.searchHighlights[entry.id] ?? []
            return [
                "id": entry.id, "text": entry.text,
                "highlights": ranges.map { [$0.lowerBound, $0.upperBound] },
            ]
        }
        return ["loaded": viewModel.entries.count, "results": results]
    }
}
