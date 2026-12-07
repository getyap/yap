import AppKit
import AVFoundation
import FishprCore
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

enum SidebarPage: String, CaseIterable, Identifiable {
    case history = "History"
    case settings = "Settings"

    var id: String { rawValue }
    var icon: String {
        switch self {
        case .history: return "clock.arrow.circlepath"
        case .settings: return "gearshape"
        }
    }
}

enum ShortcutTarget: Equatable {
    case pushToTalk
    case handsFree
    case pasteLast
}

@MainActor
final class AppViewModel: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published var selectedPage: SidebarPage = .history {
        didSet { onPageChanged(selectedPage) }
    }
    @Published var entries: [HistoryEntry] = []
    @Published var searchQuery: String = ""
    @Published var playingID: String?
    @Published var selectedID: String?
    @Published var copiedID: String?
    @Published var pendingDelete: HistoryEntry?
    @Published var dontAskAgain = false

    @Published var config: AppConfig
    @Published var inputDevices: [AudioInputDevice] = []
    @Published var hasAccessibility: Bool = ShortcutManager.hasAccessibilityPermission(prompt: false)
    @Published var hasMicrophone: Bool = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
    @Published var launchAtLogin: Bool = (SMAppService.mainApp.status == .enabled)
    @Published var recordingTarget: ShortcutTarget?
    @Published var updateState: UpdateChecker.State = .idle

    private var player: AVAudioPlayer?
    private var permissionTimer: Timer?
    private var shortcutMonitor: Any?
    private var pendingModifierKeyCode: UInt16?
    private let onConfigChanged: (AppConfig) -> Void
    private let onShortcutCaptureChanged: (Bool) -> Void
    private let onPageChanged: (SidebarPage) -> Void
    private let onRefreshDevices: () -> Void

    init(
        config: AppConfig,
        onConfigChanged: @escaping (AppConfig) -> Void,
        onShortcutCaptureChanged: @escaping (Bool) -> Void,
        onPageChanged: @escaping (SidebarPage) -> Void = { _ in },
        onRefreshDevices: @escaping () -> Void = {}
    ) {
        self.config = config
        self.onConfigChanged = onConfigChanged
        self.onShortcutCaptureChanged = onShortcutCaptureChanged
        self.onPageChanged = onPageChanged
        self.onRefreshDevices = onRefreshDevices
        super.init()
        reloadHistory()
    }

    func reloadHistory() {
        entries = HistoryStore.list()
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
            let result = await UpdateChecker.checkForUpdates()
            self?.updateState = result
        }
    }

    func installAvailableUpdate() {
        guard case .available(let release) = updateState else { return }
        updateState = .installing("Downloading v\(release.version)…")
        Task { @MainActor [weak self] in
            do {
                try await UpdateChecker.downloadAndInstall(release)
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
        pendingModifierKeyCode = nil
        onShortcutCaptureChanged(true)

        let allowModifierOnly = (target == .pushToTalk || target == .handsFree)
        shortcutMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] event in
            guard let self else { return event }
            let rawCode = event.keyCode
            let code = ShortcutBinding.normalizedModifierKeyCode(rawCode)
            let mods = ShortcutManager.modifiers(from: event.modifierFlags)

            if event.type == .keyDown {
                if code == 53 && mods.isEmpty {
                    self.stopShortcutRecording()
                    return nil
                }
                self.pendingModifierKeyCode = nil
                guard !ShortcutBinding.isModifierKeyCode(code) else { return nil }
                let isFnKey = (96...122).contains(code)
                if !mods.isEmpty || isFnKey {
                    let recorded = ShortcutBinding(keyCode: code, modifiers: mods, isModifierOnly: false)
                    self.applyRecordedShortcut(recorded, to: target)
                    self.stopShortcutRecording()
                }
                return nil
            }

            if event.type == .flagsChanged && allowModifierOnly && ShortcutBinding.isModifierKeyCode(code) {
                if let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: code) {
                    if mods == flag {
                        self.pendingModifierKeyCode = code
                    } else if mods.isEmpty, let pending = self.pendingModifierKeyCode, pending == code {
                        let recorded = ShortcutBinding(keyCode: code, modifiers: [], isModifierOnly: true)
                        self.applyRecordedShortcut(recorded, to: target)
                        self.stopShortcutRecording()
                    } else {
                        self.pendingModifierKeyCode = nil
                    }
                }
                return nil
            }

            return event
        }
    }

    func stopShortcutRecording() {
        if let m = shortcutMonitor {
            NSEvent.removeMonitor(m)
            shortcutMonitor = nil
        }
        pendingModifierKeyCode = nil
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
            fputs("fishpr: couldn't update launch at login: \(error)\n", stderr)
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
            fputs("fishpr: couldn't play recording: \(error)\n", stderr)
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
        panel.nameFieldStringValue = "fishpr \(entry.id).wav"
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

    var filteredEntries: [HistoryEntry] {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !q.isEmpty else { return entries }
        return entries.filter { entry in
            entry.text.localizedCaseInsensitiveContains(q)
                || entry.timeString.localizedCaseInsensitiveContains(q)
        }
    }

    var groupedEntries: [(day: String, items: [HistoryEntry])] {
        var groups: [(day: String, items: [HistoryEntry])] = []
        let now = Date()
        for entry in filteredEntries {
            let label = entry.dayName(relativeTo: now)
            if let lastIdx = groups.indices.last, groups[lastIdx].day == label {
                groups[lastIdx].items.append(entry)
            } else {
                groups.append((label, [entry]))
            }
        }
        return groups
    }
}

