import AppKit
import AVFoundation
import QuartzCore
import YapCore
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

enum MainTab: Int, CaseIterable, Identifiable {
    case history = 0
    case models = 1
    case settings = 2
    case about = 3

    var id: Int { rawValue }

    var title: String {
        switch self {
        case .history: return "History"
        case .models: return "Models"
        case .settings: return "Settings"
        case .about: return "About"
        }
    }

    var icon: String {
        switch self {
        case .history: return "clock.arrow.circlepath"
        case .models: return "square.stack.3d.up"
        case .settings: return "gearshape"
        case .about: return "info.circle"
        }
    }

    var defaultContentSize: NSSize {
        switch self {
        case .history: return NSSize(width: 440, height: 500)
        case .models: return NSSize(width: 440, height: 600)
        case .settings: return NSSize(width: 440, height: 500)
        case .about: return NSSize(width: 440, height: 352)
        }
    }
}

enum ShortcutTarget: Equatable {
    case pushToTalk
    case handsFree
    case pasteLast
}

/// Flattened, pre-grouped row model for `HistoryView`'s virtualized `List`.
enum HistoryListItem: Identifiable, Equatable {
    case header(day: String)
    case entry(entry: HistoryEntry, showDivider: Bool, nextEntryID: String?)

    var id: String {
        switch self {
        case .header(let day): return "hdr:\(day)"
        case .entry(let entry, _, _): return entry.id
        }
    }
}

