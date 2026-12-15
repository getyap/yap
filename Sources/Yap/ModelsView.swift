import AppKit
import SwiftUI
import YapCore

/// Models tab: pick the hosted model or an on-device one, download, and manage fallback/memory.
struct ModelsView: View {
    @ObservedObject var vm: AppViewModel
    @ObservedObject var models: LocalModelManager

    private var cleanupSection: some View {
        Section {
            HStack {
                if models.cleanupInstalled {
                    Toggle("Clean up dictation", isOn: Binding(
                        get: { vm.config.cleanupEnabled },
                        set: { enabled in
                            vm.updateConfig { $0.cleanupEnabled = enabled }
                            if !enabled { Task { await models.cleanup.unload() } }
                        }
                    ))
                    .disabled(models.cleanupTask != nil)
                    Menu {
                        Link("About Hex CleanupTagger", destination: URL(string: "https://github.com/anomalyco/hex/releases/tag/model-cleanup-tagger-3")!)
                        Button("Move to Trash…", role: .destructive) { vm.confirmCleanupDelete = true }
                    } label: {
                        Image(systemName: "ellipsis.circle")
                    }
                    .menuStyle(.borderlessButton)
                    .menuIndicator(.hidden)
                    .fixedSize()
                    .accessibilityLabel("Cleanup model options")
                } else {
                    Text("Clean up dictation")
                    Spacer()
                    if let task = models.cleanupTask {
                        ProgressView().controlSize(.small)
                        Button("Cancel") { task.cancel() }
                    } else {
                        Button("Download & Enable") {
                            models.downloadCleanup { vm.updateConfig { $0.cleanupEnabled = true } }
                        }
                    }
                }
            }
        } header: {
            Text("Transcript")
        } footer: {
            VStack(alignment: .leading) {
                if let error = models.cleanupError { Text(error).foregroundStyle(.red) }
                Text("Remove fillers and keep spoken corrections in English. Runs on this Mac with any model." + (models.cleanupInstalled ? "" : " 30 MB download."))
            }
            .font(.footnote)
            .foregroundStyle(.secondary)
            .multilineTextAlignment(.leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .confirmationDialog("Remove the cleanup model?", isPresented: $vm.confirmCleanupDelete) {
            Button("Move to Trash", role: .destructive) {
                vm.updateConfig { $0.cleanupEnabled = false }
                models.deleteCleanup()
            }
        }
    }

    private var fallbackBinding: Binding<String> {
        Binding(
            get: { vm.config.offlineFallbackEnabled ? vm.config.fallbackModel.rawValue : "__off__" },
            set: { value in
                vm.updateConfig {
                    if let id = TranscriptionModelID(rawValue: value), id != .cloud {
                        $0.offlineFallbackEnabled = true
                        $0.fallbackModel = id
                    } else {
                        $0.offlineFallbackEnabled = false
                    }
                }
            }
        )
    }

    /// Fallback choices: models that are ready to use right now, plus the current choice.
    private var fallbackChoices: [TranscriptionModelInfo] {
        ModelCatalog.onDevice.filter {
            models.status(of: $0.id) == .downloaded || $0.id == vm.config.fallbackModel
        }
    }

    var body: some View {
        Form {
            Section {
                ModelRow(
                    info: ModelCatalog.cloud,
                    status: .downloaded,
                    isSelected: vm.config.transcriptionModel == .cloud,
                    onSelect: { vm.selectModel(.cloud) },
                    onDownload: {},
                    onCancel: {},
                    onDelete: nil,
                    onShowInFinder: nil
                )
            } header: {
                Text("Cloud")
            }

            Section {
                ForEach(ModelCatalog.onDevice) { info in
                    let status = models.status(of: info.id)
                    ModelRow(
                        info: info,
                        status: status,
                        isSelected: vm.config.transcriptionModel == info.id,
                        onSelect: { vm.selectModel(info.id) },
                        onDownload: { vm.downloadModel(info.id) },
                        onCancel: { models.cancelDownload(info.id) },
                        onDelete: (info.id.needsDownload && status == .downloaded) ? { vm.pendingModelDelete = info.id } : nil,
                        onShowInFinder: (info.id.needsDownload && status == .downloaded) ? { vm.showModelInFinder(info.id) } : nil
                    )
                }
            } header: {
                Text("On This Mac")
            } footer: {
                Text("Audio never leaves your Mac. Models download once from Hugging Face and run on the Neural Engine.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.leading)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            cleanupSection

            Section {
                Picker("When offline, use", selection: fallbackBinding) {
                    Text("Nothing (show an error)").tag("__off__")
                    Divider()
                    ForEach(fallbackChoices) { info in
                        Text(info.name).tag(info.id.rawValue)
                    }
                }
                .disabled(vm.config.transcriptionModel != .cloud)
            } header: {
                Text("Offline")
            } footer: {
                Text(vm.config.transcriptionModel == .cloud
                     ? "Used when Yap Cloud can't be reached."
                     : "Only applies to Yap Cloud. On-device models already work offline.")
                .font(.footnote)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.leading)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .formStyle(.grouped)
        .navigationTitle(MainTab.models.title)
        .onAppear { models.refresh() }
        .confirmationDialog(
            "Delete \(vm.pendingModelDelete.map { ModelCatalog.info(for: $0).name } ?? "model")?",
            isPresented: Binding(get: { vm.pendingModelDelete != nil }, set: { if !$0 { vm.pendingModelDelete = nil } }),
            presenting: vm.pendingModelDelete
        ) { id in
            Button("Move to Trash", role: .destructive) {
                vm.deleteModel(id)
            }
        } message: { id in
            let size = ModelCatalog.info(for: id).downloadBytes.map(ModelCatalog.sizeLabel(bytes:)) ?? ""
            Text("Frees \(size). You can download it again anytime.")
        }
    }
}

private struct ModelRow: View {
    let info: TranscriptionModelInfo
    let status: LocalModelStatus
    let isSelected: Bool
    let onSelect: () -> Void
    let onDownload: () -> Void
    let onCancel: () -> Void
    let onDelete: (() -> Void)?
    let onShowInFinder: (() -> Void)?

    private var subtitle: String {
        if let bytes = info.downloadBytes {
            return "\(info.summary) · \(ModelCatalog.sizeLabel(bytes: bytes))"
        }
        return info.summary
    }

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                .font(.system(size: 16))
                .foregroundStyle(isSelected ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.tertiary))
                .accessibilityHidden(true)

            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(info.name)
                        .fontWeight(.medium)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    if info.isRecommended {
                        Text("Recommended")
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(Color.accentColor)
                            .lineLimit(1)
                            .fixedSize()
                            .padding(.horizontal, 6)
                            .padding(.vertical, 1)
                            .background(Color.accentColor.opacity(0.12), in: Capsule())
                    }
                }
                Text(subtitle)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
                if case .downloading(let progress, _) = status {
                    // Under the text, not beside it, so the row keeps its layout while downloading.
                    ProgressView(value: progress)
                        .progressViewStyle(.linear)
                        .controlSize(.small)
                        .padding(.top, 4)
                }
                if case .failed(let message) = status {
                    Text(message)
                        .font(.caption)
                        .foregroundStyle(.red)
                }
            }

            Spacer(minLength: 8)

            trailing
        }
        .padding(.vertical, 2)
        .contentShape(Rectangle())
        .onTapGesture {
            if !isSelected { onSelect() }
        }
        .contextMenu {
            if let onShowInFinder {
                Button("Show in Finder", action: onShowInFinder)
            }
            if let onDelete {
                Divider()
                Button("Delete", role: .destructive, action: onDelete)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isSelected ? [.isSelected, .isButton] : .isButton)
    }

    @ViewBuilder
    private var trailing: some View {
        switch status {
        case .downloading(let progress, let preparing):
            HStack(spacing: 6) {
                Text(preparing ? "Preparing…" : "\(Int((progress * 100).rounded(.down)))%")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .fixedSize()
                    // Same width for "42%" and "Preparing…" so the progress bar doesn't jump.
                    .frame(minWidth: 76, alignment: .trailing)
                Button(action: onCancel) {
                    Image(systemName: "xmark.circle.fill")
                        .foregroundStyle(.secondary)
                }
                .buttonStyle(.borderless)
                .help("Cancel download")
                .accessibilityLabel("Cancel download")
            }
        case .notDownloaded:
            Button("Download", action: onDownload)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
        case .failed:
            Button("Retry", action: onDownload)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
        case .downloaded:
            // The checkmark shows what's in use; downloaded files get a manage menu.
            if onShowInFinder != nil || onDelete != nil {
                Menu {
                    if let onShowInFinder {
                        Button("Show in Finder", action: onShowInFinder)
                    }
                    if let url = info.creditURL {
                        // Credit for the CC BY 4.0 weights, one click from the model.
                        Button("About \(info.name)") { NSWorkspace.shared.open(url) }
                    }
                    if let onDelete {
                        Divider()
                        Button("Delete", role: .destructive, action: onDelete)
                    }
                } label: {
                    // Same "…" menu as History rows.
                    Image(systemName: "ellipsis")
                        .frame(width: 18, height: 18)
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .foregroundStyle(Color.secondary)
                .frame(width: 24)
                .help("Manage \(info.name)")
                .accessibilityLabel("Manage \(info.name)")
            }
        }
    }
}
