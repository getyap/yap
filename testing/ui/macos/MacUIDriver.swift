// Drives the real Yap app on macOS. Needs only the Command Line Tools:
//
//     swiftc -O -swift-version 5 -parse-as-library MacUIDriver.swift -o MacUIDriver
//
//     MacUIDriver probe                                  what this host allows, as JSON
//     MacUIDriver first-window                           reads a pid, prints when its first window appeared
//     MacUIDriver target --socket <path> --pasteboard <name>    a text view other processes can paste into
//     MacUIDriver ui --binary <yap> --work-dir <dir> --wav <file> --cloud-url <url> --output <json>
//
// `ui` runs the same checks in one of two modes and always says which:
//
//   live_ax     Needs the Accessibility permission and YAP_TEST_ACTIVATE_UI=1, so a Mac set aside for
//               tests. Controls are read and pressed from outside through AXUIElement, shortcuts are real
//               key events, and Yap's own Cmd+V pastes into a focused NSTextView. Takes over the screen.
//   otherwise   Nothing shows and nothing takes focus. Yap's real windows open but are transparent, Yap
//               reads and presses its own controls, and an NSTextView in this process reads a private
//               pasteboard when told to instead of receiving Cmd+V.
import AppKit
import ApplicationServices
import AVFoundation

typealias JSON = [String: Any]

struct Failure: Error, CustomStringConvertible {
    let description: String
    init(_ description: String) { self.description = description }
}

func milliseconds() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e6 }

func poll(_ timeout: Double = 5, every interval: Double = 0.02, _ condition: () throws -> Bool) rethrows -> Bool {
    let end = milliseconds() + timeout * 1000
    while milliseconds() < end {
        if try condition() { return true }
        Thread.sleep(forTimeInterval: interval)
    }
    return try condition()
}

func encode(_ value: Any, pretty: Bool = false) -> Data {
    (try? JSONSerialization.data(withJSONObject: value, options: pretty ? [.prettyPrinted, .sortedKeys] : [.sortedKeys]))
        ?? Data("{}".utf8)
}

// MARK: - Unix sockets

