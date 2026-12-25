import AppKit
import Foundation
import YapCore

private let usage = """
usage: yap [--toggle | --window]

With no options, starts Yap in the menu bar.
--toggle starts or stops recording in the running Yap instance.
--window opens the Yap window with your history and shortcuts.
"""

/// Runs this process with macOS's space-efficient allocator, which hands freed pages back instead of
/// keeping them. The usual one held on to about 20 MB after the Yap window had been open once, and
/// `malloc_zone_pressure_relief` gets none of that back.
///
/// The allocator reads the setting before any of Yap's code runs. Launch Services provides it from
/// `LSEnvironment` in Info.plist; a start from anywhere else runs the binary again with it, which
/// takes about 4 ms. An allocator that doesn't know the setting ignores it.
private func useSpaceEfficientHeap() {
    let setting = "MallocSpaceEfficient"
    guard getenv(setting) == nil else {
        unsetenv(setting) // Only for Yap, not for the tools it starts.
        return
    }
    var size = UInt32(PATH_MAX)
    var path = [CChar](repeating: 0, count: Int(size))
    guard _NSGetExecutablePath(&path, &size) == 0 else { return }
    setenv(setting, "1", 1)
    execv(path, CommandLine.unsafeArgv)
    unsetenv(setting) // `execv` only returns if it failed. Carry on with the usual allocator.
}

@MainActor
func runCLI() {
    let args = Array(CommandLine.arguments.dropFirst())
    if let first = args.first {
        switch first {
        case "--toggle":
            DistributedNotificationCenter.default().postNotificationName(.yapToggle, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        case "--window":
            DistributedNotificationCenter.default().postNotificationName(.yapOpenWindow, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        case "-h", "--help":
            print(usage)
            exit(0)
        default:
            // Ignore macOS LaunchServices `-psn_...` arguments when launched via Finder/Spotlight.
            if !first.hasPrefix("-psn_") {
                fputs("yap: unknown option \(first)\n\n\(usage)\n", stderr)
                exit(2)
            }
        }
    }

    useSpaceEfficientHeap()

    // Single-instance check: if another Yap instance is already running, open its window and exit.
    // An instance with its own YAP_DATA_DIR runs alongside.
    if ProcessInfo.processInfo.environment["YAP_SNAPSHOT_DIR"] == nil, TestSeams.dataDir == nil,
       let bundleID = Bundle.main.bundleIdentifier {
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
            .filter { $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }
        if !running.isEmpty {
            DistributedNotificationCenter.default().postNotificationName(.yapOpenWindow, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        }
    }

    AppPaths.migrateLegacyDataIfNeeded()

    // Loads the camera and microphone framework, too. The Accessibility check stays on the main thread:
    // macOS caches its answer and keeps it up to date from wherever it was first asked.
    let hasMicrophone = HeadStart { AudioRecorder.isAuthorized }
    FirstLaunch.prepareWelcomeWindow()
    let app = NSApplication.shared
    let delegate = AppDelegate(hasMicrophone: hasMicrophone)
    app.delegate = delegate
    app.run()
}

runCLI()
