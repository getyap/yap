import Foundation
import os

/// Opt-in seams for the automated suites in `testing/`. Each environment variable is read at most
/// once, on first use, and every seam is inert unless its variable is set.
public enum TestSeams {
    /// Non-empty value of an environment variable.
    public static func value(_ name: String) -> String? {
        guard let raw = getenv(name), raw.pointee != 0 else { return nil }
        return String(cString: raw)
    }

    /// `YAP_DATA_DIR`: replaces `~/Library/Application Support/Yap` and the standard `UserDefaults`.
    public static let dataDir: URL? = resolveDataDir(value("YAP_DATA_DIR"))

    public static func resolveDataDir(_ raw: String?) -> URL? {
        guard let raw, !raw.isEmpty else { return nil }
        return URL(fileURLWithPath: raw, isDirectory: true).standardizedFileURL
    }

    /// `YAP_TEST_CONTROL_DIR`: directory holding `control.sock`, through which a runner drives the app.
    public static let controlDir: String? = value("YAP_TEST_CONTROL_DIR")

    /// `YAP_TEST_PASTEBOARD`: a named pasteboard used instead of the user's clipboard. Cmd+V can't
    /// read a named pasteboard, so this also hands the paste to a simulated target process.
    public static let pasteboardName: String? = value("YAP_TEST_PASTEBOARD")

    /// An automated run: driven through a control directory, or started with `YAP_TEST_HEADLESS`.
    public static let isAutomated = controlDir != nil || value("YAP_TEST_HEADLESS") != nil

    /// Automated runs share a Mac with someone using it, so unless `YAP_TEST_ACTIVATE_UI=1` they show
    /// nothing: no menu bar or Dock icon, transparent windows and HUD, and they never take focus.
    public static let isInvisible = isAutomated && value("YAP_TEST_ACTIVATE_UI") != "1"

    /// Parses an `http(s)` override, ignoring anything that isn't a usable URL.
    public static func resolveURL(_ raw: String?, default fallback: URL) -> URL {
        guard let raw, let url = URL(string: raw), url.host != nil,
              url.scheme == "http" || url.scheme == "https"
        else { return fallback }
        return url
    }
}

// MARK: - Telemetry

/// Appends one JSON object per line: `{"ts_ms", "mono_ms", "event", "data"}`.
public final class TestEventSink: @unchecked Sendable {
    private let lock = NSLock()
    private let fd: Int32

    public init?(path: String) {
        fd = open(path, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC, 0o600)
        guard fd >= 0 else {
            fputs("yap: couldn't open YAP_TEST_EVENT_LOG at \(path)\n", stderr)
            return nil
        }
    }

    deinit { close(fd) }

    public func write(event: String, data: [String: Any]) {
        let line: [String: Any] = [
            "ts_ms": Int((Date().timeIntervalSince1970 * 1000).rounded()),
            "mono_ms": Double(DispatchTime.now().uptimeNanoseconds) / 1e6,
            "event": event,
            "data": data,
        ]
        guard var bytes = try? JSONSerialization.data(withJSONObject: line, options: [.sortedKeys]) else { return }
        bytes.append(UInt8(ascii: "\n"))
        lock.lock()
        defer { lock.unlock() }
        bytes.withUnsafeBytes { _ = Darwin.write(fd, $0.baseAddress!, $0.count) }
    }
}

public enum TestTelemetry {
    private static let sink: TestEventSink? = TestSeams.value("YAP_TEST_EVENT_LOG").flatMap { TestEventSink(path: $0) }

    public static var isEnabled: Bool { sink != nil }

    /// `data` is only evaluated when `YAP_TEST_EVENT_LOG` is set.
    public static func emit(event: String, data: @autoclosure () -> [String: Any] = [:]) {
        guard let sink else { return }
        sink.write(event: event, data: data())
    }
}

// MARK: - Faults

public enum TestFault: String, CaseIterable, Sendable {
    /// The input device disappears halfway through the recording.
    case micDisconnect = "mic_disconnect"
    /// Core Audio never returns from opening the device.
    case micStall = "mic_stall"
    case permissionDenied = "permission_denied"
    /// Another app takes the clipboard between Yap's write and the paste.
    case clipboardBusy = "clipboard_busy"
    case modelCorrupt = "model_corrupt"
    /// No focused app accepts the paste.
    case pasteUnavailable = "paste_unavailable"
}