func unixSocket(_ path: String, _ use: (Int32, UnsafePointer<sockaddr>, socklen_t) -> Int32) throws -> Int32 {
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { throw Failure("socket path too long: \(path)") }
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
    let fd = socket(AF_UNIX, SOCK_STREAM, 0)
    var on: Int32 = 1
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
    let status = withUnsafePointer(to: &address) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { use(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
    guard status == 0 else {
        close(fd)
        throw Failure("\(path): \(String(cString: strerror(errno)))")
    }
    return fd
}

func readLine(_ fd: Int32) -> Data? {
    var line = Data()
    var chunk = [UInt8](repeating: 0, count: 65_536)
    while line.last != UInt8(ascii: "\n") {
        let count = read(fd, &chunk, chunk.count)
        guard count > 0 else { return line.isEmpty ? nil : line }
        line.append(contentsOf: chunk[..<count])
    }
    return line
}

func writeAll(_ fd: Int32, _ data: Data) {
    data.withUnsafeBytes { raw in
        var offset = 0
        while offset < raw.count {
            let count = write(fd, raw.baseAddress! + offset, raw.count - offset)
            if count <= 0 { return }
            offset += count
        }
    }
}

// MARK: - Paste target

/// A real NSTextView that pastes from `pasteboard`. Yap tells it to over a socket when it can't press
/// Cmd+V. Also seeds and reads that pasteboard, and can fight Yap for it.
final class PasteTarget {
    enum Contention: String {
        case none
        /// Copies something else right after reading the paste, as a busy clipboard manager might.
        case afterPaste = "after_paste"
        /// Takes the pasteboard between Yap's write and the paste.
        case beforePaste = "before_paste"
    }

    static let contender = "copied by another app"
    let pasteboard: NSPasteboard
    let view: NSTextView
    private(set) var pastes: [String] = []
    private var contention = Contention.none

    init(pasteboard: NSPasteboard) {
        self.pasteboard = pasteboard
        view = NSTextView(frame: NSRect(x: 0, y: 0, width: 440, height: 160))
        view.isRichText = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.setAccessibilityLabel("Paste target")
    }

    func paste() {
        let before = (view.string as NSString).length
        let read = view.readSelection(from: pasteboard, type: .string)
        if contention == .afterPaste { copyAsContender() }
        guard read else { return }
        let end = view.selectedRange().location
        let added = (view.string as NSString).length - before
        pastes.append((view.string as NSString).substring(with: NSRange(location: end - added, length: added)))
    }

    private func copyAsContender() {
        pasteboard.clearContents()
        pasteboard.setString(Self.contender, forType: .string)
    }

    func reset(before: String, after: String) {
        view.string = before + after
        view.setSelectedRange(NSRange(location: (before as NSString).length, length: 0))
        pastes = []
    }

    /// Several types at once, because restoring only the plain text would lose a user's formatting.
    func setClipboard(_ text: String?, rich: Bool) {
        pasteboard.clearContents()
        guard let text else { return }
        let item = NSPasteboardItem()
        item.setString(text, forType: .string)
        if rich {
            item.setString("<b>\(text)</b>", forType: .html)
            item.setData(Data([0, 1, 2, 255]), forType: NSPasteboard.PasteboardType("io.github.mohiwalla.yap.test-data"))
        }
        pasteboard.writeObjects([item])
    }

    /// Every type and its bytes, to compare before and after.
    func clipboard() -> JSON {
        let items = (pasteboard.pasteboardItems ?? []).map { item in
            item.types.reduce(into: JSON()) { $0[$1.rawValue] = item.data(forType: $1)?.base64EncodedString() ?? "" }
        }
        return ["text": pasteboard.string(forType: .string) ?? NSNull(), "items": items]
    }

    private func contend(_ mode: Contention) {
        contention = mode
        guard mode == .beforePaste else { return }
        // Poll for Yap's write, which it marks as transient, then take the pasteboard before it pastes.
        let count = pasteboard.changeCount
        func watch(_ remaining: Int) {
            guard remaining > 0, contention == .beforePaste else { return }
            if pasteboard.changeCount != count {
                copyAsContender()
                contention = .none
                return
            }
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.001) { watch(remaining - 1) }
        }
        watch(20_000)
    }

    func handle(_ request: JSON) -> JSON {
        switch request["op"] as? String {
        case "reset": reset(before: request["before"] as? String ?? "", after: request["after"] as? String ?? "")
        case "get": return ["document": view.string, "pastes": pastes]
        case "set_clipboard": setClipboard(request["text"] as? String, rich: request["rich"] as? Bool ?? false)
        case "clipboard": return clipboard()
        case "contend":
            guard let mode = Contention(rawValue: request["mode"] as? String ?? "none") else { return ["error": "mode"] }
            contend(mode)
        default: return ["error": "unknown op"]
        }
        return ["ok": true]
    }

    /// Serves one request per connection. AppKit work happens on the main thread.
    func listen(at path: String) throws {
        unlink(path)
        let listener = try unixSocket(path) { fd, address, size in
            bind(fd, address, size) == 0 && Darwin.listen(fd, 16) == 0 ? 0 : -1
        }
        chmod(path, 0o600)
        Thread.detachNewThread {
            while true {
                let client = accept(listener, nil, nil)
                guard client >= 0 else { continue }
                if let line = readLine(client) {
                    if line == Data("paste\n".utf8) {
                        DispatchQueue.main.sync { self.paste() }
                    } else if let request = try? JSONSerialization.jsonObject(with: line) as? JSON {
                        let reply = DispatchQueue.main.sync { self.handle(request) }
                        writeAll(client, encode(reply) + Data("\n".utf8))
                    }
                }
                close(client)
            }
        }
    }
}

// MARK: - Yap

/// A running Yap with its own data directory, driven through its control socket.
final class YapProcess {
    let process = Process()
    let dataDir: URL
    private let socketPath: String
    private let eventLog: URL

    init(binary: String, workDir: URL, environment: [String: String]) throws {
        dataDir = workDir.appendingPathComponent("data")
        eventLog = workDir.appendingPathComponent("events.jsonl")
        let control = workDir.appendingPathComponent("ctl")
        socketPath = control.appendingPathComponent("control.sock").path
        try FileManager.default.createDirectory(at: control, withIntermediateDirectories: true)
        process.executableURL = URL(fileURLWithPath: binary)
        process.environment = ProcessInfo.processInfo.environment.merging([
            "YAP_DATA_DIR": dataDir.path,
            "YAP_TEST_CONTROL_DIR": control.path,
            "YAP_TEST_EVENT_LOG": eventLog.path,
        ]) { $1 }.merging(environment) { $1 }
        let log = workDir.appendingPathComponent("yap.log")
        FileManager.default.createFile(atPath: log.path, contents: nil)
        process.standardError = try FileHandle(forWritingTo: log)
        process.standardOutput = FileHandle.nullDevice
        try process.run()
        guard poll(15, { events().contains { $0["event"] as? String == "app_ready" } }) else {
            process.terminate()
            throw Failure("Yap didn't report app_ready within 15 s")
        }
    }

    func events() -> [JSON] {
        guard let text = try? String(contentsOf: eventLog, encoding: .utf8) else { return [] }
        return text.split(separator: "\n").compactMap {
            try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? JSON
        }
    }

    func send(_ command: JSON) throws -> JSON {
        let fd = try unixSocket(socketPath, connect)
        defer { close(fd) }
        writeAll(fd, encode(command) + Data("\n".utf8))
        guard let line = readLine(fd), let reply = try JSONSerialization.jsonObject(with: line) as? JSON else {
            throw Failure("no reply to \(command["cmd"] ?? "?")")
        }
        guard reply["ok"] as? Bool == true else {
            throw Failure("\(command["cmd"] ?? "?"): \(reply["error"] ?? "failed")")
        }
        return reply
    }

    func config() throws -> JSON {
        let data = try Data(contentsOf: dataDir.appendingPathComponent("config.json"))
        return try JSONSerialization.jsonObject(with: data) as? JSON ?? [:]
    }

    /// Runs `trigger` and returns the data of the next `event`.
    func event(_ name: String, timeout: Double = 20, after trigger: () throws -> Void) throws -> JSON {
        let seen = events().count
        try trigger()
        var found: JSON?
        _ = poll(timeout, every: 0.01) {
            found = events().dropFirst(seen).first { $0["event"] as? String == name }?["data"] as? JSON
            return found != nil
        }
        guard let found else { throw Failure("no \(name) event within \(Int(timeout)) s") }
        return found
    }
}

// MARK: - Reading Yap's controls

typealias Node = [String: String]

extension Dictionary where Key == String, Value == String {
    /// Everything a person or a screen reader could know this control by.
    var names: [String] { ["title", "label", "labeled_by", "placeholder", "help"].compactMap { self[$0] } }
}

protocol Controls {
    /// Title of the open window and its controls, breadth first.
    func window() throws -> (title: String, nodes: [Node])
    func press(_ name: String) throws
    func search(_ query: String) throws
}

/// Yap describing and pressing its own controls, for hosts without the Accessibility permission.
struct InProcessControls: Controls {
    let yap: YapProcess

    func window() throws -> (title: String, nodes: [Node]) {
        let reply = try yap.send(["cmd": "inspect_window"])
        return (reply["title"] as? String ?? "", reply["nodes"] as? [Node] ?? [])
    }

    func press(_ name: String) throws { _ = try yap.send(["cmd": "press", "label": name]) }
    func search(_ query: String) throws { _ = try yap.send(["cmd": "search", "query": query]) }
}

/// An ordinary Accessibility client in another process, like VoiceOver.
struct LiveAXControls: Controls {
    let app: AXUIElement

    init(pid: pid_t) { app = AXUIElementCreateApplication(pid) }

    private func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
    }

    private func text(_ element: AXUIElement, _ name: String) -> String? {
        switch attribute(element, name) {
        case let string as String: return string.isEmpty ? nil : string
        case let number as NSNumber: return number.stringValue
        default: return nil
        }
    }

    private func elements() throws -> [AXUIElement] {
        var windows: CFTypeRef?
        let status = AXUIElementCopyAttributeValue(app, kAXWindowsAttribute as CFString, &windows)
        guard status == .success else { throw Failure("AXWindows failed with \(status.rawValue)") }
        guard let first = (windows as? [AXUIElement])?.first(where: { text($0, kAXTitleAttribute) != nil }) else {
            throw Failure("no window is open")
        }
        var queue = [first]
        var next = 0
        while next < queue.count, queue.count < 1_500 {
            queue += attribute(queue[next], kAXChildrenAttribute) as? [AXUIElement] ?? []
            next += 1
        }
        return queue
    }

    private func describe(_ element: AXUIElement) -> Node {
        var node: Node = [:]
        for (key, name) in [
            ("role", kAXRoleAttribute), ("title", kAXTitleAttribute), ("label", kAXDescriptionAttribute),
            ("value", kAXValueAttribute), ("placeholder", kAXPlaceholderValueAttribute), ("help", kAXHelpAttribute),
        ] {
            node[key] = text(element, name)
        }
        if let ref = attribute(element, kAXTitleUIElementAttribute), CFGetTypeID(ref) == AXUIElementGetTypeID() {
            let titleElement = ref as! AXUIElement
            node["labeled_by"] = text(titleElement, kAXValueAttribute) ?? text(titleElement, kAXTitleAttribute)
        }
        return node
    }

    func window() throws -> (title: String, nodes: [Node]) {
        let nodes = try elements().map(describe)
        return (nodes.first?["title"] ?? "", nodes)
    }

    func press(_ name: String) throws {
        for element in try elements() where describe(element).names.contains(name) {
            if AXUIElementPerformAction(element, kAXPressAction as CFString) == .success { return }
        }
        throw Failure("nothing pressable is named \"\(name)\"")
    }

    func search(_ query: String) throws {
        guard let field = try elements().first(where: { describe($0)["role"] == kAXTextFieldRole }) else {
            throw Failure("no search field")
        }
        AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
        let status = AXUIElementSetAttributeValue(field, kAXValueAttribute as CFString, query as CFString)
        guard status == .success else { throw Failure("setting the search text failed with \(status.rawValue)") }
    }
}