/// Builds a native AppKit `NSSplitViewController` so macOS 26/27 renders the floating
/// Liquid Glass sidebar and unified titlebar chrome (identical to System Settings).
@MainActor
func makeMainSplitViewController(vm: AppViewModel) -> NSSplitViewController {
    let split = NSSplitViewController()
    split.splitView.isVertical = true

    let sidebarVC = NSHostingController(rootView: SidebarListView(vm: vm))
    let sidebarItem = NSSplitViewItem(sidebarWithViewController: sidebarVC)
    sidebarItem.canCollapse = false
    sidebarItem.minimumThickness = 170
    sidebarItem.maximumThickness = 220
    sidebarItem.allowsFullHeightLayout = true

    let detailVC = NSHostingController(rootView: DetailContainerView(vm: vm))
    let detailItem = NSSplitViewItem(viewController: detailVC)
    detailItem.minimumThickness = 440
    detailItem.allowsFullHeightLayout = true

    split.addSplitViewItem(sidebarItem)
    split.addSplitViewItem(detailItem)
    return split
}

private struct SidebarListView: View {
    @ObservedObject var vm: AppViewModel

    var body: some View {
        List(SidebarPage.allCases, selection: Binding(
            get: { vm.selectedPage },
            set: { if let p = $0 { vm.selectedPage = p } }
        )) { page in
            Label(page.rawValue, systemImage: page.icon)
                .tag(page)
        }
        .listStyle(.sidebar)
    }
}

private struct DetailContainerView: View {
    @ObservedObject var vm: AppViewModel

    var body: some View {
        Group {
            switch vm.selectedPage {
            case .history:
                HistoryView(vm: vm)
            case .settings:
                SettingsView(vm: vm)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            vm.reloadHistory()
            vm.refreshPermissions()
        }
    }
}

// MARK: - History View (with instant search)

private struct HistoryView: View {
    @ObservedObject var vm: AppViewModel

