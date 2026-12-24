import AudioToolbox
import Foundation

/// One saved dictation entry (`<id>.txt` + `<id>.m4a` or legacy `<id>.wav`).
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
    /// 24 kbps AAC-LC at 16 kHz mono: ~10x smaller than uncompressed 256 kbps WAV
    /// while remaining transparent for speech playback and universally playable in `.m4a`.
    public static let aacBitRate: Int = 24_000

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

    /// Saves `<id>.m4a` (AAC compressed, falling back to `<id>.wav` if encoding fails) and `<id>.txt` atomically.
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
        let m4aURL = directory.appendingPathComponent("\(id).m4a")
        let tmpM4a = directory.appendingPathComponent(".\(id).m4a")
        let wavURL = directory.appendingPathComponent("\(id).wav")
        let txtURL = directory.appendingPathComponent("\(id).txt")
        let tmpTxt = directory.appendingPathComponent(".\(id).txt")

        // Write audio first so an entry is only listed once its text exists.
        let audioURL: URL
        if encodeM4A(samples: samples, sampleRate: Double(sampleRate), bitRate: aacBitRate, to: tmpM4a) {
            try fm.moveItem(at: tmpM4a, to: m4aURL)
            audioURL = m4aURL
        } else {
            try? fm.removeItem(at: tmpM4a)
            try AudioUtils.encodeWAV(samples: samples, sampleRate: sampleRate).write(to: wavURL, options: .atomic)
            audioURL = wavURL
        }

        try Data(text.utf8).write(to: tmpTxt, options: .atomic)
        try fm.moveItem(at: tmpTxt, to: txtURL)
        return HistoryEntry(id: id, text: text, audioURL: audioURL)
    }

    /// Encodes 16 kHz mono signed 16-bit PCM directly into a compact AAC `.m4a` file using AudioToolbox.
    @discardableResult
    public static func encodeM4A(
        samples: [Int16],
        sampleRate: Double = Double(HistoryStore.sampleRate),
        bitRate: Int = HistoryStore.aacBitRate,
        to url: URL
    ) -> Bool {
        guard !samples.isEmpty else { return false }
        try? FileManager.default.removeItem(at: url)

        var outputDesc = AudioStreamBasicDescription(
            mSampleRate: sampleRate,
            mFormatID: kAudioFormatMPEG4AAC,
            mFormatFlags: 0,
            mBytesPerPacket: 0,
            mFramesPerPacket: 1024,
            mBytesPerFrame: 0,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 0,
            mReserved: 0
        )

        var extFile: ExtAudioFileRef?
        let createStatus = ExtAudioFileCreateWithURL(
            url as CFURL,
            kAudioFileM4AType,
            &outputDesc,
            nil,
            AudioFileFlags.eraseFile.rawValue,
            &extFile
        )
        guard createStatus == noErr, let file = extFile else {
            try? FileManager.default.removeItem(at: url)
            return false
        }

        var audioFile: AudioFileID?
        var audioFileSize = UInt32(MemoryLayout<AudioFileID?>.size)
        if ExtAudioFileGetProperty(file, kExtAudioFileProperty_AudioFile, &audioFileSize, &audioFile) == noErr,
           let audioFile {
            // Avoid CoreAudio's default ~24 KB `free` atom padding on every short dictation clip.
            var reserveDuration: Float64 = 0
            _ = AudioFileSetProperty(
                audioFile,
                kAudioFilePropertyReserveDuration,
                UInt32(MemoryLayout<Float64>.size),
                &reserveDuration
            )
        }

        var clientDesc = AudioStreamBasicDescription(
            mSampleRate: sampleRate,
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsSignedInteger | kAudioFormatFlagIsPacked,
            mBytesPerPacket: 2,
            mFramesPerPacket: 1,
            mBytesPerFrame: 2,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 16,
            mReserved: 0
        )
        let clientStatus = ExtAudioFileSetProperty(
            file,
            kExtAudioFileProperty_ClientDataFormat,
            UInt32(MemoryLayout<AudioStreamBasicDescription>.size),
            &clientDesc
        )
        guard clientStatus == noErr else {
            ExtAudioFileDispose(file)
            try? FileManager.default.removeItem(at: url)
            return false
        }

        var converter: AudioConverterRef?
        var convSize = UInt32(MemoryLayout<AudioConverterRef?>.size)
        if ExtAudioFileGetProperty(file, kExtAudioFileProperty_AudioConverter, &convSize, &converter) == noErr,
           let converter {
            var targetBitRate = UInt32(bitRate)
            _ = AudioConverterSetProperty(
                converter,
                kAudioConverterEncodeBitRate,
                UInt32(MemoryLayout<UInt32>.size),
                &targetBitRate
            )
        }

        let writeStatus: OSStatus = samples.withUnsafeBytes { raw in
            guard let base = raw.baseAddress else { return kAudioFileInvalidChunkError }
            var bufList = AudioBufferList(
                mNumberBuffers: 1,
                mBuffers: AudioBuffer(
                    mNumberChannels: 1,
                    mDataByteSize: UInt32(raw.count),
                    mData: UnsafeMutableRawPointer(mutating: base)
                )
            )
            return ExtAudioFileWrite(file, UInt32(samples.count), &bufList)
        }

        let disposeStatus = ExtAudioFileDispose(file)
        guard writeStatus == noErr, disposeStatus == noErr else {
            try? FileManager.default.removeItem(at: url)
            return false
        }
        return true
    }

    /// Returns the modification date of the history directory for cheap change detection.
    public static func directoryModificationDate(in directory: URL = AppPaths.historyDir()) -> Date? {
        (try? FileManager.default.attributesOfItem(atPath: directory.path)[.modificationDate]) as? Date
    }

    /// Reads only the single newest entry (scans filenames only, reading 1 `.txt` file instead of all).
    public static func latest(in directory: URL = AppPaths.historyDir()) -> HistoryEntry? {
        let fm = FileManager.default
        guard let names = try? fm.contentsOfDirectory(atPath: directory.path) else {
            return nil
        }
        var newestID: String?
        var hasM4A = false
        for name in names where name.hasSuffix(".txt") {
            let id = String(name.dropLast(4))
            guard isValidID(id) else { continue }
            if let cur = newestID {
                if id > cur { newestID = id }
            } else {
                newestID = id
            }
        }
        guard let id = newestID else { return nil }
        let txtURL = directory.appendingPathComponent("\(id).txt")
        guard let text = try? String(contentsOf: txtURL, encoding: .utf8) else {
            return nil
        }
        let m4aURL = directory.appendingPathComponent("\(id).m4a")
        hasM4A = fm.fileExists(atPath: m4aURL.path)
        let audioURL = hasM4A ? m4aURL : directory.appendingPathComponent("\(id).wav")
        return HistoryEntry(id: id, text: text, audioURL: audioURL)
    }

    /// Lists every entry, newest first. Collects `.m4a` stems in the same directory scan so
    /// legacy `.wav` and new `.m4a` entries resolve with zero per-row `stat` calls.
    public static func list(in directory: URL = AppPaths.historyDir()) -> [HistoryEntry] {
        let fm = FileManager.default
        guard let names = try? fm.contentsOfDirectory(atPath: directory.path) else {
            return []
        }
        var txtIDs: [String] = []
        var m4aIDs = Set<String>()
        txtIDs.reserveCapacity(names.count / 2)
        for name in names {
            if name.hasSuffix(".txt") {
                let id = String(name.dropLast(4))
                if isValidID(id) { txtIDs.append(id) }
            } else if name.hasSuffix(".m4a") {
                let id = String(name.dropLast(4))
                if isValidID(id) { m4aIDs.insert(id) }
            }
        }
        txtIDs.sort(by: >)
        var entries: [HistoryEntry] = []
        entries.reserveCapacity(txtIDs.count)
        for id in txtIDs {
            let url = directory.appendingPathComponent("\(id).txt")
            guard let text = try? String(contentsOf: url, encoding: .utf8) else { continue }
            let ext = m4aIDs.contains(id) ? "m4a" : "wav"
            let audioURL = directory.appendingPathComponent("\(id).\(ext)")
            entries.append(HistoryEntry(id: id, text: text, audioURL: audioURL))
        }
        return entries
    }

    public static func delete(id: String, in directory: URL = AppPaths.historyDir()) throws {
        guard isValidID(id) else {
            throw NSError(domain: "YapHistory", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid history entry ID: \(id)"])
        }
        let fm = FileManager.default
        try fm.removeItem(at: directory.appendingPathComponent("\(id).txt"))
        try? fm.removeItem(at: directory.appendingPathComponent("\(id).m4a"))
        try? fm.removeItem(at: directory.appendingPathComponent("\(id).wav"))
    }
}