// MARK: - UI suite

final class UISuite: @unchecked Sendable {
    private let options: [String: String]
    private let isTrusted = AXIsProcessTrusted()
    /// Whether this run may show windows, take focus and use the clipboard.
    private let mayTakeOver: Bool
    private var results: [JSON] = []
    private var yap: YapProcess!
    private var controls: Controls!
    private let target: PasteTarget
    private var window: NSWindow?
    private var usesLiveAX = false

    private let history = [
        ("2026-01-05_09-00-00", "Do not run --force without 3 backups at 10.30."),
        ("2026-01-05_09-01-00", "Let's meet on Wednesday."),
        ("2026-01-05_09-02-00", "And then deploy it."),
    ]
    // Function keys no Mac keyboard has, so neither the person at this Mac nor their own Yap is affected.
    private let holdKey: CGKeyCode = 105

    init(options: [String: String], target: PasteTarget, mayTakeOver: Bool) {
        self.options = options
        self.mayTakeOver = mayTakeOver
        self.target = target
    }

    private func option(_ name: String) throws -> String {
        guard let value = options[name] else { throw Failure("--\(name) is required") }
        return value
    }

    private func check(_ id: String, _ body: () throws -> String) {
        do {
            results.append(["id": id, "status": "passed", "detail": try body()])
        } catch {
            results.append(["id": id, "status": "failed", "detail": "\(error)"])
        }
        let last = results[results.count - 1]
        print("  \(last["status"]!)  \(id): \(last["detail"]!)")
    }