@MainActor
final class AppViewModel: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published var selectedTab: MainTab = .history {
        didSet {
            if oldValue != selectedTab {
                onTabChanged(selectedTab)
            }
        }
    }
    @Published var entries: [HistoryEntry] = [] {
        didSet {
            if oldValue != entries {
                rebuildHistoryItems()
            }
        }
    }
    @Published var searchQuery: String = "" {
        didSet {
            if oldValue != searchQuery {
                rebuildHistoryItems()
            }
        }
    }
    @Published private(set) var historyItems: [HistoryListItem] = []
    /// Matched character ranges per entry ID for the current fuzzy search (empty when not searching).
    @Published private(set) var searchHighlights: [String: [Range<Int>]] = [:]
    /// Per-entry text prepared once for fuzzy matching, so each keystroke only runs the alignment.
    private var searchCandidates: [String: FuzzySearch.Candidate] = [:]
    @Published var playingID: String?
    @Published var selectedID: String?
    @Published var copiedID: String?
    @Published var isWindowKey: Bool = true
    @Published var pendingDelete: HistoryEntry?
    @Published var dontAskAgain = false
    /// Downloaded model awaiting "Move to Trash" confirmation in the Models tab.
    @Published var pendingModelDelete: TranscriptionModelID?
    @Published var confirmCleanupDelete = false

    @Published var config: AppConfig
    @Published var inputDevices: [AudioInputDevice] = []
    @Published var hasAccessibility: Bool = ShortcutManager.hasAccessibilityPermission(prompt: false)
    @Published var hasMicrophone: Bool = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
    @Published var launchAtLogin: Bool = (SMAppService.mainApp.status == .enabled)
    @Published var recordingTarget: ShortcutTarget?
    @Published var recordingPreview: String?
    @Published var updateState: UpdateChecker.State = .idle
    @Published var onboardingTestText: String = ""

    private var player: AVAudioPlayer?
    private var permissionTimer: Timer?
    private var shortcutMonitor: Any?
    private var shortcutRecorder: ShortcutRecorder?
    private var lastHistoryMtime: Date?
    private var hasLoadedHistory = false
    private var historyLoadTask: Task<Void, Never>?
    private var pendingSavedEntries: [HistoryEntry] = []
    private var lastPermissionRefresh: ContinuousClock.Instant?
    private let onConfigChanged: (AppConfig) -> Void
    private let onShortcutCaptureChanged: (Bool) -> Void
    private let onTabChanged: (MainTab) -> Void
    let onRefreshDevices: () -> Void
    private let appIconProvider: () -> NSImage?
    var appIcon: NSImage? { appIconProvider() }
    let localModels: LocalModelManager

    init(
        config: AppConfig,
        appIconProvider: @escaping () -> NSImage? = { nil },
        localModels: LocalModelManager,
        onConfigChanged: @escaping (AppConfig) -> Void,
        onShortcutCaptureChanged: @escaping (Bool) -> Void,
        onTabChanged: @escaping (MainTab) -> Void = { _ in },
        onRefreshDevices: @escaping () -> Void = {}
    ) {
        self.config = config
        self.appIconProvider = appIconProvider
        self.localModels = localModels
        self.onConfigChanged = onConfigChanged
        self.onShortcutCaptureChanged = onShortcutCaptureChanged
        self.onTabChanged = onTabChanged
        self.onRefreshDevices = onRefreshDevices
        super.init()
    }

    func reloadHistory(force: Bool = false) {
        let dir = AppPaths.historyDir()
        let mtime = HistoryStore.directoryModificationDate(in: dir)
        // Opening the window asks twice (window + view appearing): an identical scan in flight counts.
        if !force, hasLoadedHistory || historyLoadTask != nil, lastHistoryMtime != nil, mtime == lastHistoryMtime {
            return
        }
        lastHistoryMtime = mtime
        historyLoadTask?.cancel()
        historyLoadTask = Task.detached(priority: .userInitiated) { [weak self] in
            var fresh = HistoryStore.list(in: dir)
            guard !Task.isCancelled else { return }
            await MainActor.run { [weak self] in
                // A cancelled scan must not repopulate the list after the window closed.
                guard let self, !Task.isCancelled else { return }
                self.historyLoadTask = nil
                self.hasLoadedHistory = true
                if !self.pendingSavedEntries.isEmpty {
                    let pending = self.pendingSavedEntries
                    self.pendingSavedEntries.removeAll(keepingCapacity: false)
                    for entry in pending {
                        Self.insertOrdered(entry, into: &fresh)
                    }
                    self.lastHistoryMtime = HistoryStore.directoryModificationDate(in: dir)
                }
                if self.entries != fresh {
                    self.entries = fresh
                }
                if let sel = self.selectedID, !self.entries.contains(where: { $0.id == sel }) {
                    self.selectedID = nil
                }
            }
        }
    }

    private static func insertOrdered(_ entry: HistoryEntry, into list: inout [HistoryEntry]) {
        guard !list.contains(where: { $0.id == entry.id }) else { return }
        let idx = list.firstIndex(where: { $0.id < entry.id }) ?? list.endIndex
        list.insert(entry, at: idx)
    }

    /// Inserts a freshly saved entry in descending `id` order without rescanning the history
    /// directory. Queues behind an in-flight scan, and does nothing while the History window is closed.
    func insertSavedEntry(_ entry: HistoryEntry) {
        if hasLoadedHistory {
            lastHistoryMtime = HistoryStore.directoryModificationDate()
            Self.insertOrdered(entry, into: &entries)
        } else if historyLoadTask != nil {
            pendingSavedEntries.append(entry)
        }
    }

    /// Drops loaded history arrays and search caches when the main window closes.
    func releaseHistoryCache() {
        historyLoadTask?.cancel()
        historyLoadTask = nil
        pendingSavedEntries.removeAll(keepingCapacity: false)
        player?.stop()
        player = nil
        playingID = nil
        hasLoadedHistory = false
        lastHistoryMtime = nil
        searchCandidates.removeAll(keepingCapacity: false)
        if !entries.isEmpty {
            entries = []
        }
        selectedID = nil
    }

    /// Reads permission and login-item status (several milliseconds of system IPC) and refreshes the
    /// mic list. Opening or focusing a window asks repeatedly; `coalesced` calls reuse a result
    /// from the last quarter second.
    func refreshPermissions(coalesced: Bool = false) {
        let now = ContinuousClock.now
        if coalesced, let last = lastPermissionRefresh, now - last < .milliseconds(250) { return }
        lastPermissionRefresh = now
        let ax = ShortcutManager.hasAccessibilityPermission(prompt: false)
        let mic = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
        let login = (SMAppService.mainApp.status == .enabled)
        if hasAccessibility != ax { hasAccessibility = ax }
        if hasMicrophone != mic { hasMicrophone = mic }
        if launchAtLogin != login { launchAtLogin = login }
        onRefreshDevices()
        if hasMicrophone && hasAccessibility {
            stopPermissionTimer()
        }
    }

    /// Polls ONLY while Microphone or Accessibility permission is still missing, and stops
    /// automatically the instant both are granted. Never polls `SMAppService` or CoreAudio
    /// on a timer (those refresh on window focus / CoreAudio notifications).
    func startPermissionPolling() {
        refreshPermissions(coalesced: true)
        guard !hasMicrophone || !hasAccessibility else { return }
        guard permissionTimer == nil else { return }
        permissionTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                guard let self else { return }
                let ax = ShortcutManager.hasAccessibilityPermission(prompt: false)
                let mic = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
                if self.hasAccessibility != ax { self.hasAccessibility = ax }
                if self.hasMicrophone != mic { self.hasMicrophone = mic }
                if self.hasMicrophone && self.hasAccessibility {
                    self.stopPermissionTimer()
                }
            }
        }
    }

    private func stopPermissionTimer() {
        permissionTimer?.invalidate()
        permissionTimer = nil
    }

    func stopPermissionPolling() {
        stopPermissionTimer()
        stopShortcutRecording()
    }

    func updateConfig(_ mutate: (inout AppConfig) -> Void) {
        mutate(&config)
        try? ConfigStore.save(config)
        onConfigChanged(config)
    }

    // MARK: - Models

    /// Picks the model that transcribes dictation. A model that isn't downloaded yet starts
    /// downloading and is selected once it's ready.
    func selectModel(_ id: TranscriptionModelID) {
        switch localModels.status(of: id) {
        case .downloaded:
            if id == .appleSpeech {
                Task { _ = await OfflineSpeechTranscriber.ensureAuthorization() }
            }
            updateConfig { $0.transcriptionModel = id }
        case .notDownloaded, .failed:
            downloadModel(id, selectWhenReady: true)
        case .downloading:
            break
        }
    }

    func downloadModel(_ id: TranscriptionModelID, selectWhenReady: Bool = false) {
        localModels.download(id) { [weak self] ok in
            guard ok, selectWhenReady else { return }
            self?.updateConfig { $0.transcriptionModel = id }
        }
    }

    func deleteModel(_ id: TranscriptionModelID) {
        localModels.delete(id)
        if config.transcriptionModel == id || config.fallbackModel == id {
            updateConfig {
                if $0.transcriptionModel == id { $0.transcriptionModel = .cloud }
                if $0.fallbackModel == id { $0.fallbackModel = .appleSpeech }
            }
        }
    }

    func showModelInFinder(_ id: TranscriptionModelID) {
        let dir = LocalModelManager.directory(for: id)
        if FileManager.default.fileExists(atPath: dir.path) {
            NSWorkspace.shared.activateFileViewerSelecting([dir])
        }
    }

    // MARK: - Updates

    func checkForUpdates() {
        guard updateState != .checking else { return }
        updateState = .checking
        Task { @MainActor [weak self] in
            let started = Date()
            let result = await UpdateChecker.checkForUpdates()
            let elapsed = Date().timeIntervalSince(started)
            if elapsed < 0.35 {
                try? await Task.sleep(nanoseconds: UInt64((0.35 - elapsed) * 1_000_000_000))
            }
            self?.updateState = result
        }
    }

    /// Startup check that stays quiet unless there's something to install: offline, failed, and
    /// up-to-date results leave `updateState` alone. A check the user started always wins.
    func checkForUpdatesSilently() async -> UpdateChecker.ReleaseInfo? {
        guard updateState == .idle else { return nil }
        let result = await UpdateChecker.checkForUpdates()
        guard updateState == .idle, case .available(let release) = result else { return nil }
        updateState = result
        return release
    }

    func installAvailableUpdate() {
        guard case .available(let release) = updateState else { return }
        updateState = .installing("Downloading v\(release.version)…")
        Task { @MainActor [weak self] in
            do {
                let launched = try await UpdateChecker.downloadAndInstall(release) { status in
                    self?.updateState = .installing(status)
                }
                if !launched {
                    self?.updateState = .available(release)
                }
            } catch {
                self?.updateState = .failed(error.localizedDescription)
            }
        }
    }

    // MARK: - Native SwiftUI Shortcut Recorder

    func toggleShortcutRecording(for target: ShortcutTarget) {
        if recordingTarget == target {
            stopShortcutRecording()
        } else {
            startShortcutRecording(for: target)
        }
    }

    func startShortcutRecording(for target: ShortcutTarget) {
        stopShortcutRecording()
        recordingTarget = target
        recordingPreview = nil
        let allowModifierOnly = (target == .pushToTalk || target == .handsFree)
        shortcutRecorder = ShortcutRecorder(allowModifierOnly: allowModifierOnly)
        onShortcutCaptureChanged(true)

        shortcutMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] event in
            guard let self, var recorder = self.shortcutRecorder else { return event }
            let mods = ShortcutManager.modifiers(from: event.modifierFlags)
            let rawFlags = UInt64(event.modifierFlags.rawValue)

            let action: ShortcutRecorder.Action
            switch event.type {
            case .keyDown:
                action = recorder.handleKeyDown(keyCode: event.keyCode, modifiers: mods)
            case .flagsChanged:
                action = recorder.handleFlagsChanged(keyCode: event.keyCode, modifiers: mods, rawFlags: rawFlags)
            default:
                return event
            }
            self.shortcutRecorder = recorder
            self.recordingPreview = recorder.previewLabel

            switch action {
            case .none, .updated:
                return nil
            case .cancelled:
                self.stopShortcutRecording()
                return nil
            case .recorded(let binding):
                self.applyRecordedShortcut(binding, to: target)
                self.stopShortcutRecording()
                return nil
            }
        }
    }

    func stopShortcutRecording() {
        if let m = shortcutMonitor {
            NSEvent.removeMonitor(m)
            shortcutMonitor = nil
        }
        shortcutRecorder = nil
        recordingPreview = nil
        if recordingTarget != nil {
            recordingTarget = nil
            onShortcutCaptureChanged(false)
        }
    }

    private func applyRecordedShortcut(_ binding: ShortcutBinding, to target: ShortcutTarget) {
        switch target {
        case .pushToTalk:
            updateConfig { $0.pushToTalk = binding }
        case .handsFree:
            updateConfig { $0.handsFree = binding }
        case .pasteLast:
            updateConfig { $0.pasteLast = binding }
        }
    }

    // MARK: - System & History Actions

    func toggleLaunchAtLogin(_ enabled: Bool) {
        do {
            if enabled {
                try SMAppService.mainApp.register()
            } else {
                try SMAppService.mainApp.unregister()
            }
            launchAtLogin = (SMAppService.mainApp.status == .enabled)
        } catch {
            fputs("yap: couldn't update launch at login: \(error)\n", stderr)
            launchAtLogin = (SMAppService.mainApp.status == .enabled)
        }
    }

    func copyWithFeedback(_ entry: HistoryEntry) {
        let pb = NSPasteboard.yap
        pb.clearContents()
        pb.setString(entry.text, forType: .string)
        copiedID = entry.id
        Task {
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            if copiedID == entry.id { copiedID = nil }
        }
    }

    func requestDelete(_ entry: HistoryEntry) {
        if config.confirmDelete {
            dontAskAgain = false
            pendingDelete = entry
        } else {
            delete(entry)
        }
    }

    func confirmPendingDelete() {
        guard let entry = pendingDelete else { return }
        if dontAskAgain {
            updateConfig { $0.confirmDelete = false }
        }
        delete(entry)
        pendingDelete = nil
    }

    func togglePlay(_ entry: HistoryEntry) {
        let wasSame = (playingID == entry.id)
        player?.stop()
        player = nil
        playingID = nil
        if wasSame { return }

        guard FileManager.default.fileExists(atPath: entry.audioURL.path) else { return }
        do {
            let p = try AVAudioPlayer(contentsOf: entry.audioURL)
            p.delegate = self
            p.play()
            player = p
            playingID = entry.id
        } catch {
            fputs("yap: couldn't play recording: \(error)\n", stderr)
        }
    }

    nonisolated func audioPlayerDidFinishPlaying(_ player: AVAudioPlayer, successfully flag: Bool) {
        Task { @MainActor [weak self] in
            self?.player = nil
            self?.playingID = nil
        }
    }

    func showInFinder(_ entry: HistoryEntry) {
        if FileManager.default.fileExists(atPath: entry.audioURL.path) {
            NSWorkspace.shared.activateFileViewerSelecting([entry.audioURL])
        } else {
            NSWorkspace.shared.open(AppPaths.historyDir())
        }
    }

    func saveAudio(_ entry: HistoryEntry) {
        guard FileManager.default.fileExists(atPath: entry.audioURL.path) else { return }
        let ext = entry.audioURL.pathExtension.lowercased()
        let isM4A = (ext == "m4a")
        let panel = NSSavePanel()
        panel.title = "Save Recording"
        panel.allowedContentTypes = [isM4A ? .mpeg4Audio : .wav]
        panel.nameFieldStringValue = "Yap \(entry.id).\(isM4A ? "m4a" : "wav")"
        panel.directoryURL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
        if panel.runModal() == .OK, let dest = panel.url {
            try? Self.exportAudio(entry, to: dest)
        }
    }

    static func exportAudio(_ entry: HistoryEntry, to dest: URL) throws {
        try? FileManager.default.removeItem(at: dest)
        try FileManager.default.copyItem(at: entry.audioURL, to: dest)
    }

    func delete(_ entry: HistoryEntry) {
        if playingID == entry.id {
            player?.stop()
            player = nil
            playingID = nil
        }
        try? HistoryStore.delete(id: entry.id)
        lastHistoryMtime = HistoryStore.directoryModificationDate()
        searchCandidates.removeValue(forKey: entry.id)
        entries.removeAll { $0.id == entry.id }
        if selectedID == entry.id {
            selectedID = nil
        }
    }

    private func rebuildHistoryItems() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let filtered: [HistoryEntry]
        var highlights: [String: [Range<Int>]] = [:]
        if q.isEmpty {
            filtered = entries
        } else {
            let prepared = FuzzySearch.prepare(q)
            // Times are always `HH:MM`, so only digit-and-colon queries can match one.
            let mayMatchTime = q.utf8.allSatisfy { ($0 >= 0x30 && $0 <= 0x39) || $0 == 0x3A }
            filtered = entries.filter { entry in
                let candidate = searchCandidates[entry.id] ?? {
                    let c = FuzzySearch.Candidate(entry.text)
                    searchCandidates[entry.id] = c
                    return c
                }()
                if let match = FuzzySearch.match(prepared: prepared, in: candidate) {
                    highlights[entry.id] = match.ranges
                    return true
                }
                return mayMatchTime && entry.timeString.contains(q)
            }
            // Every live entry has a candidate by now, so any surplus belongs to removed entries.
            if searchCandidates.count > entries.count {
                let liveIDs = Set(entries.lazy.map(\.id))
                searchCandidates = searchCandidates.filter { liveIDs.contains($0.key) }
            }
        }
        if searchHighlights != highlights {
            searchHighlights = highlights
        }

        let groups = HistoryEntry.groupByDay(filtered)
        var flat: [HistoryListItem] = []
        flat.reserveCapacity(filtered.count + groups.count)
        for group in groups {
            flat.append(.header(day: group.day))
            let count = group.items.count
            for idx in 0..<count {
                let nextID = (idx + 1 < count) ? group.items[idx + 1].id : nil
                flat.append(.entry(entry: group.items[idx], showDivider: idx + 1 < count, nextEntryID: nextID))
            }
        }
        historyItems = flat
    }
}

