import AppKit
import AVFoundation
import FishprCore
import ServiceManagement
import SwiftUI
import UniformTypeIdentifiers

enum SidebarPage: String, CaseIterable, Identifiable {
    case history = "History"
    case shortcuts = "Shortcuts"

    var id: String { rawValue }
    var icon: String {
        switch self {
        case .history: return "clock.arrow.circlepath"
        case .shortcuts: return "keyboard"
        }
    }
}

enum ShortcutTarget: Equatable {
    case pushToTalk
    case pasteLast
}

@MainActor
final class AppViewModel: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published var selectedPage: SidebarPage = .history {
        didSet { onPageChanged(selectedPage) }
    }
    @Published var entries: [HistoryEntry] = []
    @Published var playingID: String?
    @Published var selectedID: String?
    @Published var copiedID: String?
    @Published var pendingDelete: HistoryEntry?
    @Published var dontAskAgain = false

    @Published var config: AppConfig
    @Published var hasAccessibility: Bool = ShortcutManager.hasAccessibilityPermission(prompt: false)
    @Published var hasMicrophone: Bool = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
    @Published var launchAtLogin: Bool = (SMAppService.mainApp.status == .enabled)
    @Published var recordingTarget: ShortcutTarget?

    private var player: AVAudioPlayer?
    private var permissionTimer: Timer?
    private var shortcutMonitor: Any?
    private var pendingModifierKeyCode: UInt16?
    private let onConfigChanged: (AppConfig) -> Void
    private let onShortcutCaptureChanged: (Bool) -> Void
    private let onPageChanged: (SidebarPage) -> Void

    init(
        config: AppConfig,
        onConfigChanged: @escaping (AppConfig) -> Void,
        onShortcutCaptureChanged: @escaping (Bool) -> Void,
        onPageChanged: @escaping (SidebarPage) -> Void = { _ in }
    ) {
        self.config = config
        self.onConfigChanged = onConfigChanged
        self.onShortcutCaptureChanged = onShortcutCaptureChanged
        self.onPageChanged = onPageChanged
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

        let allowModifierOnly = (target == .pushToTalk)
        shortcutMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] event in
            guard let self else { return event }
            let code = event.keyCode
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

    var groupedEntries: [(day: String, items: [HistoryEntry])] {
        var groups: [(day: String, items: [HistoryEntry])] = []
        let now = Date()
        for entry in entries {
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
    detailItem.minimumThickness = 420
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
            case .shortcuts:
                ShortcutsSettingsView(vm: vm)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .onAppear {
            vm.reloadHistory()
            vm.refreshPermissions()
        }
    }
}

// MARK: - History View (parity with srafis/fishpr/src/window/HistoryPage.qml)

private struct HistoryView: View {
    @ObservedObject var vm: AppViewModel

    private var selectedEntry: HistoryEntry? {
        guard let id = vm.selectedID else { return nil }
        return vm.entries.first { $0.id == id }
    }

    var body: some View {
        Group {
            if vm.entries.isEmpty {
                ContentUnavailableView(
                    "No transcriptions yet",
                    systemImage: "clock.arrow.circlepath",
                    description: Text("Press or hold \(vm.config.pushToTalk.displayString) and speak. What you say shows up here, with its recording.")
                )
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

// MARK: - Shortcuts View

private struct ShortcutsSettingsView: View {
    @ObservedObject var vm: AppViewModel

    var body: some View {
        Form {
            Section("Dictation Shortcut") {
                LabeledContent("Push to talk") {
                    HStack(spacing: 8) {
                        ShortcutRecorderPill(
                            label: vm.config.pushToTalk.displayString,
                            isRecording: vm.recordingTarget == .pushToTalk,
                            action: { vm.toggleShortcutRecording(for: .pushToTalk) }
                        )
                        if vm.config.pushToTalk != .defaultPushToTalk {
                            Button("Reset") {
                                vm.updateConfig { $0.pushToTalk = .defaultPushToTalk }
                            }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.secondary)
                        }
                    }
                }

                Picker("Shortcut Mode", selection: Binding(
                    get: { vm.config.shortcutMode },
                    set: { mode in vm.updateConfig { $0.shortcutMode = mode } }
                )) {
                    Text("Hold to Talk").tag(ShortcutMode.hold)
                    Text("Press to Toggle").tag(ShortcutMode.toggle)
                }
                .pickerStyle(.segmented)

                LabeledContent("Paste last transcription") {
                    HStack(spacing: 8) {
                        ShortcutRecorderPill(
                            label: vm.config.pasteLast.displayString,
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
            }

            Section {
                Toggle("Start at login", isOn: Binding(
                    get: { vm.launchAtLogin },
                    set: { vm.toggleLaunchAtLogin($0) }
                ))

                LabeledContent("Microphone") {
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
        .navigationTitle("Shortcuts")
        .onAppear { vm.refreshPermissions() }
        .onDisappear { vm.stopShortcutRecording() }
    }
}

/// Native SwiftUI shortcut recorder button (adopts macOS 26/27 Liquid Glass styling automatically).
private struct ShortcutRecorderPill: View {
    let label: String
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
                        .font(.system(.body, design: .rounded).weight(.medium))
                        .frame(minWidth: 112)
                }
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
            }
        }
    }
}
