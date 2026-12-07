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

@MainActor
final class AppViewModel: NSObject, ObservableObject, AVAudioPlayerDelegate {
    @Published var selectedPage: SidebarPage = .history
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

    private var player: AVAudioPlayer?
    private let onConfigChanged: (AppConfig) -> Void
    private let onShortcutCaptureChanged: (Bool) -> Void

    init(
        config: AppConfig,
        onConfigChanged: @escaping (AppConfig) -> Void,
        onShortcutCaptureChanged: @escaping (Bool) -> Void
    ) {
        self.config = config
        self.onConfigChanged = onConfigChanged
        self.onShortcutCaptureChanged = onShortcutCaptureChanged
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
        hasAccessibility = ShortcutManager.hasAccessibilityPermission(prompt: false)
        hasMicrophone = (AVCaptureDevice.authorizationStatus(for: .audio) == .authorized)
        launchAtLogin = (SMAppService.mainApp.status == .enabled)
    }

    func updateConfig(_ mutate: (inout AppConfig) -> Void) {
        mutate(&config)
        try? ConfigStore.save(config)
        onConfigChanged(config)
    }

    func setShortcutCapturing(_ capturing: Bool) {
        onShortcutCaptureChanged(capturing)
    }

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

struct MainWindowView: View {
    @ObservedObject var vm: AppViewModel
    let appIcon: NSImage?

    var body: some View {
        NavigationSplitView {
            List(SidebarPage.allCases, selection: Binding(
                get: { vm.selectedPage },
                set: { if let p = $0 { vm.selectedPage = p } }
            )) { page in
                Label(page.rawValue, systemImage: page.icon)
                    .tag(page)
            }
            .listStyle(.sidebar)
            .navigationSplitViewColumnWidth(min: 150, ideal: 170, max: 200)
        } detail: {
            switch vm.selectedPage {
            case .history:
                HistoryView(vm: vm)
            case .shortcuts:
                ShortcutsSettingsView(vm: vm)
            }
        }
        .frame(minWidth: 560, minHeight: 400)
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
                        ShortcutRecorderControl(
                            binding: vm.config.pushToTalk,
                            allowModifierOnly: true,
                            onCaptureChanged: vm.setShortcutCapturing,
                            onRecorded: { newBinding in
                                vm.updateConfig { $0.pushToTalk = newBinding }
                            }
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
                        ShortcutRecorderControl(
                            binding: vm.config.pasteLast,
                            allowModifierOnly: false,
                            onCaptureChanged: vm.setShortcutCapturing,
                            onRecorded: { newBinding in
                                vm.updateConfig { $0.pasteLast = newBinding }
                            }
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

            Section("System") {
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
                                _ = await AudioRecorder.checkPermission()
                                vm.refreshPermissions()
                            }
                        }
                    }
                }

                LabeledContent("Accessibility (Shortcuts & Paste)") {
                    if vm.hasAccessibility {
                        Label("Granted", systemImage: "checkmark.circle.fill")
                            .foregroundStyle(.green)
                    } else {
                        HStack(spacing: 8) {
                            Button("Prompt") {
                                _ = ShortcutManager.hasAccessibilityPermission(prompt: true)
                            }
                            Button("Open Settings") {
                                if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
                                    NSWorkspace.shared.open(url)
                                }
                            }
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Shortcuts")
        .onAppear { vm.refreshPermissions() }
    }
}

/// AppKit-backed shortcut recorder button wrapped for SwiftUI (no `@State` macro needed).
private struct ShortcutRecorderControl: NSViewRepresentable {
    let binding: ShortcutBinding
    let allowModifierOnly: Bool
    let onCaptureChanged: (Bool) -> Void
    let onRecorded: (ShortcutBinding) -> Void

    func makeNSView(context: Context) -> ShortcutRecorderNSButton {
        let btn = ShortcutRecorderNSButton()
        btn.bezelStyle = .rounded
        btn.setContentHuggingPriority(.required, for: .horizontal)
        btn.configure(
            binding: binding,
            allowModifierOnly: allowModifierOnly,
            onCaptureChanged: onCaptureChanged,
            onRecorded: onRecorded
        )
        return btn
    }

    func updateNSView(_ nsView: ShortcutRecorderNSButton, context: Context) {
        nsView.configure(
            binding: binding,
            allowModifierOnly: allowModifierOnly,
            onCaptureChanged: onCaptureChanged,
            onRecorded: onRecorded
        )
    }
}

@MainActor
private final class ShortcutRecorderNSButton: NSButton {
    private var currentBinding: ShortcutBinding = .defaultPushToTalk
    private var allowModifierOnly = false
    private var onCaptureChanged: ((Bool) -> Void)?
    private var onRecorded: ((ShortcutBinding) -> Void)?

    private var isRecording = false
    private var monitor: Any?
    private var pendingModifierKeyCode: UInt16?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        target = self
        action = #selector(clicked)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override var intrinsicContentSize: NSSize {
        let base = super.intrinsicContentSize
        return NSSize(width: max(120, base.width + 12), height: base.height)
    }

    func configure(
        binding: ShortcutBinding,
        allowModifierOnly: Bool,
        onCaptureChanged: @escaping (Bool) -> Void,
        onRecorded: @escaping (ShortcutBinding) -> Void
    ) {
        self.currentBinding = binding
        self.allowModifierOnly = allowModifierOnly
        self.onCaptureChanged = onCaptureChanged
        self.onRecorded = onRecorded
        if !isRecording {
            title = binding.displayString
        }
    }

    @objc private func clicked() {
        if isRecording {
            stopRecording()
        } else {
            startRecording()
        }
    }

    private func startRecording() {
        isRecording = true
        pendingModifierKeyCode = nil
        title = "Press shortcut…"
        contentTintColor = .controlAccentColor
        onCaptureChanged?(true)

        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { [weak self] event in
            guard let self else { return event }
            let code = event.keyCode
            let mods = ShortcutManager.modifiers(from: event.modifierFlags)

            if event.type == .keyDown {
                if code == 53 && mods.isEmpty {
                    self.stopRecording()
                    return nil
                }
                self.pendingModifierKeyCode = nil
                guard !ShortcutBinding.isModifierKeyCode(code) else { return nil }
                let isFnKey = (96...122).contains(code)
                if !mods.isEmpty || isFnKey {
                    let recorded = ShortcutBinding(keyCode: code, modifiers: mods, isModifierOnly: false)
                    self.currentBinding = recorded
                    self.onRecorded?(recorded)
                    self.stopRecording()
                }
                return nil
            }

            if event.type == .flagsChanged && self.allowModifierOnly && ShortcutBinding.isModifierKeyCode(code) {
                if let flag = ShortcutBinding.modifierFlag(forModifierKeyCode: code) {
                    if mods == flag {
                        self.pendingModifierKeyCode = code
                    } else if mods.isEmpty, let pending = self.pendingModifierKeyCode, pending == code {
                        let recorded = ShortcutBinding(keyCode: code, modifiers: [], isModifierOnly: true)
                        self.currentBinding = recorded
                        self.onRecorded?(recorded)
                        self.stopRecording()
                    } else {
                        self.pendingModifierKeyCode = nil
                    }
                }
                return nil
            }

            return event
        }
    }

    private func stopRecording() {
        if let m = monitor {
            NSEvent.removeMonitor(m)
            monitor = nil
        }
        pendingModifierKeyCode = nil
        if isRecording {
            isRecording = false
            title = currentBinding.displayString
            contentTintColor = nil
            onCaptureChanged?(false)
        }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window == nil {
            stopRecording()
        }
    }
}