    private func require(_ condition: Bool, _ message: @autoclosure () -> String) throws {
        if !condition { throw Failure(message()) }
    }

    /// Waits for a window with this title, then for all these controls, and returns its nodes.
    private func expectWindow(_ title: String, showing names: [String]) throws -> [Node] {
        var last: (title: String, nodes: [Node]) = ("", [])
        var missing = names
        let found = poll(6, every: 0.1) {
            guard let window = try? controls.window(), window.title == title else { return false }
            last = window
            let present = Set(window.nodes.flatMap { $0.names + [$0["value"]].compactMap { $0 } })
            missing = names.filter { !present.contains($0) }
            return missing.isEmpty
        }
        try require(found, last.title.isEmpty ? "no window titled \(title)" : "\(title) is missing \(missing)")
        return last.nodes
    }

    func run() throws -> Bool {
        let workDir = URL(fileURLWithPath: try option("work-dir"))
        let binary = try option("binary"), wav = try option("wav"), cloud = try option("cloud-url")
        let data = workDir.appendingPathComponent("data")
        try seed(data)

        // Yap needs the permission too: without it, Yap can't press Cmd+V or watch for shortcuts.
        // Whether it has it depends on how macOS attributes a child process, so ask Yap itself.
        var environment = [
            "YAP_SPEECH_ENDPOINT": cloud + "/s3web/prod/streaming/channel",
            "YAP_UPDATE_API_URL": cloud + "/releases/latest",
            "YAP_TEST_AUDIO_WAV": wav,
        ]
        if !mayTakeOver {
            environment["YAP_TEST_PASTEBOARD"] = target.pasteboard.name.rawValue
            try FileManager.default.createDirectory(at: workDir.appendingPathComponent("ctl"), withIntermediateDirectories: true)
            try target.listen(at: workDir.appendingPathComponent("ctl/paste-target.sock").path)
        }
        yap = try YapProcess(binary: binary, workDir: workDir, environment: environment)
        defer { stop() }
        let appTrusted = try yap.send(["cmd": "status"])["ax_trusted"] as? Bool ?? false
        guard !mayTakeOver || appTrusted else {
            throw Failure("this driver has the Accessibility permission but Yap doesn't, so Yap couldn't paste")
        }
        usesLiveAX = mayTakeOver
        controls = usesLiveAX ? LiveAXControls(pid: yap.process.processIdentifier) : InProcessControls(yap: yap)

        windowChecks()
        dictationChecks(wav: wav)
        check("window.close") {
            _ = try yap.send(["cmd": "open_window", "tab": "about"])
            _ = try expectWindow("About", showing: [])
            _ = try yap.event("window_closed", timeout: 5) { _ = try yap.send(["cmd": "close_window"]) }
            let status = try yap.send(["cmd": "status"])
            try require(status["window"] is NSNull, "still open: \(status["window"] ?? "")")
            return "Yap kept running in the menu bar with no window"
        }
        check("app.quit") {
            _ = try yap.send(["cmd": "quit"])
            try require(poll(5) { !yap.process.isRunning }, "still running after 5 s")
            try require(yap.process.terminationReason == .exit && yap.process.terminationStatus == 0,
                        "exited with \(yap.process.terminationStatus)")
            return "clean exit"
        }
        try report()
        return !results.contains { $0["status"] as? String != "passed" }
    }

