import AppKit
import Foundation
import YapCore

private let usage = """
usage: yap [--toggle | --window]

With no options, starts Yap in the menu bar.
--toggle starts or stops recording in the running Yap instance.
--window opens the Yap window with your history and shortcuts.
"""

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

    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
}

runCLI()
