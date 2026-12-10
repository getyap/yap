import AppKit
import AVFoundation
import QuartzCore
import YapCore
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

enum MainTab: Int, CaseIterable, Identifiable {
    case history = 0
    case settings = 1
    case about = 2

    var id: Int { rawValue }

    var title: String {
        switch self {
        case .history: return "History"
        case .settings: return "Settings"
        case .about: return "About"
        }
    }

    var icon: String {
        switch self {
        case .history: return "clock.arrow.circlepath"
        case .settings: return "gearshape"
        case .about: return "info.circle"
        }
    }

    var defaultContentSize: NSSize {
        switch self {
        case .history: return NSSize(width: 440, height: 500)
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
    @Published private(set) var filteredEntries: [HistoryEntry] = []
    @Published private(set) var historyItems: [HistoryListItem] = []
    @Published var playingID: String?
    @Published var selectedID: String?
    @Published var copiedID: String?
    @Published var isWindowKey: Bool = true
    @Published var pendingDelete: HistoryEntry?
    @Published var dontAskAgain = false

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
    private let onConfigChanged: (AppConfig) -> Void
    private let onShortcutCaptureChanged: (Bool) -> Void
    private let onTabChanged: (MainTab) -> Void
    private let onRefreshDevices: () -> Void
    let appIcon: NSImage?

    init(
        config: AppConfig,
        appIcon: NSImage? = nil,
        onConfigChanged: @escaping (AppConfig) -> Void,
        onShortcutCaptureChanged: @escaping (Bool) -> Void,
        onTabChanged: @escaping (MainTab) -> Void = { _ in },
        onRefreshDevices: @escaping () -> Void = {}
    ) {
        self.config = config
        self.appIcon = appIcon
        self.onConfigChanged = onConfigChanged
        self.onShortcutCaptureChanged = onShortcutCaptureChanged
        self.onTabChanged = onTabChanged
        self.onRefreshDevices = onRefreshDevices
        super.init()
        reloadHistory()
    }

    func reloadHistory() {
        let fresh = HistoryStore.list()
        if entries != fresh {
            entries = fresh
        }
        if let sel = selectedID, !entries.contains(where: { $0.id == sel }) {
            selectedID = nil
        }
    }

    func refreshPermissions() {
        let ax = ShortcutManager.hasAccessibilityPermission(prompt: false)
        let mic = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
        let login = (SMAppService.mainApp.status == .enabled)
        if hasAccessibility != ax { hasAccessibility = ax }
        if hasMicrophone != mic { hasMicrophone = mic }
        if launchAtLogin != login { launchAtLogin = login }
        onRefreshDevices()
    }

    func startPermissionPolling() {
        refreshPermissions()
        guard permissionTimer == nil else { return }
        permissionTimer = Timer.scheduledTimer(withTimeInterval: 1.0, repeats: true) { [weak self] _ in
            Task { @MainActor [weak self] in
                self?.refreshPermissions()
            }
        }
    }

    func stopPermissionPolling() {
        permissionTimer?.invalidate()
        permissionTimer = nil
        stopShortcutRecording()
    }

    func updateConfig(_ mutate: (inout AppConfig) -> Void) {
        mutate(&config)
        try? ConfigStore.save(config)
        onConfigChanged(config)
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
        let pb = NSPasteboard.general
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
        let panel = NSSavePanel()
        panel.title = "Save Recording"
        panel.allowedContentTypes = [.wav]
        panel.nameFieldStringValue = "Yap \(entry.id).wav"
        panel.directoryURL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
        if panel.runModal() == .OK, let dest = panel.url {
            try? FileManager.default.removeItem(at: dest)
            try? FileManager.default.copyItem(at: entry.audioURL, to: dest)
        }
    }

    func delete(_ entry: HistoryEntry) {
        if playingID == entry.id {
            player?.stop()
            player = nil
            playingID = nil
        }
        try? HistoryStore.delete(id: entry.id)
        reloadHistory()
    }

    private func rebuildHistoryItems() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let filtered: [HistoryEntry]
        if q.isEmpty {
            filtered = entries
        } else {
            filtered = entries.filter { entry in
                entry.text.localizedCaseInsensitiveContains(q)
                    || entry.timeString.localizedCaseInsensitiveContains(q)
            }
        }
        filteredEntries = filtered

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

    init(vm: AppViewModel) {
        self.vm = vm
        self.activeTab = vm.selectedTab
        super.init(nibName: nil, bundle: nil)
        self.tabStyle = .toolbar
        self.transitionOptions = []

        let historyHC = NSHostingController(rootView: HistoryView(vm: vm))
        historyHC.sizingOptions = []
        historyHC.title = MainTab.history.title
        let historyItem = NSTabViewItem(viewController: historyHC)
        historyItem.label = MainTab.history.title
        historyItem.image = NSImage(systemSymbolName: MainTab.history.icon, accessibilityDescription: MainTab.history.title)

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
        selectedTabViewItemIndex = vm.selectedTab.rawValue
    }

    override func viewDidAppear() {
        super.viewDidAppear()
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
        case .settings, .about: return tab.defaultContentSize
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

    private var selectedEntry: HistoryEntry? {
        guard let id = vm.selectedID else { return nil }
        return vm.filteredEntries.first { $0.id == id }
    }

    private func moveSelection(by delta: Int) {
        let items = vm.filteredEntries
        guard !items.isEmpty else { return }
        if let id = vm.selectedID, let idx = items.firstIndex(where: { $0.id == id }) {
            let next = max(0, min(items.count - 1, idx + delta))
            vm.selectedID = items[next].id
        } else {
            vm.selectedID = delta >= 0 ? items.first?.id : items.last?.id
        }
    }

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

            Group {
                if vm.entries.isEmpty {
                    let hint = vm.config.pushToTalk?.displayString ?? vm.config.handsFree?.displayString ?? "your shortcut"
                    ContentUnavailableView(
                        "No transcriptions yet",
                        systemImage: "clock.arrow.circlepath",
                        description: Text("Hold or press \(hint) and speak. What you say shows up here, with its recording.")
                    )
                } else if vm.historyItems.isEmpty {
                    ContentUnavailableView.search(text: vm.searchQuery)
                } else {
                    ScrollViewReader { proxy in
                        List(vm.historyItems) { item in
                            switch item {
                            case .header(let day):
                                Text(day)
                                    .font(.system(size: 12, weight: .semibold))
                                    .foregroundStyle(.secondary)
                                    .padding(.horizontal, 18)
                                    .padding(.top, 14)
                                    .padding(.bottom, 6)
                                    .listRowInsets(EdgeInsets())
                                    .listRowSeparator(.hidden)
                                    .listRowBackground(Color.clear)

                            case .entry(let entry, let showDivider, let nextEntryID):
                                let isRowSelected = (vm.selectedID == entry.id)
                                let nextIsSelected = (nextEntryID != nil && vm.selectedID == nextEntryID)
                                VStack(spacing: 0) {
                                    HistoryRowView(
                                        entry: entry,
                                        isSelected: isRowSelected,
                                        isWindowKey: vm.isWindowKey,
                                        isPlaying: vm.playingID == entry.id,
                                        isCopied: vm.copiedID == entry.id,
                                        onSelect: { vm.selectedID = entry.id },
                                        onCopy: { vm.copyWithFeedback(entry) },
                                        onPlay: { vm.togglePlay(entry) },
                                        onSave: { vm.saveAudio(entry) },
                                        onShowInFinder: { vm.showInFinder(entry) },
                                        onDelete: { vm.requestDelete(entry) }
                                    )
                                    .equatable()

                                    if showDivider {
                                        Divider()
                                            .padding(.horizontal, 18)
                                            .opacity((isRowSelected || nextIsSelected) ? 0 : 0.45)
                                    }
                                }
                                .id(entry.id)
                                .listRowInsets(EdgeInsets())
                                .listRowSeparator(.hidden)
                                .listRowBackground(Color.clear)
                            }
                        }
                        .listStyle(.plain)
                        .scrollContentBackground(.hidden)
                        .scrollIndicators(.automatic)
                        .focusable()
                        .focusEffectDisabled()
                        .onChange(of: vm.selectedID) { _, newID in
                            if let newID {
                                withAnimation(.easeOut(duration: 0.15)) {
                                    proxy.scrollTo(newID)
                                }
                            }
                        }
                        .onKeyPress(.upArrow) {
                            moveSelection(by: -1)
                            return .handled
                        }
                        .onKeyPress(.downArrow) {
                            moveSelection(by: 1)
                            return .handled
                        }
                        .onKeyPress(.space) {
                            guard let entry = selectedEntry else { return .ignored }
                            vm.togglePlay(entry)
                            return .handled
                        }
                        .onKeyPress(.return) {
                            guard let entry = selectedEntry else { return .ignored }
                            vm.showInFinder(entry)
                            return .handled
                        }
                        .onKeyPress(.delete) {
                            guard let entry = selectedEntry else { return .ignored }
                            vm.requestDelete(entry)
                            return .handled
                        }
                        .background {
                            Group {
                                Button("") {
                                    if let entry = selectedEntry { vm.copyWithFeedback(entry) }
                                }
                                .keyboardShortcut("c", modifiers: .command)
                                Button("") {
                                    if let entry = selectedEntry { vm.saveAudio(entry) }
                                }
                                .keyboardShortcut("s", modifiers: .command)
                            }
                            .frame(width: 0, height: 0)
                            .opacity(0)
                        }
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

private struct HistoryRowView: View, Equatable {
    let entry: HistoryEntry
    let isSelected: Bool
    let isWindowKey: Bool
    let isPlaying: Bool
    let isCopied: Bool
    let onSelect: () -> Void
    let onCopy: () -> Void
    let onPlay: () -> Void
    let onSave: () -> Void
    let onShowInFinder: () -> Void
    let onDelete: () -> Void

    @StateObject private var hoverState = RowHoverState()

    nonisolated static func == (lhs: HistoryRowView, rhs: HistoryRowView) -> Bool {
        lhs.entry == rhs.entry
            && lhs.isSelected == rhs.isSelected
            && lhs.isWindowKey == rhs.isWindowKey
            && lhs.isPlaying == rhs.isPlaying
            && lhs.isCopied == rhs.isCopied
    }

    private var isEmphasizedSelection: Bool {
        isSelected && isWindowKey
    }

    private var rowBackground: Color {
        if isSelected {
            return Color(nsColor: isWindowKey ? .selectedContentBackgroundColor : .unemphasizedSelectedContentBackgroundColor)
        }
        return hoverState.isHovered ? Color.primary.opacity(0.05) : Color.clear
    }

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Text(entry.timeString)
                .font(.system(.body, design: .monospaced))
                .foregroundStyle(isEmphasizedSelection ? Color.white.opacity(0.82) : Color.secondary)
                .frame(width: 48, alignment: .leading)

            Text(entry.text)
                .lineLimit(4)
                .fixedSize(horizontal: false, vertical: true)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.primary)
                .frame(maxWidth: .infinity, alignment: .leading)

            HStack(spacing: 4) {
                Button(action: onCopy) {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .help(isCopied ? "Copied" : "Copy (⌘C)")

                Button(action: onPlay) {
                    Image(systemName: isPlaying ? "stop.fill" : "play.fill")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .help(isPlaying ? "Stop (Space)" : "Play Recording (Space)")

                Menu {
                    Button("Save Recording As…", action: onSave)
                    Button("Show in Finder", action: onShowInFinder)
                    Divider()
                    Button("Delete", role: .destructive, action: onDelete)
                } label: {
                    Image(systemName: "ellipsis")
                        .frame(width: 18, height: 18)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .foregroundStyle(isEmphasizedSelection ? Color.white : Color.secondary)
                .frame(width: 24)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: 6, style: .continuous)
                .fill(rowBackground)
        )
        .padding(.horizontal, 8)
        .contentShape(Rectangle())
        .onTapGesture {
            onSelect()
        }
        .simultaneousGesture(
            TapGesture(count: 2).onEnded {
                onSelect()
                onCopy()
            }
        )
        .onHover { hovering in
            if hoverState.isHovered != hovering {
                hoverState.isHovered = hovering
            }
        }
        .draggable(entry.text) {
            HStack(spacing: 6) {
                Image(systemName: "text.quote")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(.secondary)
                Text(entry.text)
                    .font(.callout)
                    .lineLimit(2)
                    .foregroundStyle(.primary)
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .frame(maxWidth: 260, alignment: .leading)
            .background(Color(nsColor: .windowBackgroundColor), in: RoundedRectangle(cornerRadius: 8, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: 8, style: .continuous)
                    .strokeBorder(Color.primary.opacity(0.16), lineWidth: 1)
            )
            .fixedSize(horizontal: false, vertical: true)
        }
        .contextMenu {
            Button("Copy", action: onCopy)
            Button(isPlaying ? "Stop Recording" : "Play Recording", action: onPlay)
            Divider()
            Button("Save Recording As…", action: onSave)
            Button("Show in Finder", action: onShowInFinder)
            Divider()
            Button("Delete", role: .destructive, action: onDelete)
        }
    }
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

                Toggle("Offline fallback (Apple Speech)", isOn: Binding(
                    get: { vm.config.offlineFallbackEnabled },
                    set: { val in vm.updateConfig { $0.offlineFallbackEnabled = val } }
                ))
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

            updateControls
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