/// Native AppKit `NSTabViewController` with `.toolbar` style so macOS renders the
/// classic Preferences top icon-tab bar (History · Settings · About) with smooth
/// crossfade + top-anchored animated window resize between tabs (matching Safari / Maccy).
@MainActor
final class MainTabViewController: NSTabViewController {
    private let vm: AppViewModel
    private var activeTab: MainTab
    private var historyContentSize = MainTab.history.defaultContentSize
    private var hasCompletedInitialLayout = false
    /// The tab the window was opened for. Loading the tab view auto-selects index 0, which
    /// `tabView(_:didSelect:)` writes back to `vm.selectedTab`, so restore this once it has loaded.
    private var requestedInitialTab: MainTab?

    init(vm: AppViewModel) {
        self.vm = vm
        self.activeTab = vm.selectedTab
        self.requestedInitialTab = vm.selectedTab
        super.init(nibName: nil, bundle: nil)
        self.tabStyle = .toolbar
        self.transitionOptions = []

        let historyHC = NSHostingController(rootView: HistoryView(vm: vm))
        historyHC.sizingOptions = []
        historyHC.title = MainTab.history.title
        let historyItem = NSTabViewItem(viewController: historyHC)
        historyItem.label = MainTab.history.title
        historyItem.image = NSImage(systemSymbolName: MainTab.history.icon, accessibilityDescription: MainTab.history.title)

        let modelsHC = NSHostingController(rootView: ModelsView(vm: vm, models: vm.localModels))
        modelsHC.sizingOptions = []
        modelsHC.title = MainTab.models.title
        let modelsItem = NSTabViewItem(viewController: modelsHC)
        modelsItem.label = MainTab.models.title
        modelsItem.image = NSImage(systemSymbolName: MainTab.models.icon, accessibilityDescription: MainTab.models.title)

        let settingsHC = NSHostingController(rootView: SettingsView(vm: vm))
        settingsHC.sizingOptions = []
        settingsHC.title = MainTab.settings.title
        let settingsItem = NSTabViewItem(viewController: settingsHC)
        settingsItem.label = MainTab.settings.title
        settingsItem.image = NSImage(systemSymbolName: MainTab.settings.icon, accessibilityDescription: MainTab.settings.title)

        let aboutHC = NSHostingController(rootView: AboutView(vm: vm))
        aboutHC.sizingOptions = []
        aboutHC.title = MainTab.about.title
        let aboutItem = NSTabViewItem(viewController: aboutHC)
        aboutItem.label = MainTab.about.title
        aboutItem.image = NSImage(systemSymbolName: MainTab.about.icon, accessibilityDescription: MainTab.about.title)

        addTabViewItem(historyItem)
        addTabViewItem(modelsItem)
        addTabViewItem(settingsItem)
        addTabViewItem(aboutItem)
        self.title = vm.selectedTab.title
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        restoreRequestedInitialTab()
    }

