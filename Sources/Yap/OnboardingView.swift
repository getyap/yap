import AppKit
import AVFoundation
import SwiftUI
import YapCore

/// Dedicated first-launch welcome & setup window:
/// 1. Grant Microphone + Accessibility with live green checkmarks
/// 2. Live "Try it now" text box so new users experience dictation before dismissing
struct OnboardingView: View {
    @ObservedObject var vm: AppViewModel
    let onOpenSettings: () -> Void
    let onFinish: () -> Void

    private var allPermissionsGranted: Bool {
        vm.hasMicrophone && vm.hasAccessibility
    }

    private var shortcutLabel: String {
        (vm.config.pushToTalk ?? vm.config.handsFree)?.displayString ?? "Fn"
    }

    private var hasTestedDictation: Bool {
        !vm.onboardingTestText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    var body: some View {
        VStack(spacing: 0) {
            // Hero header
            VStack(spacing: 10) {
                if let icon = vm.appIcon {
                    Image(nsImage: icon)
                        .resizable()
                        .interpolation(.high)
                        .aspectRatio(contentMode: .fit)
                        .frame(width: 64, height: 64)
                        .clipShape(RoundedRectangle(cornerRadius: 15, style: .continuous))
                        .shadow(color: .black.opacity(0.26), radius: 10, y: 4)
                } else {
                    Image(systemName: "waveform")
                        .font(.system(size: 36, weight: .medium))
                        .frame(width: 64, height: 64)
                }

                VStack(spacing: 4) {
                    Text("Welcome to Yap")
                        .font(.system(size: 20, weight: .semibold))
                    Text("Dictate anywhere on your Mac.")
                        .font(.system(size: 13))
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.top, 26)
            .padding(.bottom, 22)

            VStack(spacing: 14) {
                // Step 1: Permissions card
                VStack(spacing: 0) {
                    OnboardingPermissionRow(
                        icon: "mic.fill",
                        title: "Microphone",
                        subtitle: "Captures your voice for dictation",
                        isGranted: vm.hasMicrophone,
                        onGrant: {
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
                    )

                    Divider()
                        .padding(.leading, 54)

                    OnboardingPermissionRow(
                        icon: "keyboard",
                        title: "Accessibility",
                        subtitle: "Global shortcuts and auto-paste",
                        isGranted: vm.hasAccessibility,
                        onGrant: {
                            ShortcutManager.requestAccessibilityAccess()
                        }
                    )
                }
                .background(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(Color(nsColor: .controlBackgroundColor))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(Color(nsColor: .separatorColor).opacity(0.65), lineWidth: 0.75)
                )

                // Step 2: Live "Try it now" card
                VStack(alignment: .leading, spacing: 10) {
                    HStack(spacing: 6) {
                        if allPermissionsGranted {
                            HStack(spacing: 5) {
                                Text("Hold")
                                    .font(.system(size: 12.5, weight: .medium))
                                Text(shortcutLabel)
                                    .font(.system(size: 11.5, weight: .semibold, design: .rounded))
                                    .padding(.horizontal, 7)
                                    .padding(.vertical, 2)
                                    .background(
                                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                                            .fill(Color(nsColor: .quaternaryLabelColor).opacity(0.45))
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 5, style: .continuous)
                                            .strokeBorder(Color(nsColor: .separatorColor).opacity(0.8), lineWidth: 0.75)
                                    )
                                Text("and say something")
                                    .font(.system(size: 12.5, weight: .medium))
                            }
                        } else {
                            Text("Try it right here")
                                .font(.system(size: 12.5, weight: .medium))
                                .foregroundStyle(.secondary)
                        }

                        Spacer()

                        if hasTestedDictation {
                            HStack(spacing: 4) {
                                Image(systemName: "checkmark.circle.fill")
                                Text("Works")
                            }
                            .font(.system(size: 11.5, weight: .medium))
                            .foregroundStyle(.green)
                        }
                    }

                    OnboardingSandboxEditor(
                        text: $vm.onboardingTestText,
                        placeholder: allPermissionsGranted
                            ? "Your dictated words will appear here…"
                            : "Grant both permissions above to test dictation…",
                        isEditable: allPermissionsGranted,
                        shouldAutoFocus: allPermissionsGranted
                    )
                    .frame(height: 82)
                    .background(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .fill(Color(nsColor: .textBackgroundColor).opacity(allPermissionsGranted ? 1.0 : 0.45))
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .strokeBorder(
                                hasTestedDictation
                                    ? Color.green.opacity(0.55)
                                    : Color(nsColor: .separatorColor).opacity(0.7),
                                lineWidth: 0.75
                            )
                    )
                }
                .padding(14)
                .background(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .fill(Color(nsColor: .controlBackgroundColor))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 12, style: .continuous)
                        .strokeBorder(Color(nsColor: .separatorColor).opacity(0.65), lineWidth: 0.75)
                )
                .opacity(allPermissionsGranted ? 1.0 : 0.78)
            }
            .padding(.horizontal, 22)

            Spacer(minLength: 16)

            Divider()

            // Footer actions
            HStack {
                Button("Settings…") {
                    onOpenSettings()
                }
                .buttonStyle(.plain)
                .font(.system(size: 12.5))
                .foregroundStyle(.secondary)

                Spacer()

                if allPermissionsGranted {
                    Button("Start Using Yap") {
                        onFinish()
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.regular)
                    .keyboardShortcut(.defaultAction)
                } else {
                    Button("Skip for Now") {
                        onFinish()
                    }
                    .buttonStyle(.bordered)
                    .controlSize(.regular)
                }
            }
            .padding(.horizontal, 22)
            .padding(.vertical, 16)
        }
        .frame(width: 420, height: 486)
        .onAppear {
            vm.refreshPermissions()
        }
    }
}

private struct OnboardingPermissionRow: View {
    let icon: String
    let title: String
    let subtitle: String
    let isGranted: Bool
    let onGrant: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            ZStack {
                RoundedRectangle(cornerRadius: 7, style: .continuous)
                    .fill(isGranted ? Color.green.opacity(0.14) : Color(nsColor: .quaternaryLabelColor).opacity(0.35))
                    .frame(width: 30, height: 30)
                Image(systemName: icon)
                    .font(.system(size: 13.5, weight: .medium))
                    .foregroundStyle(isGranted ? Color.green : Color.primary)
            }

            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(.system(size: 13, weight: .medium))
                Text(subtitle)
                    .font(.system(size: 11.5))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            if isGranted {
                HStack(spacing: 4) {
                    Image(systemName: "checkmark.circle.fill")
                    Text("Granted")
                }
                .font(.system(size: 12.5, weight: .medium))
                .foregroundStyle(.green)
            } else {
                Button("Allow") {
                    onGrant()
                }
                .buttonStyle(.bordered)
                .buttonBorderShape(.capsule)
                .controlSize(.small)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
    }
}

/// Native multi-line NSTextView sandbox so dictated text pastes reliably via Cmd+V
/// and auto-focuses the instant permissions are granted (without SwiftUIMacros @FocusState).
private struct OnboardingSandboxEditor: NSViewRepresentable {
    @Binding var text: String
    let placeholder: String
    let isEditable: Bool
    let shouldAutoFocus: Bool

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: OnboardingSandboxEditor
        var didAutoFocus = false
        weak var placeholderLabel: NSTextField?