public enum TestFaults {
    /// True only when a run can inject faults, so the checks below cost normal users one Bool.
    private static let isAvailable = TestSeams.controlDir != nil || TestSeams.value("YAP_TEST_FAULT") != nil
    private static let active = OSAllocatedUnfairLock(
        initialState: Set((try? parse(TestSeams.value("YAP_TEST_FAULT") ?? "")) ?? [])
    )

    public struct UnknownFault: LocalizedError, Equatable {
        public let name: String
        public var errorDescription: String? { "Unknown fault \"\(name)\"" }
    }

    /// Comma-separated fault names. Empty or `none` means no faults; a typo throws rather than
    /// letting a fault test pass without its fault.
    public static func parse(_ list: String) throws -> Set<TestFault> {
        var result = Set<TestFault>()
        for part in list.split(separator: ",") {
            let name = part.trimmingCharacters(in: .whitespaces)
            if name.isEmpty || name == "none" { continue }
            guard let fault = TestFault(rawValue: name) else { throw UnknownFault(name: name) }
            result.insert(fault)
        }
        return result
    }

    public static func set(_ faults: Set<TestFault>) {
        active.withLock { $0 = faults }
    }

    public static var current: Set<TestFault> {
        active.withLock { $0 }
    }

    /// Whether `fault` should happen here and now. Logs `fault_injected` when it does.
    public static func trips(_ fault: TestFault) -> Bool {
        guard isAvailable, active.withLock({ $0.contains(fault) }) else { return false }
        TestTelemetry.emit(event: "fault_injected", data: ["fault": fault.rawValue])
        return true
    }
}

// MARK: - Injected audio

public enum TestAudio {
    public enum WAVError: LocalizedError, Equatable {
        case notWAV
        case unsupportedFormat

        public var errorDescription: String? {
            switch self {
            case .notWAV: return "Not a readable WAV file."
            case .unsupportedFormat: return "Test audio must be 16 kHz mono 16-bit PCM."
            }
        }
    }

    private static let isAvailable = TestSeams.controlDir != nil || TestSeams.value("YAP_TEST_AUDIO_WAV") != nil
    private static let path = OSAllocatedUnfairLock(initialState: TestSeams.value("YAP_TEST_AUDIO_WAV"))

    /// WAV fed to the recorder in place of the microphone, or nil to use the microphone.
    public static var wavPath: String? {
        isAvailable ? path.withLock { $0 } : nil
    }

    public static func setWAVPath(_ newPath: String?) {
        path.withLock { $0 = newPath }
    }

    public static func loadWAV(at path: String) throws -> [Int16] {
        try decodeWAV(Data(contentsOf: URL(fileURLWithPath: path)))
    }

    public static func decodeWAV(_ data: Data) throws -> [Int16] {
        let bytes = [UInt8](data)
        func u16(_ at: Int) -> Int { Int(bytes[at]) | Int(bytes[at + 1]) << 8 }
        func u32(_ at: Int) -> Int { u16(at) | u16(at + 2) << 16 }
        func tag(_ at: Int) -> String { String(decoding: bytes[at..<(at + 4)], as: UTF8.self) }

        guard bytes.count >= 12, tag(0) == "RIFF", tag(8) == "WAVE" else { throw WAVError.notWAV }
        var offset = 12
        var isSupported = false
        while offset + 8 <= bytes.count {
            let id = tag(offset)
            let body = offset + 8
            let size = min(u32(offset + 4), bytes.count - body)
            if id == "fmt ", size >= 16 {
                isSupported = u16(body) == 1 && u16(body + 2) == 1 && u32(body + 4) == 16_000 && u16(body + 14) == 16
            } else if id == "data" {
                guard isSupported else { throw WAVError.unsupportedFormat }
                return stride(from: body, to: body + size - 1, by: 2).map { Int16(truncatingIfNeeded: u16($0)) }
            }
            offset = body + size + (size & 1)
        }
        throw WAVError.notWAV
    }
}