    private func restoreRequestedInitialTab() {
        guard let tab = requestedInitialTab else { return }
        if selectedTabViewItemIndex != tab.rawValue {
            selectedTabViewItemIndex = tab.rawValue
        }
        if vm.selectedTab != tab {
            vm.selectedTab = tab
        }
    }

    override func viewDidAppear() {
        super.viewDidAppear()
        restoreRequestedInitialTab()
        requestedInitialTab = nil
        title = vm.selectedTab.title
        view.window?.title = vm.selectedTab.title
        if !hasCompletedInitialLayout {
            resizeWindow(for: vm.selectedTab, animated: false)
            hasCompletedInitialLayout = true
        }
    }

    func select(_ tab: MainTab) {
        title = tab.title
        if selectedTabViewItemIndex != tab.rawValue {
            selectedTabViewItemIndex = tab.rawValue
        } else {
            resizeWindow(for: tab, animated: hasCompletedInitialLayout)
        }
        view.window?.title = tab.title
    }

    private func targetContentSize(for tab: MainTab) -> NSSize {
        switch tab {
        case .history: return historyContentSize
        case .models, .settings, .about: return tab.defaultContentSize
        }
    }

    private func resizeWindow(for tab: MainTab, animated: Bool) {
        guard let window = view.window else { return }
        let contentSize = targetContentSize(for: tab)
        let newFrameSize = window.frameRect(forContentRect: NSRect(origin: .zero, size: contentSize)).size
        let oldFrame = window.frame
        var newOrigin = NSPoint(
            x: round(oldFrame.midX - newFrameSize.width / 2),
            y: round(oldFrame.maxY - newFrameSize.height)
        )
        // Keep window within visible screen bounds when expanding.
        if let visible = window.screen?.visibleFrame {
            newOrigin.x = max(visible.minX, min(newOrigin.x, visible.maxX - newFrameSize.width))
            if newOrigin.y < visible.minY {
                newOrigin.y = visible.minY
            }
        }
        let targetFrame = NSRect(origin: newOrigin, size: newFrameSize)
        if animated {
            NSAnimationContext.runAnimationGroup { ctx in
                ctx.duration = 0.18
                ctx.timingFunction = CAMediaTimingFunction(name: .easeInEaseOut)
                ctx.allowsImplicitAnimation = true
                window.animator().setFrame(targetFrame, display: true)
            }
        } else {
            window.setFrame(targetFrame, display: true, animate: false)
        }
    }