    private func seed(_ data: URL) throws {
        let folder = data.appendingPathComponent("history")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        for (id, text) in history {
            try Data(text.utf8).write(to: folder.appendingPathComponent("\(id).txt"))
        }
        let config: JSON = [
            "pushToTalk": ["keyCode": Int(holdKey), "modifiers": 0, "isModifierOnly": false],
            "handsFree": ["keyCode": 107, "modifiers": 0, "isModifierOnly": false],
            "pasteLast": ["keyCode": 113, "modifiers": 3, "isModifierOnly": false],
            "muteMediaWhileDictating": false, "offlineFallbackEnabled": false,
        ]
        try encode(config).write(to: data.appendingPathComponent("config.json"))
    }

    // MARK: Windows

    private func windowChecks() {
        check("onboarding.first_run") {
            let nodes = try expectWindow("Welcome to Yap", showing: ["Microphone", "Accessibility", "Settings…"])
            return "\(nodes.count) elements, both permission rows shown"
        }
        check("onboarding.finish") {
            let names = try controls.window().nodes.flatMap(\.names)
            let button = names.contains("Start Using Yap") ? "Start Using Yap" : "Skip for Now"
            try controls.press(button)
            try require(poll(3) { (try? yap.send(["cmd": "status"])["window"] is NSNull) == true }, "window didn't close")
            try require(try yap.send(["cmd": "status"])["onboarding_completed"] as? Bool == true, "completion not saved")
            return "pressed \"\(button)\""
        }
        check("history.rows") {
            _ = try yap.send(["cmd": "open_window", "tab": "history"])
            let nodes = try expectWindow("History", showing: ["History", "Models", "Settings", "About"] + history.map(\.1))
            try require(nodes.contains { $0["role"] == kAXTextFieldRole }, "no search field")
            return "4 tabs, a search field and \(history.count) rows"
        }
        check("history.search") {
            try controls.search("dply")
            var shown: [String] = []
            let filtered = poll(3) {
                let values = (try? controls.window().nodes.compactMap { $0["value"] }) ?? []
                shown = history.map(\.1).filter(values.contains)
                return shown == ["And then deploy it."]
            }
            try require(filtered, "\"dply\" shows \(shown)")
            try controls.search("")
            return "\"dply\" leaves only \"And then deploy it.\""
        }
        check("tabs.models") {
            try controls.press("Models")
            _ = try expectWindow("Models", showing: [])
            let text = try controls.window().nodes.flatMap { $0.names + [$0["value"]].compactMap { $0 } }.joined(separator: "\n")
            let models = ["Yap Cloud", "Cohere Transcribe 2.0 Nano", "Parakeet Ultra", "Apple Speech"]
            let missing = models.filter { !text.contains($0) }
            try require(missing.isEmpty, "missing \(missing)")
            return "lists \(models.joined(separator: ", "))"
        }
        check("tabs.settings.confirm_delete") {
            try controls.press("Settings")
            _ = try expectWindow("Settings", showing: ["Confirm before deleting"])
            func saved() -> Bool? { (try? yap.config())?["confirmDelete"] as? Bool }
            try controls.press("Confirm before deleting")
            try require(poll(3) { saved() == false }, "unchecking wasn't saved: \(String(describing: saved()))")
            try controls.press("Confirm before deleting")
            try require(poll(3) { saved() == true }, "checking again wasn't saved")
            return "toggled off and on, saved to config.json both times"
        }
        check("tabs.settings.refresh_microphones") {
            _ = try expectWindow("Settings", showing: ["Refresh microphones"])
            try controls.press("Refresh microphones")
            _ = try expectWindow("Settings", showing: ["Refresh microphones"])
            return "pressed"
        }
        check("tabs.about.update_check") {
            try controls.press("About")
            _ = try expectWindow("About", showing: ["Check for Updates"])
            try controls.press("Check for Updates")
            _ = try expectWindow("About", showing: ["You're up to date"])
            return "checked the mock release server and reported no update"
        }
        check("tabs.history_again") {
            try controls.press("History")
            _ = try expectWindow("History", showing: history.map(\.1))
            return "rows are back after visiting every tab"
        }
    }

