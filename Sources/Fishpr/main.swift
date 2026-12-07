import AppKit
import Foundation

private let usage = """
usage: fishpr [--toggle | --window]

With no options, starts fishpr in the menu bar.
--toggle starts or stops recording in the running fishpr.
--window opens the fishpr window with your history and shortcuts.
"""

@MainActor
func runCLI() {
    let args = Array(CommandLine.arguments.dropFirst())
    if let first = args.first {
        switch first {
        case "--toggle":
            DistributedNotificationCenter.default().postNotificationName(.fishprToggle, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        case "--window":
            DistributedNotificationCenter.default().postNotificationName(.fishprOpenWindow, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        case "-h", "--help":
            print(usage)
            exit(0)
        default:
            // Ignore macOS LaunchServices `-psn_...` arguments when launched via Finder/Spotlight.
            if !first.hasPrefix("-psn_") {
                fputs("fishpr: unknown option \(first)\n\n\(usage)\n", stderr)
                exit(2)
            }
        }
    }

    // Single-instance check: if another fishpr instance is already running, open its window and exit.
    if let bundleID = Bundle.main.bundleIdentifier {
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: bundleID)
            .filter { $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }
        if !running.isEmpty {
            DistributedNotificationCenter.default().postNotificationName(.fishprOpenWindow, object: nil, userInfo: nil, deliverImmediately: true)
            exit(0)
        }
    }

    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
}

runCLI()
