import AppKit
import Foundation
import notify

/// Reports that Microphone or Accessibility access may have changed, without polling for it.
///
/// Used only while a permission is missing. macOS announces changes to both lists; neither
/// announcement is documented, so Yap also checks once a second while System Settings is the active
/// app, which is the only place a person can change them.
@MainActor
final class PermissionWatcher {
    /// Posted by `tccd` when any app's access changes.
    private static let accessChanged = "com.apple.tcc.access.changed"
    /// Posted when the Accessibility list changes.
    private static let accessibilityChanged = Notification.Name("com.apple.accessibility.api")
    private static let systemSettings = "com.apple.systempreferences"

    private let onChange: @MainActor () -> Void
    private var isRunning = false
    private var token: Int32 = NOTIFY_TOKEN_INVALID
    private var timer: Timer?
    private var recheck: Task<Void, Never>?

    init(onChange: @escaping @MainActor () -> Void) {
        self.onChange = onChange
    }

    func start() {
        guard !isRunning else { return }
        isRunning = true
        notify_register_dispatch(Self.accessChanged, &token, .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.changed() }
        }
        DistributedNotificationCenter.default().addObserver(
            self, selector: #selector(accessibilityListChanged), name: Self.accessibilityChanged, object: nil
        )
        let workspace = NSWorkspace.shared
        for name in [NSWorkspace.didActivateApplicationNotification, NSWorkspace.didDeactivateApplicationNotification] {
            workspace.notificationCenter.addObserver(self, selector: #selector(activeAppChanged), name: name, object: nil)
        }
        followSystemSettings()
    }

    func stop() {
        guard isRunning else { return }
        isRunning = false
        if token != NOTIFY_TOKEN_INVALID {
            notify_cancel(token)
            token = NOTIFY_TOKEN_INVALID
        }
        DistributedNotificationCenter.default().removeObserver(self)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        timer?.invalidate()
        timer = nil
        recheck?.cancel()
        recheck = nil
    }

    @objc private func accessibilityListChanged() { changed() }

    @objc private func activeAppChanged() {
        followSystemSettings()
        changed()
    }

    /// The new answer can take a moment to reach this process, so ask again shortly after.
    private func changed() {
        onChange()
        guard isRunning else { return }
        recheck?.cancel()
        recheck = Task { [weak self] in
            for delay in [250, 1_000] {
                do { try await Task.sleep(for: .milliseconds(delay)) } catch { return }
                self?.onChange()
            }
        }
    }

    private func followSystemSettings() {
        let isActive = NSWorkspace.shared.frontmostApplication?.bundleIdentifier == Self.systemSettings
        guard isActive != (timer != nil) else { return }
        timer?.invalidate()
        timer = isActive ? Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.onChange() }
        } : nil
    }
}