    // MARK: Dictation

    private func dictationChecks(wav: String) {
        _ = try? yap.send(["cmd": "close_window"])
        if usesLiveAX { showTargetWindow() }
        let clipboard = "clipboard before dictation"

        check("dictation.paste_into_text_view") {
            let before = onMain { () -> Data in
                target.reset(before: "said that", after: "")
                target.setClipboard(clipboard, rich: true)
                return encode(target.clipboard())
            }
            if !usesLiveAX {
                _ = try yap.send(["cmd": "set_context", "before": "said that", "after": ""])
            }
            let done = try yap.event("paste_done") { try dictate(wav) }
            _ = try? yap.send(["cmd": "set_context"])
            try require(done["pasted"] as? Bool == true, "Yap reports that nothing took the paste")
            let document = onMain { target.view.string }
            try require(document == "said that and then deploy it.", "the text view holds \"\(document)\"")
            let expected = usesLiveAX ? "live_ax" : "simulated_context"
            try require(done["smart_context"] as? String == expected, "context came from \(done["smart_context"] ?? "?")")
            let after = onMain { encode(target.clipboard()) }
            try require(after == before, "clipboard contents changed")
            let latency = (done["release_to_paste_ms"] as? Double).map { String(format: "%.0f ms", $0) } ?? "?"
            return "\"\(document)\", rich clipboard restored, release to paste \(latency)"
        }
        check("dictation.history_keeps_original") {
            var latest: String?
            let found = poll(3) {
                latest = ((try? yap.send(["cmd": "history"])["entries"]) as? [JSON])?.first?["text"] as? String
                return latest == "And then deploy it."
            }
            try require(found, "newest entry is \(latest ?? "missing")")
            return "stored without the spacing and case change"
        }
    }

