import AppKit
import Foundation
import YapCore

// App-side halves of the opt-in test seams in `YapCore/TestSeams.swift`. Nothing here is created
// unless its environment variable is set.

extension NSPasteboard {
    /// The user's clipboard, or the `YAP_TEST_PASTEBOARD` named pasteboard so tests leave it alone.
    static var yap: NSPasteboard {
        guard let name = TestSeams.pasteboardName else { return .general }
        return NSPasteboard(name: NSPasteboard.Name(name))
    }
}

private func unixAddress(_ path: String) -> sockaddr_un? {
    var address = sockaddr_un()
    address.sun_family = sa_family_t(AF_UNIX)
    let bytes = Array(path.utf8)
    guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { return nil }
    withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
    return address
}

private func withSockaddr<T>(_ address: sockaddr_un, _ body: (UnsafePointer<sockaddr>, socklen_t) -> T) -> T {
    withUnsafePointer(to: address) {
        $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { body($0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
    }
}

/// Stands in for Cmd+V when pasting through a named pasteboard: tells another process, listening on
/// `paste-target.sock`, to read it. The pasteboard exchange is real; the keystroke is not.
struct SimulatedPasteTarget: Sendable {
    private let socketPath: String

    static let shared: SimulatedPasteTarget? = {
        guard TestSeams.pasteboardName != nil, let dir = TestSeams.controlDir else { return nil }
        return SimulatedPasteTarget(socketPath: dir + "/paste-target.sock")
    }()

    /// Off the main thread, which has to serve the pasteboard text while the target reads it.
    func sendPaste() {
        DispatchQueue.global(qos: .userInitiated).async {
            guard let address = unixAddress(socketPath) else { return }
            let fd = socket(AF_UNIX, SOCK_STREAM, 0)
            guard fd >= 0 else { return }
            defer { close(fd) }
            guard withSockaddr(address, { connect(fd, $0, $1) }) == 0 else {
                fputs("yap: no simulated paste target is listening\n", stderr)
                return
            }
            _ = write(fd, "paste\n", 6)
        }
    }
}

/// Line-delimited JSON commands over `$YAP_TEST_CONTROL_DIR/control.sock`, one reply per line.
final class TestControlServer: Sendable {
    typealias Handler = @MainActor @Sendable (Data) async -> Data

    private let handler: Handler
    private let listener: Int32

    init?(directory: String, handler: @escaping Handler) {
        let path = directory + "/control.sock"
        guard let address = unixAddress(path) else {
            fputs("yap: YAP_TEST_CONTROL_DIR is too long for a Unix socket\n", stderr)
            return nil
        }
        try? FileManager.default.createDirectory(atPath: directory, withIntermediateDirectories: true)
        unlink(path)
        let fd = socket(AF_UNIX, SOCK_STREAM, 0)
        guard fd >= 0, withSockaddr(address, { bind(fd, $0, $1) }) == 0,
              chmod(path, 0o600) == 0, listen(fd, 8) == 0
        else {
            fputs("yap: couldn't open \(path): \(String(cString: strerror(errno)))\n", stderr)
            if fd >= 0 { close(fd) }
            return nil
        }
        self.handler = handler
        self.listener = fd
        Thread.detachNewThread { [self] in
            while true {
                let client = accept(listener, nil, nil)
                if client < 0 {
                    if errno == EINTR { continue }
                    return
                }
                Thread.detachNewThread { self.serve(client) }
            }
        }
    }

    private func serve(_ fd: Int32) {
        defer { close(fd) }
        var on: Int32 = 1
        setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        var pending = Data()
        var chunk = [UInt8](repeating: 0, count: 16_384)
        while true {
            let count = read(fd, &chunk, chunk.count)
            guard count > 0 else { return }
            pending.append(contentsOf: chunk[..<count])
            while let newline = pending.firstIndex(of: UInt8(ascii: "\n")) {
                let line = Data(pending[..<newline])
                pending = Data(pending[pending.index(after: newline)...])
                let reply = respond(to: line) + [UInt8(ascii: "\n")]
                let sent = reply.withUnsafeBytes { raw -> Bool in
                    var offset = 0
                    while offset < raw.count {
                        let n = write(fd, raw.baseAddress! + offset, raw.count - offset)
                        if n <= 0 { return false }
                        offset += n
                    }
                    return true
                }
                guard sent else { return }
            }
        }
    }

    private func respond(to line: Data) -> Data {
        final class Box: @unchecked Sendable { var data = Data() }
        let box = Box()
        let done = DispatchSemaphore(value: 0)
        Task { @MainActor [handler] in
            box.data = await handler(line)
            done.signal()
        }
        done.wait()
        return box.data
    }
}

/// Ends an automated run with whatever started it, even if that was killed. Otherwise an invisible Yap
/// would stay behind with nobody to notice it.
@MainActor
enum TestParentWatch {
    private static var source: DispatchSourceProcess?

    static func start() {
        let parent = getppid()
        guard parent > 1 else { return }
        let source = DispatchSource.makeProcessSource(identifier: parent, eventMask: .exit, queue: .global())
        source.setEventHandler { _exit(0) }
        source.resume()
        self.source = source
        // It may have gone before the watch began.
        if getppid() != parent { _exit(0) }
    }
}

/// Reads this process's own numbers for telemetry and the `status` command.
enum TestProcessInfo {
    static func memoryKB() -> (rss: Int, footprint: Int) {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        let status = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
            }
        }
        guard status == KERN_SUCCESS else { return (0, 0) }
        return (Int(info.resident_size) / 1024, Int(info.phys_footprint) / 1024)
    }

    static func threadCount() -> Int {
        var info = proc_taskinfo()
        let size = Int32(MemoryLayout<proc_taskinfo>.size)
        guard proc_pidinfo(getpid(), PROC_PIDTASKINFO, 0, &info, size) == size else { return 0 }
        return Int(info.pti_threadnum)
    }

    static func millisecondsSinceLaunch() -> Double {
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(getpid(), PROC_PIDTBSDINFO, 0, &info, size) == size else { return 0 }
        let started = Double(info.pbi_start_tvsec) + Double(info.pbi_start_tvusec) / 1e6
        return (Date().timeIntervalSince1970 - started) * 1000
    }
}

/// Reads and presses the app's own controls through `AXUIElement`. macOS lets a process query itself
/// without the Accessibility permission, so this works on headless hosts, but it is an in-process
/// check: it doesn't prove that another app could do the same.
@MainActor
enum TestAccessibilityTree {
    static func attribute(_ element: AXUIElement, _ name: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, name as CFString, &value) == .success ? value : nil
    }

    private static func text(_ element: AXUIElement, _ name: String) -> String? {
        switch attribute(element, name) {
        case let string as String: return string.isEmpty ? nil : string
        case let number as NSNumber: return number.stringValue
        default: return nil
        }
    }

    /// Breadth first, starting with the window itself.
    static func elements(titled title: String, limit: Int = 1_500) -> [AXUIElement] {
        let app = AXUIElementCreateApplication(getpid())
        let windows = attribute(app, kAXWindowsAttribute) as? [AXUIElement] ?? []
        var queue = windows.filter { text($0, kAXTitleAttribute) == title }
        var next = 0
        while next < queue.count, queue.count < limit {
            queue += attribute(queue[next], kAXChildrenAttribute) as? [AXUIElement] ?? []
            next += 1
        }
        return queue
    }

    static func describe(_ element: AXUIElement) -> [String: String] {
        var node: [String: String] = [:]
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
}