        init(_ parent: OnboardingSandboxEditor) {
            self.parent = parent
        }

        func textDidChange(_ notification: Notification) {
            guard let tv = notification.object as? NSTextView else { return }
            let newValue = tv.string
            if parent.text != newValue {
                parent.text = newValue
            }
            placeholderLabel?.isHidden = !newValue.isEmpty
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.borderType = .noBorder

        let tv = NSTextView()
        tv.drawsBackground = false
        tv.isRichText = false
        tv.isAutomaticQuoteSubstitutionEnabled = false
        tv.isAutomaticDashSubstitutionEnabled = false
        tv.font = .systemFont(ofSize: 13)
        tv.textColor = .labelColor
        tv.insertionPointColor = .labelColor
        tv.textContainerInset = NSSize(width: 8, height: 9)
        tv.isVerticallyResizable = true
        tv.isHorizontallyResizable = false
        tv.autoresizingMask = [.width]
        tv.textContainer?.widthTracksTextView = true
        tv.delegate = context.coordinator
        tv.isEditable = isEditable
        tv.isSelectable = isEditable
        tv.string = text

        let ph = NSTextField(labelWithString: placeholder)
        ph.font = .systemFont(ofSize: 13)
        ph.textColor = isEditable ? .placeholderTextColor : .tertiaryLabelColor
        ph.isEditable = false
        ph.isSelectable = false
        ph.isBezeled = false
        ph.drawsBackground = false
        ph.translatesAutoresizingMaskIntoConstraints = false
        ph.isHidden = !text.isEmpty

        tv.addSubview(ph)
        NSLayoutConstraint.activate([
            ph.leadingAnchor.constraint(equalTo: tv.leadingAnchor, constant: 13),
            ph.topAnchor.constraint(equalTo: tv.topAnchor, constant: 9),
            ph.trailingAnchor.constraint(lessThanOrEqualTo: tv.trailingAnchor, constant: -10),
        ])
        context.coordinator.placeholderLabel = ph

        scroll.documentView = tv
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let tv = scroll.documentView as? NSTextView else { return }
        if tv.string != text {
            tv.string = text
        }
        tv.isEditable = isEditable
        tv.isSelectable = isEditable
        context.coordinator.placeholderLabel?.stringValue = placeholder
        context.coordinator.placeholderLabel?.textColor = isEditable ? .placeholderTextColor : .tertiaryLabelColor
        context.coordinator.placeholderLabel?.isHidden = !text.isEmpty

        if shouldAutoFocus && isEditable && !context.coordinator.didAutoFocus {
            context.coordinator.didAutoFocus = true
            DispatchQueue.main.async {
                tv.window?.makeFirstResponder(tv)
            }
        } else if !shouldAutoFocus {
            context.coordinator.didAutoFocus = false
        }
    }
}