    override func tabView(_ tabView: NSTabView, willSelect tabViewItem: NSTabViewItem?) {
        // Remember user-resized History dimensions only when leaving History for another tab.
        let nextTab = tabViewItem
            .flatMap { tabViewItems.firstIndex(of: $0) }
            .flatMap { MainTab(rawValue: $0) }
        if hasCompletedInitialLayout,
           activeTab == .history,
           let nextTab, nextTab != .history,
           let window = view.window {
            let current = window.contentRect(forFrameRect: window.frame).size
            if current.width >= 420 && current.height >= 280 {
                historyContentSize = current
            }
        }
        super.tabView(tabView, willSelect: tabViewItem)
    }

    override func tabView(_ tabView: NSTabView, didSelect tabViewItem: NSTabViewItem?) {
        super.tabView(tabView, didSelect: tabViewItem)
        guard let tabViewItem,
              let idx = tabViewItems.firstIndex(of: tabViewItem),
              let tab = MainTab(rawValue: idx)
        else { return }
        // Ignore AppKit's automatic selection of the first tab while the window is loading.
        if let requested = requestedInitialTab, tab != requested { return }
        activeTab = tab
        title = tab.title
        if vm.selectedTab != tab {
            vm.selectedTab = tab
        }
        view.window?.title = tab.title
        DispatchQueue.main.async { [weak self] in
            self?.view.window?.title = tab.title
        }
        resizeWindow(for: tab, animated: hasCompletedInitialLayout)
    }
}

// MARK: - History View (with instant search)

private struct HistoryView: View {
    @ObservedObject var vm: AppViewModel