    private var selectedEntry: HistoryEntry? {
        guard let id = vm.selectedID else { return nil }
        return vm.filteredEntries.first { $0.id == id }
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
                } else if vm.groupedEntries.isEmpty {
                    ContentUnavailableView.search(text: vm.searchQuery)
                } else {
                    List(selection: $vm.selectedID) {
                        ForEach(vm.groupedEntries, id: \.day) { group in
                            Section(group.day) {
                                ForEach(group.items) { entry in
                                    HistoryRowView(
                                        entry: entry,
                                        isPlaying: vm.playingID == entry.id,
                                        isCopied: vm.copiedID == entry.id,
                                        onCopy: { vm.copyWithFeedback(entry) },
                                        onPlay: { vm.togglePlay(entry) },
                                        onSave: { vm.saveAudio(entry) },
                                        onShowInFinder: { vm.showInFinder(entry) },
                                        onDelete: { vm.requestDelete(entry) }
                                    )
                                    .tag(entry.id)
                                }
                            }
                        }
                    }
                    .listStyle(.inset)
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
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .navigationTitle("History")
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

private struct HistoryRowView: View {
    let entry: HistoryEntry
    let isPlaying: Bool
    let isCopied: Bool
    let onCopy: () -> Void
    let onPlay: () -> Void
    let onSave: () -> Void
    let onShowInFinder: () -> Void
    let onDelete: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Text(entry.timeString)
                .font(.system(.body, design: .monospaced))
                .foregroundStyle(.secondary)
                .frame(width: 48, alignment: .leading)

            Text(entry.text)
                .lineLimit(4)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)

            HStack(spacing: 4) {
                Button(action: onCopy) {
                    Image(systemName: isCopied ? "checkmark" : "doc.on.doc")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
                .help(isCopied ? "Copied" : "Copy (⌘C)")

                Button(action: onPlay) {
                    Image(systemName: isPlaying ? "stop.fill" : "play.fill")
                        .frame(width: 18, height: 18)
                }
                .buttonStyle(.borderless)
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
                .frame(width: 24)
            }
        }
        .padding(.vertical, 4)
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

    var body: some View {
        Form {
            Section {
                LabeledContent("Push to talk (hold)") {
                    HStack(spacing: 6) {
                        ShortcutRecorderPill(
                            label: vm.config.pushToTalk?.displayString ?? "Not set",
                            isUnset: vm.config.pushToTalk == nil,
                            isRecording: vm.recordingTarget == .pushToTalk,
                            action: { vm.toggleShortcutRecording(for: .pushToTalk) }
                        )
                        if vm.config.pushToTalk != nil {
                            Button {
                                vm.updateConfig { $0.pushToTalk = nil }
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.borderless)
                            .help("Disable Push to talk")
                        }
                        if vm.config.pushToTalk != .defaultPushToTalk {
                            Button("Reset") {
                                vm.updateConfig { $0.pushToTalk = .defaultPushToTalk }
                            }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.secondary)
                        }
                    }
                }

                LabeledContent("Hands-free (toggle)") {
                    HStack(spacing: 6) {
                        ShortcutRecorderPill(
                            label: vm.config.handsFree?.displayString ?? "Not set",
                            isUnset: vm.config.handsFree == nil,
                            isRecording: vm.recordingTarget == .handsFree,
                            action: { vm.toggleShortcutRecording(for: .handsFree) }
                        )
                        if vm.config.handsFree != nil {
                            Button {
                                vm.updateConfig { $0.handsFree = nil }
                            } label: {
                                Image(systemName: "xmark.circle.fill")
                                    .foregroundStyle(.secondary)
                            }
                            .buttonStyle(.borderless)
                            .help("Disable Hands-free")
                        }
                        if vm.config.handsFree != .defaultHandsFree {
                            Button("Reset") {
                                vm.updateConfig { $0.handsFree = .defaultHandsFree }
                            }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.secondary)
                        }
                    }
                }

                LabeledContent("Paste last transcription") {
                    HStack(spacing: 6) {
                        ShortcutRecorderPill(
                            label: vm.config.pasteLast.displayString,
                            isUnset: false,
                            isRecording: vm.recordingTarget == .pasteLast,
                            action: { vm.toggleShortcutRecording(for: .pasteLast) }
                        )
                        if vm.config.pasteLast != .defaultPasteLast {
                            Button("Reset") {
                                vm.updateConfig { $0.pasteLast = .defaultPasteLast }
                            }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.secondary)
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
                Toggle("Start at login", isOn: Binding(
                    get: { vm.launchAtLogin },
                    set: { vm.toggleLaunchAtLogin($0) }
                ))

                LabeledContent("Microphone access") {
                    if vm.hasMicrophone {
                        Label("Granted", systemImage: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                    } else {
                        Button("Grant Access…") {
                            Task {
                                let status = AVCaptureDevice.authorizationStatus(for: .audio)
                                if status == .notDetermined {
                                    _ = await AudioRecorder.checkPermission()
                                    vm.refreshPermissions()
                                } else if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone") {
                                    NSWorkspace.shared.open(url)
                                }
                            }
                        }
                        .buttonBorderShape(.capsule)
                    }
                }

                LabeledContent("Accessibility (Shortcuts & Paste)") {
                    if vm.hasAccessibility {
                        Label("Granted", systemImage: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                    } else {
                        Button("Grant Access…") {
                            ShortcutManager.requestAccessibilityAccess()
                        }
                        .buttonBorderShape(.capsule)
                    }
                }

                LabeledContent("Version \(UpdateChecker.currentVersion)") {
                    switch vm.updateState {
                    case .idle:
                        Button("Check for Updates") {
                            vm.checkForUpdates()
                        }
                        .buttonBorderShape(.capsule)
                    case .checking:
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                            Text("Checking…").foregroundStyle(.secondary)
                        }
                    case .upToDate:
                        HStack(spacing: 8) {
                            Label("Up to date", systemImage: "checkmark.circle.fill")
                                .foregroundStyle(.green)
                            Button("Recheck") { vm.checkForUpdates() }
                                .buttonStyle(.borderless)
                                .foregroundStyle(.secondary)
                        }
                    case .available(let release):
                        Button("Update to v\(release.version)") {
                            vm.installAvailableUpdate()
                        }
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                    case .installing(let msg):
                        HStack(spacing: 6) {
                            ProgressView().controlSize(.small)
                            Text(msg).foregroundStyle(.secondary)
                        }
                    case .failed(let msg):
                        HStack(spacing: 8) {
                            Text(msg)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                            Button("Retry") { vm.checkForUpdates() }
                                .buttonBorderShape(.capsule)
                        }
                    }
                }
            } header: {
                Text("System")
            } footer: {
                if !vm.hasAccessibility {
                    Text("In System Settings → Privacy & Security → Accessibility (or System & App Protection Override), click + → fishpr.app → choose \"Override System Protections\" (not \"Choose Apps\"). Status updates automatically.")
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Settings")
        .onAppear { vm.refreshPermissions() }
        .onDisappear { vm.stopShortcutRecording() }
    }
}

/// Native SwiftUI shortcut recorder button (adopts macOS 26/27 Liquid Glass styling automatically).
private struct ShortcutRecorderPill: View {
    let label: String
    var isUnset: Bool = false
    let isRecording: Bool
    let action: () -> Void

    var body: some View {
        Group {
            if isRecording {
                Button(action: action) {
                    Text("Press shortcut…")
                        .frame(minWidth: 112)
                }
                .buttonStyle(.borderedProminent)
                .buttonBorderShape(.capsule)
            } else {
                Button(action: action) {
                    Text(label)
                        .font(.system(.body, design: .rounded).weight(isUnset ? .regular : .medium))
                        .foregroundStyle(isUnset ? .secondary : .primary)
                        .frame(minWidth: 112)
                }
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
            }
        }
    }
}
