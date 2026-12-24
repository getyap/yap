import AppKit

// XCUITest bundles need a target app from the same project. This one does nothing: the tests launch
// the Yap build that run_xcuitest.sh prepared.
@main
enum HostApp {
    static func main() {
        NSApplication.shared.run()
    }
}
