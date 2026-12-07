import Foundation

/// One saved dictation entry (`<id>.txt` + `<id>.wav`).
public struct HistoryEntry: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let text: String
    public let audioURL: URL

    public init(id: String, text: String, audioURL: URL) {
        self.id = id
        self.text = text
        self.audioURL = audioURL
    }

    /// `2026-10-06`
    public var dateKey: String {
        String(id.prefix(10))
    }

    /// `14:03`
    public var timeString: String {
        guard id.count >= 16 else { return "" }
        let start = id.index(id.startIndex, offsetBy: 11)
        let end = id.index(id.startIndex, offsetBy: 16)
        return id[start..<end].replacingOccurrences(of: "-", with: ":")
    }

    /// Human section header matching fishpr: "Today", "Yesterday", or "Monday, 5 October" (with year if different).
    public func dayName(relativeTo now: Date = Date(), calendar: Calendar = .current) -> String {
        Self.dayName(forDateKey: dateKey, relativeTo: now, calendar: calendar)
    }

    public static func dayName(forDateKey dateKey: String, relativeTo now: Date = Date(), calendar: Calendar = .current) -> String {
        let parts = dateKey.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3,
              let dayDate = calendar.date(from: DateComponents(year: parts[0], month: parts[1], day: parts[2]))
        else {
            return dateKey
        }
        let todayStart = calendar.startOfDay(for: now)
        let dayStart = calendar.startOfDay(for: dayDate)
        let daysAgo = calendar.dateComponents([.day], from: dayStart, to: todayStart).day ?? 0
        if daysAgo == 0 { return "Today" }
        if daysAgo == 1 { return "Yesterday" }

        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.locale = .current
        let sameYear = calendar.component(.year, from: dayStart) == calendar.component(.year, from: todayStart)
        formatter.dateFormat = sameYear ? "EEEE, d MMMM" : "EEEE, d MMMM yyyy"
        return formatter.string(from: dayStart)
    }
}

public enum HistoryStore {
    public static let sampleRate: UInt32 = 16_000

    /// Validates IDs like `2026-10-06_14-03-22` or `2026-10-06_14-03-22-2`.
    public static func isValidID(_ id: String) -> Bool {
        let bytes = Array(id.utf8)
        guard bytes.count >= 19 else { return false }
        for i in 0..<19 {
            let c = bytes[i]
            switch i {
            case 4, 7, 13, 16:
                if c != UInt8(ascii: "-") { return false }
            case 10:
                if c != UInt8(ascii: "_") { return false }
            default:
                if c < UInt8(ascii: "0") || c > UInt8(ascii: "9") { return false }
            }
        }
        if bytes.count == 19 { return true }
        guard bytes[19] == UInt8(ascii: "-"), bytes.count > 20 else { return false }
        return bytes[20...].allSatisfy { $0 >= UInt8(ascii: "0") && $0 <= UInt8(ascii: "9") }
    }

    public static func makeID(for date: Date = Date(), calendar: Calendar = .current) -> String {
        let c = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        return String(
            format: "%04d-%02d-%02d_%02d-%02d-%02d",
            c.year ?? 1970, c.month ?? 1, c.day ?? 1,
            c.hour ?? 0, c.minute ?? 0, c.second ?? 0
        )
    }

    /// Saves `<id>.wav` and `<id>.txt` atomically. Returns the created entry.
    @discardableResult
    public static func save(
        text: String,
        samples: [Int16],
        in directory: URL = AppPaths.historyDir(),
        now: Date = Date()
    ) throws -> HistoryEntry {
        let fm = FileManager.default
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        let base = makeID(for: now)
        var n = 1
        var id = base
        while fm.fileExists(atPath: directory.appendingPathComponent("\(id).txt").path) {
            n += 1
            id = "\(base)-\(n)"
        }
        let wavURL = directory.appendingPathComponent("\(id).wav")
        let txtURL = directory.appendingPathComponent("\(id).txt")
        let tmpTxt = directory.appendingPathComponent(".\(id).txt")

        // Write audio first so an entry is only listed once its text exists.
        try AudioUtils.encodeWAV(samples: samples, sampleRate: sampleRate).write(to: wavURL, options: .atomic)
        try Data(text.utf8).write(to: tmpTxt, options: .atomic)
        try fm.moveItem(at: tmpTxt, to: txtURL)
        return HistoryEntry(id: id, text: text, audioURL: wavURL)
    }

    /// Lists every entry, newest first.
    public static func list(in directory: URL = AppPaths.historyDir()) -> [HistoryEntry] {
        let fm = FileManager.default
        guard let urls = try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil) else {
            return []
        }
        var entries: [HistoryEntry] = []
        for url in urls where url.pathExtension == "txt" {
            let id = url.deletingPathExtension().lastPathComponent
            guard isValidID(id),
                  let text = try? String(contentsOf: url, encoding: .utf8)
            else { continue }
            let wavURL = directory.appendingPathComponent("\(id).wav")
            entries.append(HistoryEntry(id: id, text: text, audioURL: wavURL))
        }
        entries.sort { $0.id > $1.id }
        return entries
    }

    public static func delete(id: String, in directory: URL = AppPaths.historyDir()) throws {
        guard isValidID(id) else {
            throw NSError(domain: "FishprHistory", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid history entry ID: \(id)"])
        }
        let fm = FileManager.default
        try fm.removeItem(at: directory.appendingPathComponent("\(id).txt"))
        try? fm.removeItem(at: directory.appendingPathComponent("\(id).wav"))
    }
}
