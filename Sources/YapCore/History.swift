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

    private final class DayFormatterCache: @unchecked Sendable {
        static let shared = DayFormatterCache()
        private let lock = NSLock()
        private var sameYear: DateFormatter?
        private var otherYear: DateFormatter?

        func format(_ dayStart: Date, sameYear isSameYear: Bool, calendar: Calendar) -> String {
            lock.lock()
            defer { lock.unlock() }
            if isSameYear {
                let fmt = sameYear ?? {
                    let f = DateFormatter()
                    f.dateFormat = "EEEE, d MMMM"
                    sameYear = f
                    return f
                }()
                fmt.calendar = calendar
                fmt.locale = .current
                return fmt.string(from: dayStart)
            } else {
                let fmt = otherYear ?? {
                    let f = DateFormatter()
                    f.dateFormat = "EEEE, d MMMM yyyy"
                    otherYear = f
                    return f
                }()
                fmt.calendar = calendar
                fmt.locale = .current
                return fmt.string(from: dayStart)
            }
        }
    }

    private static func formatDay(_ dayStart: Date, sameYear: Bool, calendar: Calendar) -> String {
        DayFormatterCache.shared.format(dayStart, sameYear: sameYear, calendar: calendar)
    }

    /// Human section header: "Today", "Yesterday", or "Monday, 5 October" (with year if different).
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

        let sameYear = calendar.component(.year, from: dayStart) == calendar.component(.year, from: todayStart)
        return formatDay(dayStart, sameYear: sameYear, calendar: calendar)
    }

    /// Groups entries by day in a single O(N) pass, caching formatted day names per unique `dateKey`
    /// so large histories never repeatedly parse dates or allocate `DateFormatter`s.
    public static func groupByDay(
        _ entries: [HistoryEntry],
        relativeTo now: Date = Date(),
        calendar: Calendar = .current
    ) -> [(day: String, items: [HistoryEntry])] {
        var groups: [(day: String, items: [HistoryEntry])] = []
        var labelCache: [String: String] = [:]
        labelCache.reserveCapacity(64)

        for entry in entries {
            let key = entry.dateKey
            let label: String
            if let cached = labelCache[key] {
                label = cached
            } else {
                let computed = dayName(forDateKey: key, relativeTo: now, calendar: calendar)
                labelCache[key] = computed
                label = computed
            }
            if let lastIdx = groups.indices.last, groups[lastIdx].day == label {
                groups[lastIdx].items.append(entry)
            } else {
                groups.append((label, [entry]))
            }
        }
        return groups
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

    /// Returns the modification date of the history directory for cheap change detection.
    public static func directoryModificationDate(in directory: URL = AppPaths.historyDir()) -> Date? {
        (try? FileManager.default.attributesOfItem(atPath: directory.path)[.modificationDate]) as? Date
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
            throw NSError(domain: "YapHistory", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid history entry ID: \(id)"])
        }
        let fm = FileManager.default
        try fm.removeItem(at: directory.appendingPathComponent("\(id).txt"))
        try? fm.removeItem(at: directory.appendingPathComponent("\(id).wav"))
    }
}