    private func dictate(_ wav: String) throws {
        if usesLiveAX {
            // Real key events, through the window server to Yap's event tap.
            _ = try yap.event("record_start", timeout: 6) { postKey(holdKey, down: true) }
            postKey(holdKey, down: false)
        } else {
            _ = try yap.send(["cmd": "start_recording", "mode": "hold", "wav": wav])
            _ = try yap.send(["cmd": "stop_recording"])
        }
    }

    private func postKey(_ key: CGKeyCode, down: Bool) {
        let event = CGEvent(keyboardEventSource: CGEventSource(stateID: .hidSystemState), virtualKey: key, keyDown: down)
        event?.flags = []
        event?.post(tap: .cghidEventTap)
    }

    private func showTargetWindow() {
        onMain {
            let window = NSWindow(contentRect: target.view.frame, styleMask: [.titled], backing: .buffered, defer: false)
            window.title = "Yap paste target"
            window.contentView = target.view
            window.center()
            // Cmd+V reaches a text view through the Edit menu.
            let menu = NSMenu(), item = NSMenuItem(), edit = NSMenu(title: "Edit")
            edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
            item.submenu = edit
            menu.addItem(item)
            NSApp.mainMenu = menu
            NSApp.setActivationPolicy(.regular)
            window.makeKeyAndOrderFront(nil)
            window.makeFirstResponder(target.view)
            NSApp.activate(ignoringOtherApps: true)
            self.window = window
        }
        _ = poll(3) { onMain { window?.isKeyWindow == true } }
    }

    private func onMain<T>(_ body: () -> T) -> T { DispatchQueue.main.sync(execute: body) }

    // MARK: Report

    private func stop() {
        guard yap.process.isRunning else { return }
        yap.process.terminate()
        if !poll(3, { !yap.process.isRunning }) { kill(yap.process.processIdentifier, SIGKILL) }
    }

    private func report() throws {
        let reason = isTrusted
            ? "it takes over the screen, which needs YAP_TEST_ACTIVATE_UI=1"
            : "it needs the Accessibility permission, which this process doesn't have"
        let missing: [JSON] = usesLiveAX ? [] : [
            "live_ax_tree", "real_cmd_v_paste", "global_shortcut_event_tap", "live_cursor_context",
        ].map { ["id": $0, "reason": reason] }
        let report: JSON = [
            "platform": "macos",
            "suite": "ui",
            "mode": usesLiveAX ? "live_native" : "headless_ci_native",
            "ui_mode": usesLiveAX ? "live_ax" : isTrusted ? "appkit_window_invisible" : "appkit_window_without_ax_tcc",
            "ax_trusted": isTrusted,
            "windows": usesLiveAX ? "visible" : "real but transparent",
            "controls_mode": usesLiveAX ? "live_ax" : "in_process_appkit",
            "paste_mode": usesLiveAX ? "live_cmd_v" : "simulated_cmd_v",
            "context_mode": usesLiveAX ? "live_ax" : "simulated_context",
            "shortcut_mode": usesLiveAX ? "live_key_events" : "control_socket",
            "audio_mode": "injected_wav_fixture",
            "not_run": missing,
            "results": results,
        ]
        try encode(report, pretty: true).write(to: URL(fileURLWithPath: try option("output")))
    }
}

// MARK: - Commands

/// Reads one pid from stdin and prints the uptime in milliseconds when that process first had a window
/// on screen. The window list gives owners without any permission, and works for Yap builds without
/// test seams. The caller owns the process, so nothing here can outlive it.
func firstWindow() throws {
    print("ready")
    guard let line = Swift.readLine(), let pid = pid_t(line) else { throw Failure("expected a pid on stdin") }
    var seen = 0.0
    let shown = poll(20, every: 0.001) {
        let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [JSON] ?? []
        seen = milliseconds()
        return windows.contains { $0[kCGWindowOwnerPID as String] as? Int32 == pid }
    }
    guard shown else { throw Failure("no window within 20 s") }
    print(seen)
}