    var body: some View {
        VStack(spacing: 0) {
            if !vm.entries.isEmpty {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass")
                        .foregroundStyle(.secondary)
                    TextField("Search transcriptions…", text: $vm.searchQuery)
                        .textFieldStyle(.plain)
                    if !vm.searchQuery.isEmpty {
                        Button {
                            vm.searchQuery = ""
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .foregroundStyle(.secondary)
                        }
                        .buttonStyle(.borderless)
                        .help("Clear search")
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 7)
                .background(.quaternary.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                .padding(.horizontal, 16)
                .padding(.top, 10)
                .padding(.bottom, 8)

                Divider()
            }

            ZStack {
                if vm.entries.isEmpty {
                    let hint = vm.config.pushToTalk?.displayString ?? vm.config.handsFree?.displayString ?? "your shortcut"
                    ContentUnavailableView(
                        "No transcriptions yet",
                        systemImage: "clock.arrow.circlepath",
                        description: Text("Hold or press \(hint) and speak. What you say shows up here, with its recording.")
                    )
                } else {
                    HistoryTableView(
                        items: vm.historyItems,
                        selectedID: vm.selectedID,
                        isWindowKey: vm.isWindowKey,
                        playingID: vm.playingID,
                        copiedID: vm.copiedID,
                        highlights: vm.searchHighlights,
                        onSelect: { vm.selectedID = $0 },
                        onCopy: { vm.copyWithFeedback($0) },
                        onPlay: { vm.togglePlay($0) },
                        onSave: { vm.saveAudio($0) },
                        onShowInFinder: { vm.showInFinder($0) },
                        onDelete: { vm.requestDelete($0) }
                    )
                    .opacity(vm.historyItems.isEmpty ? 0 : 1)

                    if vm.historyItems.isEmpty {
                        ContentUnavailableView.search(text: vm.searchQuery)
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .navigationTitle(MainTab.history.title)
        .onAppear { vm.reloadHistory() }
        .sheet(item: $vm.pendingDelete) { _ in
            VStack(alignment: .leading, spacing: 14) {
                Text("Delete Transcription?")
                    .font(.headline)
                Text("Its text and recording will be deleted for good.")
                    .foregroundStyle(.secondary)
                Toggle("Don't ask again", isOn: $vm.dontAskAgain)
                HStack {
                    Spacer()
                    Button("Cancel", role: .cancel) {
                        vm.pendingDelete = nil
                    }
                    .keyboardShortcut(.cancelAction)
                    Button("Delete", role: .destructive) {
                        vm.confirmPendingDelete()
                    }
                    .keyboardShortcut(.defaultAction)
                }
            }
            .padding(20)
            .frame(width: 340)
        }
    }
}

@MainActor
private final class RowHoverState: ObservableObject {
    @Published var isHovered = false
}

// MARK: - Settings View

private struct SettingsView: View {
    @ObservedObject var vm: AppViewModel

    private var selectedMicBinding: Binding<String> {
        Binding(
            get: { vm.config.selectedMicUID ?? "__auto__" },
            set: { value in
                vm.updateConfig { $0.selectedMicUID = (value == "__auto__") ? nil : value }
            }
        )
    }

    private var needsPermissions: Bool {
        !vm.hasMicrophone || !vm.hasAccessibility
    }

    @ViewBuilder
    private var microphonePermissionRow: some View {
        LabeledContent("Microphone access") {
            if vm.hasMicrophone {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark.circle.fill")
                    Text("Granted")
                }
                .foregroundStyle(.green)
            } else {
                Button("Grant Access…") {
                    Task {
                        let status = AVCaptureDevice.authorizationStatus(for: .audio)
                        if status == .notDetermined {
                            _ = await AudioRecorder.checkPermission()
                            vm.refreshPermissions()
                            NSApp.activate(ignoringOtherApps: true)
                            NSApp.windows.first(where: { $0.isVisible && !($0 is NSPanel) })?.makeKeyAndOrderFront(nil)
                        } else if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
                            NSWorkspace.shared.open(url)
                        }
                    }
                }
                .buttonBorderShape(.capsule)
            }
        }
    }

    @ViewBuilder
    private var accessibilityPermissionRow: some View {
        LabeledContent("Accessibility (Shortcuts & Paste)") {
            if vm.hasAccessibility {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark.circle.fill")
                    Text("Granted")
                }
                .foregroundStyle(.green)
            } else {
                Button("Grant Access…") {
                    ShortcutManager.requestAccessibilityAccess()
                }
                .buttonBorderShape(.capsule)
            }
        }
    }

    var body: some View {
        Form {
            if needsPermissions {
                Section {
                    microphonePermissionRow
                    accessibilityPermissionRow
                } header: {
                    Text("Permissions Required")
                } footer: {
                    Text("Yap needs Microphone access to hear you and Accessibility access to listen for global shortcuts and paste text. Status updates automatically once granted.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }

            Section {
                LabeledContent("Push to talk (hold)") {
                    ShortcutRecorderPill(
                        label: vm.config.pushToTalk?.displayString ?? "Not set",
                        isUnset: vm.config.pushToTalk == nil,
                        isRecording: vm.recordingTarget == .pushToTalk,
                        recordingLabel: vm.recordingPreview,
                        onToggleRecord: { vm.toggleShortcutRecording(for: .pushToTalk) },
                        onReset: vm.config.pushToTalk != .defaultPushToTalk ? {
                            vm.stopShortcutRecording()
                            vm.updateConfig { $0.pushToTalk = .defaultPushToTalk }
                        } : nil,
                        resetHelp: "Reset to default (\(ShortcutBinding.defaultPushToTalk.displayString))"
                    )
                    .contextMenu {
                        if vm.config.pushToTalk != .defaultPushToTalk {
                            Button("Reset to Default (\(ShortcutBinding.defaultPushToTalk.displayString))") {
                                vm.updateConfig { $0.pushToTalk = .defaultPushToTalk }
                            }
                        }
                        if vm.config.pushToTalk != nil {
                            Button("Disable") {
                                vm.updateConfig { $0.pushToTalk = nil }
                            }
                        }
                    }
                }

                LabeledContent("Hands-free (toggle)") {
                    ShortcutRecorderPill(
                        label: vm.config.handsFree?.displayString ?? "Not set",
                        isUnset: vm.config.handsFree == nil,
                        isRecording: vm.recordingTarget == .handsFree,
                        recordingLabel: vm.recordingPreview,
                        onToggleRecord: { vm.toggleShortcutRecording(for: .handsFree) },
                        onReset: vm.config.handsFree != .defaultHandsFree ? {
                            vm.stopShortcutRecording()
                            vm.updateConfig { $0.handsFree = .defaultHandsFree }
                        } : nil,
                        resetHelp: "Reset to default (\(ShortcutBinding.defaultHandsFree.displayString))"
                    )
                    .contextMenu {
                        if vm.config.handsFree != .defaultHandsFree {
                            Button("Reset to Default (\(ShortcutBinding.defaultHandsFree.displayString))") {
                                vm.updateConfig { $0.handsFree = .defaultHandsFree }
                            }
                        }
                        if vm.config.handsFree != nil {
                            Button("Disable") {
                                vm.updateConfig { $0.handsFree = nil }
                            }
                        }
                    }
                }

                LabeledContent("Paste last transcription") {
                    ShortcutRecorderPill(
                        label: vm.config.pasteLast.displayString,
                        isUnset: false,
                        isRecording: vm.recordingTarget == .pasteLast,
                        recordingLabel: vm.recordingPreview,
                        onToggleRecord: { vm.toggleShortcutRecording(for: .pasteLast) },
                        onReset: vm.config.pasteLast != .defaultPasteLast ? {
                            vm.stopShortcutRecording()
                            vm.updateConfig { $0.pasteLast = .defaultPasteLast }
                        } : nil,
                        resetHelp: "Reset to default (\(ShortcutBinding.defaultPasteLast.displayString))"
                    )
                    .contextMenu {
                        Button("Reset to Default (\(ShortcutBinding.defaultPasteLast.displayString))") {
                            vm.updateConfig { $0.pasteLast = .defaultPasteLast }
                        }
                    }
                }

                LabeledContent("Cancel or dismiss") {
                    Text("Esc (while HUD is showing)")
                        .foregroundStyle(.secondary)
                }
            } header: {
                Text("Dictation Shortcuts")
            } footer: {
                Text("Hold Push to talk to dictate, or press Hands-free to lock in and stop. If Hands-free extends Push to talk (like Fn → Fn+Space, or Fn+Space → +⌃), adding the extra key mid-hold locks into hands-free—press either shortcut again to finish.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }

            Section("Audio & Dictation") {
                LabeledContent("Microphone") {
                    HStack(spacing: 6) {
                        Picker("Microphone", selection: selectedMicBinding) {
                            Text("System Default (Auto)").tag("__auto__")
                            if !vm.inputDevices.isEmpty {
                                Divider()
                                ForEach(vm.inputDevices) { dev in
                                    Text(dev.isDefault ? "\(dev.name) (Default)" : dev.name)
                                        .tag(dev.id)
                                }
                            }
                        }
                        .labelsHidden()

                        Button {
                            vm.onRefreshDevices()
                        } label: {
                            Image(systemName: "arrow.clockwise")
                                .font(.system(size: 12, weight: .medium))
                        }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .help("Refresh microphones")
                        .accessibilityLabel("Refresh microphones")
                    }
                }

                Toggle("Sound effects", isOn: Binding(
                    get: { vm.config.soundEffectsEnabled },
                    set: { val in vm.updateConfig { $0.soundEffectsEnabled = val } }
                ))

                Toggle("Mute audio while dictating", isOn: Binding(
                    get: { vm.config.muteMediaWhileDictating },
                    set: { val in vm.updateConfig { $0.muteMediaWhileDictating = val } }
                ))

                Toggle("Smart spacing & capitalization", isOn: Binding(
                    get: { vm.config.smartContextFormatting },
                    set: { val in vm.updateConfig { $0.smartContextFormatting = val } }
                ))
            }

            Section("History") {
                Toggle("Confirm before deleting", isOn: Binding(
                    get: { vm.config.confirmDelete },
                    set: { val in vm.updateConfig { $0.confirmDelete = val } }
                ))
                .accessibilityIdentifier("confirm-before-deleting")
            }

            Section {
                Toggle("Show in menu bar", isOn: Binding(
                    get: { vm.config.showMenuBarIcon },
                    set: { val in vm.updateConfig { $0.showMenuBarIcon = val } }
                ))

                Toggle("Start at login", isOn: Binding(
                    get: { vm.launchAtLogin },
                    set: { vm.toggleLaunchAtLogin($0) }
                ))

                if !needsPermissions {
                    microphonePermissionRow
                    accessibilityPermissionRow
                }
            } header: {
                Text("System")
            }
        }
        .formStyle(.grouped)
        .navigationTitle(MainTab.settings.title)
        .onAppear { vm.refreshPermissions() }
        .onDisappear { vm.stopShortcutRecording() }
    }
}

// MARK: - About View

private struct AboutView: View {
    @ObservedObject var vm: AppViewModel

    var body: some View {
        VStack(spacing: 20) {
            Spacer(minLength: 12)

            VStack(spacing: 10) {
                if let icon = vm.appIcon {
                    Image(nsImage: icon)
                        .resizable()
                        .interpolation(.high)
                        .aspectRatio(contentMode: .fit)
                        .frame(width: 78, height: 78)
                        .shadow(color: .black.opacity(0.28), radius: 10, y: 4)
                } else {
                    Image(systemName: "waveform")
                        .font(.system(size: 40, weight: .medium))
                        .frame(width: 76, height: 76)
                }

                Text("Yap")
                    .font(.system(size: 22, weight: .semibold))

                Text("Version \(UpdateChecker.currentVersion)")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)

                Text("Lightweight native voice dictation for macOS.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .padding(.top, 2)
            }

            // A hidden copy of the prominent button reserves its exact height so switching
            // between button, spinner, and status text never shifts the rows below.
            ZStack {
                Button("Check for Updates") {}
                    .buttonStyle(.borderedProminent)
                    .buttonBorderShape(.capsule)
                    .hidden()
                    .accessibilityHidden(true)
                updateControls
            }
            .padding(.top, 4)

            HStack(spacing: 12) {
                Button("Website") {
                    if let url = URL(string: "https://yap.mohiwalla.com") {
                        NSWorkspace.shared.open(url)
                    }
                }
                .buttonBorderShape(.capsule)

                Button("GitHub") {
                    if let url = URL(string: "https://github.com/getyap/yap") {
                        NSWorkspace.shared.open(url)
                    }
                }
                .buttonBorderShape(.capsule)

                Button("Releases") {
                    if let url = URL(string: "https://github.com/getyap/yap/releases") {
                        NSWorkspace.shared.open(url)
                    }
                }
                .buttonBorderShape(.capsule)
            }

            Spacer(minLength: 12)

            VStack(spacing: 4) {
                SubtleLicenseLink()
            }
            .padding(.bottom, 16)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .padding(.horizontal, 28)
        .navigationTitle(MainTab.about.title)
    }

    @ViewBuilder
    private var updateControls: some View {
        switch vm.updateState {
        case .idle:
            Button("Check for Updates") {
                vm.checkForUpdates()
            }
            .buttonStyle(.borderedProminent)
            .buttonBorderShape(.capsule)
        case .checking:
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Checking for updates…").foregroundStyle(.secondary)
            }
        case .upToDate:
            HStack(spacing: 8) {
                HStack(spacing: 5) {
                    Image(systemName: "checkmark.circle.fill")
                    Text("You're up to date")
                }
                .foregroundStyle(.green)
                Button {
                    vm.checkForUpdates()
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .font(.system(size: 12, weight: .medium))
                }
                .buttonStyle(.borderless)
                .foregroundStyle(.secondary)
                .help("Recheck for updates")
                .accessibilityLabel("Recheck for updates")
            }
        case .available(let release):
            Button("Update to v\(release.version)") {
                vm.installAvailableUpdate()
            }
            .buttonStyle(.borderedProminent)
            .buttonBorderShape(.capsule)
        case .installing(let msg):
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(msg).foregroundStyle(.secondary)
            }
        case .failed(let msg):
            VStack(spacing: 8) {
                Text(msg)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                Button("Retry Update Check") { vm.checkForUpdates() }
                    .buttonBorderShape(.capsule)
            }
        }
    }
}

private struct SubtlePressStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .opacity(configuration.isPressed ? 0.55 : 1.0)
    }
}

private struct SubtleLicenseLink: View {
    @StateObject private var hoverState = RowHoverState()

    var body: some View {
        Button {
            if let url = URL(string: "https://github.com/getyap/yap/blob/main/LICENSE") {
                NSWorkspace.shared.open(url)
            }
        } label: {
            Text("MIT License")
                .font(.footnote)
                .underline(hoverState.isHovered)
                .foregroundStyle(hoverState.isHovered ? AnyShapeStyle(.secondary) : AnyShapeStyle(.tertiary))
        }
        .buttonStyle(SubtlePressStyle())
        .onHover { hovering in
            if hoverState.isHovered != hovering {
                hoverState.isHovered = hovering
                if hovering {
                    NSCursor.pointingHand.push()
                } else {
                    NSCursor.pop()
                }
            }
        }
        .onDisappear {
            if hoverState.isHovered {
                hoverState.isHovered = false
                NSCursor.pop()
            }
        }
        .help("View MIT License on GitHub")
    }
}

/// Recessed macOS capsule shortcut recorder modeled after Maccy's `KeyboardShortcuts.Recorder`:
/// whole capsule acts as one non-selectable button with an inline trailing reset/cancel button.
private struct ShortcutRecorderPill: View {
    let label: String
    var isUnset: Bool = false
    let isRecording: Bool
    var recordingLabel: String? = nil
    let onToggleRecord: () -> Void
    let onReset: (() -> Void)?
    var resetHelp: String = "Reset to default"

    var body: some View {
        Button(action: onToggleRecord) {
            Text(isRecording ? (recordingLabel ?? "Press keys…") : label)
                .font(.system(size: 12.5, weight: .regular))
                .foregroundStyle((isRecording || isUnset) ? Color.secondary : Color.primary)
                .lineLimit(1)
                .padding(.horizontal, 22)
                .frame(width: 140, height: 24)
                .background(
                    Capsule(style: .continuous)
                        .fill(Color(nsColor: .textBackgroundColor).opacity(0.65))
                )
                .overlay(
                    Capsule(style: .continuous)
                        .strokeBorder(
                            isRecording ? Color.accentColor : Color.primary.opacity(0.14),
                            lineWidth: isRecording ? 1.75 : 1
                        )
                )
                .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .textSelection(.disabled)
        .shadow(color: isRecording ? Color.accentColor.opacity(0.35) : .clear, radius: 3)
        .overlay(alignment: .trailing) {
            if isRecording {
                Button(action: onToggleRecord) {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                        .frame(width: 22, height: 22)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .padding(.trailing, 1)
                .help("Cancel")
            } else if let onReset {
                Button(action: onReset) {
                    Image(systemName: "xmark.circle.fill")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                        .frame(width: 22, height: 22)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .padding(.trailing, 1)
                .help(resetHelp)
            }
        }
    }
}
