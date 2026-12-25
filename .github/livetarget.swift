import AppKit
// An ordinary app with a text view and a Paste menu item, like the one in MacUIDriver, for pasting into
// with real key events. "reset" on stdin empties it.
let app = NSApplication.shared
let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 440, height: 160))
view.isRichText = false; view.isAutomaticSpellingCorrectionEnabled = false; view.isAutomaticTextReplacementEnabled = false
let window = NSWindow(contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: false)
window.title = "Paste here"; window.contentView = view; window.center()
let menu = NSMenu(), item = NSMenuItem(), edit = NSMenu(title: "Edit")
edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
item.submenu = edit; menu.addItem(item); app.mainMenu = menu
app.setActivationPolicy(.regular)
window.makeKeyAndOrderFront(nil); window.makeFirstResponder(view); app.activate(ignoringOtherApps: true)
setvbuf(stdout, nil, _IOLBF, 0)
Thread.detachNewThread {
    while let line = readLine() {
        DispatchQueue.main.sync {
            if line == "reset" { view.string = "said that"; view.setSelectedRange(NSRange(location: 9, length: 0)); if !window.isKeyWindow { app.activate(ignoringOtherApps: true); window.makeKeyAndOrderFront(nil) } }
            // The shortcut, as a keyboard would send it.
            if line == "down" || line == "up" {
                let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: 105, keyDown: line == "down")
                event?.flags = []; event?.post(tap: .cghidEventTap)
            }
            print(view.string)
        }
    }
    exit(0)
}
DispatchQueue.main.asyncAfter(deadline: .now() + 1) { print("ready \(window.isKeyWindow)") }
app.run()