/// Exits with whatever started this, so that a killed runner leaves nothing behind.
func watchParent() -> DispatchSourceProcess? {
    let parent = getppid()
    guard parent > 1 else { return nil }
    let source = DispatchSource.makeProcessSource(identifier: parent, eventMask: .exit, queue: .global())
    source.setEventHandler { _exit(3) }
    source.resume()
    return source
}

func probe() -> JSON {
    var info = utsname()
    uname(&info)
    return [
        "ax_trusted": AXIsProcessTrusted(),
        "microphone_authorized": AVCaptureDevice.authorizationStatus(for: .audio) == .authorized,
        "microphones": AVCaptureDevice.DiscoverySession(
            deviceTypes: [.microphone, .external], mediaType: .audio, position: .unspecified
        ).devices.count,
        "screens": NSScreen.screens.count,
        "window_server": CGSessionCopyCurrentDictionary() != nil,
        "os": ProcessInfo.processInfo.operatingSystemVersionString,
        "arch": withUnsafeBytes(of: &info.machine) { String(cString: $0.bindMemory(to: CChar.self).baseAddress!) },
    ]
}

@main
struct MacUIDriver {
    @MainActor
    static func main() {
        setvbuf(stdout, nil, _IOLBF, 0)
        let parentWatch = watchParent()
        defer { withExtendedLifetime(parentWatch) {} }
        let arguments = Array(CommandLine.arguments.dropFirst())
        var options: [String: String] = [:]
        for index in stride(from: 1, to: arguments.count - 1, by: 2) where arguments[index].hasPrefix("--") {
            options[String(arguments[index].dropFirst(2))] = arguments[index + 1]
        }
        do {
            switch arguments.first {
            case "probe":
                print(String(decoding: encode(probe()), as: UTF8.self))
            case "first-window":
                try firstWindow()
            case "target":
                guard let socket = options["socket"], let name = options["pasteboard"] else {
                    throw Failure("target needs --socket and --pasteboard")
                }
                let app = NSApplication.shared
                app.setActivationPolicy(.prohibited)
                let target = PasteTarget(pasteboard: NSPasteboard(name: NSPasteboard.Name(name)))
                try target.listen(at: socket)
                print("ready")
                app.run()
            case "ui":
                runUI(options)
            default:
                throw Failure("usage: MacUIDriver probe | first-window | target | ui (see the top of the source)")
            }
        } catch {
            fputs("MacUIDriver: \(error)\n", stderr)
            exit(2)
        }
    }

    /// AppKit needs the main thread, so the checks run on another one.
    @MainActor
    private static func runUI(_ options: [String: String]) {
        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let mayTakeOver = AXIsProcessTrusted() && ProcessInfo.processInfo.environment["YAP_TEST_ACTIVATE_UI"] == "1"
        // Cmd+V always uses the real clipboard, so keep what was there.
        let pasteboard = mayTakeOver ? NSPasteboard.general : NSPasteboard(name: .init("yap.ui.\(getpid())"))
        let target = PasteTarget(pasteboard: pasteboard)
        nonisolated(unsafe) let clipboard = pasteboard
        nonisolated(unsafe) let saved = pasteboard.pasteboardItems?.map { item -> NSPasteboardItem in
            let copy = NSPasteboardItem()
            for type in item.types { item.data(forType: type).map { _ = copy.setData($0, forType: type) } }
            return copy
        } ?? []
        let suite = UISuite(options: options, target: target, mayTakeOver: mayTakeOver)
        Thread.detachNewThread {
            var status: Int32 = 2
            do {
                status = try suite.run() ? 0 : 1
            } catch {
                fputs("MacUIDriver: \(error)\n", stderr)
            }
            DispatchQueue.main.async {
                if mayTakeOver {
                    clipboard.clearContents()
                    clipboard.writeObjects(saved)
                } else {
                    clipboard.releaseGlobally()
                }
                exit(status)
            }
        }
        app.run()
    }
}
