import AudioToolbox
import Foundation

/// One saved dictation entry (`<id>.txt` + `<id>.m4a` or legacy `<id>.wav`).
public struct HistoryEntry: Identifiable, Equatable, Hashable, Sendable {
    public let id: String
    public let text: String
    private let audio: Audio

    /// Listing History makes an entry for every file, but few recordings are ever played, so their URLs
    /// are only made when asked for.
    private enum Audio: Equatable, Sendable {
        case url(URL)
        case named(folder: URL, isM4A: Bool)
    }

    public init(id: String, text: String, audioURL: URL) {
        self.id = id
        self.text = text
        audio = .url(audioURL)
    }

    fileprivate init(id: String, text: String, folder: URL, isM4A: Bool) {
        self.id = id
        self.text = text
        audio = .named(folder: folder, isM4A: isM4A)
    }

    public var audioURL: URL {
        switch audio {
        case .url(let url):
            return url
        case .named(let folder, let isM4A):
            // `isDirectory: false` matters: without it Foundation stats the path to find out.
            return folder.appendingPathComponent(isM4A ? "\(id).m4a" : "\(id).wav", isDirectory: false)
        }
    }

    public static func == (a: HistoryEntry, b: HistoryEntry) -> Bool {
        a.id == b.id && a.text == b.text && (a.audio == b.audio || a.audioURL == b.audioURL)
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    /// `2026-10-06`
    public var dateKey: String {
        String(id.prefix(10))
    }

    /// `14:03`
    public var timeString: String {
        let utf8 = id.utf8
        guard utf8.count >= 16 else { return "" }
        return String(decoding: utf8.dropFirst(11).prefix(5).map { $0 == UInt8(ascii: "-") ? UInt8(ascii: ":") : $0 }, as: UTF8.self)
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
        var previousID = ""

        for entry in entries {
            // Neighbours almost always share a day: skip building the key and hashing it.
            if !groups.isEmpty, entry.id.utf8.prefix(10).elementsEqual(previousID.utf8.prefix(10)) {
                groups[groups.count - 1].items.append(entry)
                continue
            }
            previousID = entry.id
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
        var id = id
        return id.withUTF8 { isValidID(UnsafeRawBufferPointer($0)) }
    }

    private static func isValidID(_ bytes: UnsafeRawBufferPointer) -> Bool {
        guard bytes.count >= 19, bytes.count <= EntryName.maximumLength else { return false }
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

    /// One entry at a time. Encoding a long recording can outlast the short dictation after it, and the
    /// note about the newest entry has to be right whichever of them is done first.
    private static let saving = NSLock()

    /// Saves `<id>.m4a` (AAC compressed, falling back to `<id>.wav` if encoding fails) and `<id>.txt` atomically.
    @discardableResult
    public static func save(
        text: String,
        samples: [Int16],
        in directory: URL = AppPaths.historyDir(),
        now: Date = Date()
    ) throws -> HistoryEntry {
        saving.lock()
        defer { saving.unlock() }
        let fm = FileManager.default
        try fm.createDirectory(at: directory, withIntermediateDirectories: true)
        let folder = open(directory.path, O_RDONLY | O_CLOEXEC)
        defer { if folder >= 0 { close(folder) } }
        let newestBefore = LatestNote.read(folder)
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
        if let newestBefore, let saved = EntryName(id: id) {
            LatestNote.write(max(newestBefore, saved), folder)
        }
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
        var info = stat()
        guard stat(directory.path, &info) == 0 else { return nil }
        return Date(timeIntervalSince1970: Double(info.st_mtimespec.tv_sec) + Double(info.st_mtimespec.tv_nsec) / 1e9)
    }

    /// Reads only the single newest entry. Falls back to a full scan only if the newest `.txt` is
    /// unreadable or invalid UTF-8.
    public static func latest(in directory: URL = AppPaths.historyDir()) -> HistoryEntry? {
        let fast: HistoryEntry? = withDirectory(directory) { dir, fd in
            if let name = LatestNote.read(fd), let entry = entry(name, isM4A: nil, in: directory, fd: fd) {
                return entry
            }
            // From before the scan, so that a change during it counts as one.
            let changed = LatestNote.modified(fd)
            var newest: EntryName?
            forEachEntryFile(in: dir) { name in
                if name.isText, newest.map({ $0 < name }) ?? true { newest = name }
            }
            guard let newest, let entry = entry(newest, isM4A: nil, in: directory, fd: fd) else { return nil }
            LatestNote.write(newest, fd, as: changed)
            return entry
        }
        return fast ?? list(in: directory).first
    }

    /// Lists every entry, newest first. One directory scan resolves both transcripts and audio
    /// formats, so there are no per-entry `stat` calls; each entry costs one open/read/close.
    public static func list(in directory: URL = AppPaths.historyDir()) -> [HistoryEntry] {
        withDirectory(directory) { dir, fd in
            var names: [EntryName] = []
            forEachEntryFile(in: dir) { names.append($0) }
            // Newest first, and an entry's recording right before its text.
            names.sort(by: >)
            var texts: [(name: EntryName, isM4A: Bool)] = []
            texts.reserveCapacity(names.count / 2 + 1)
            for (i, name) in names.enumerated() where name.isText {
                texts.append((name, i > 0 && names[i - 1].isRecording(of: name)))
            }

            // Opening files dominates the cost, so large histories are split across four threads
            // (more made it slower on an M4: the extra ones contend in the kernel).
            let workers = texts.count >= 64 ? 4 : 1
            let all = texts
            return [HistoryEntry?](unsafeUninitializedCapacity: all.count) { entries, initialized in
                entries.initialize(repeating: nil)
                initialized = all.count
                nonisolated(unsafe) let slots = entries
                DispatchQueue.concurrentPerform(iterations: workers) { worker in
                    var buffer = ReadBuffer()
                    for index in stride(from: worker, to: all.count, by: workers) {
                        slots[index] = entry(all[index].name, isM4A: all[index].isM4A, in: directory, fd: fd, buffer: &buffer)
                    }
                }
            }.compactMap { $0 }
        } ?? []
    }

    // MARK: - Fast directory access

    /// `<id>.txt` or `<id>.m4a` in 48 bytes that compare like the ID as text, without allocating.
    private struct EntryName: Comparable {
        /// Longer than any ID Yap makes: the time, a dash and a 64-bit number.
        static let maximumLength = 47
        private static let text: UInt8 = 1, recording: UInt8 = 2

        /// The ID padded with zeros, then the kind of file.
        private var words: (UInt64, UInt64, UInt64, UInt64, UInt64, UInt64) = (0, 0, 0, 0, 0, 0)

        init(id: UnsafeRawBufferPointer, isText: Bool) {
            withUnsafeMutableBytes(of: &words) {
                $0.copyMemory(from: id)
                $0[Self.maximumLength] = isText ? Self.text : Self.recording
            }
        }

        init?(id: String) {
            guard isValidID(id) else { return nil }
            var id = id
            self = id.withUTF8 { EntryName(id: UnsafeRawBufferPointer($0), isText: true) }
        }

        private var kind: UInt8 { withUnsafeBytes(of: words) { $0[Self.maximumLength] } }
        var isText: Bool { kind == Self.text }

        func isRecording(of text: EntryName) -> Bool {
            var twin = text
            withUnsafeMutableBytes(of: &twin.words) { $0[Self.maximumLength] = Self.recording }
            return self == twin
        }

        /// The ID followed by zeros.
        func withBytes<T>(_ body: (UnsafeRawBufferPointer) -> T) -> T {
            var bytes = words
            return withUnsafeMutableBytes(of: &bytes) {
                $0[Self.maximumLength] = 0
                return body(UnsafeRawBufferPointer($0))
            }
        }

        var id: String {
            withBytes { bytes in String(decoding: bytes.prefix { $0 != 0 }, as: UTF8.self) }
        }

        static func == (a: EntryName, b: EntryName) -> Bool {
            a.words.0 == b.words.0 && a.words.1 == b.words.1 && a.words.2 == b.words.2
                && a.words.3 == b.words.3 && a.words.4 == b.words.4 && a.words.5 == b.words.5
        }

        static func < (a: EntryName, b: EntryName) -> Bool {
            if a.words.0 != b.words.0 { return a.words.0.bigEndian < b.words.0.bigEndian }
            if a.words.1 != b.words.1 { return a.words.1.bigEndian < b.words.1.bigEndian }
            if a.words.2 != b.words.2 { return a.words.2.bigEndian < b.words.2.bigEndian }
            if a.words.3 != b.words.3 { return a.words.3.bigEndian < b.words.3.bigEndian }
            if a.words.4 != b.words.4 { return a.words.4.bigEndian < b.words.4.bigEndian }
            return a.words.5.bigEndian < b.words.5.bigEndian
        }
    }

    /// Which entry is the newest, kept as an extended attribute of the folder, so that finding it at launch
    /// doesn't take a scan of every name. It holds the folder's modification time too, and counts only
    /// while that is still the same: any file added, removed or renamed since then changes it. Yap carries
    /// it over when it saves an entry.
    private enum LatestNote {
        private static let attribute = "io.github.mohiwalla.yap.latest"

        private struct Note {
            var modified: Modified
            var name: EntryName
        }

        struct Modified: Equatable {
            var seconds: Int
            var nanoseconds: Int
        }

        static func modified(_ fd: Int32) -> Modified? {
            var folder = stat()
            guard fstat(fd, &folder) == 0 else { return nil }
            return Modified(seconds: folder.st_mtimespec.tv_sec, nanoseconds: folder.st_mtimespec.tv_nsec)
        }

        static func read(_ fd: Int32) -> EntryName? {
            withUnsafeTemporaryAllocation(of: Note.self, capacity: 1) { note in
                let size = MemoryLayout<Note>.size
                guard fgetxattr(fd, attribute, note.baseAddress!, size, 0, 0) == size, note[0].modified == modified(fd),
                      note[0].name.isText, isValidID(note[0].name.id)
                else { return nil }
                return note[0].name
            }
        }

        static func write(_ name: EntryName, _ fd: Int32) {
            write(name, fd, as: modified(fd))
        }

        static func write(_ name: EntryName, _ fd: Int32, as modified: Modified?) {
            guard let modified else { return }
            var note = Note(modified: modified, name: name)
            _ = fsetxattr(fd, attribute, &note, MemoryLayout<Note>.size, 0, 0)
        }
    }

    private static func withDirectory<T>(_ directory: URL, _ body: (UnsafeMutablePointer<DIR>, Int32) -> T?) -> T? {
        guard let dir = opendir(directory.path) else { return nil }
        defer { closedir(dir) }
        return body(dir, dirfd(dir))
    }

    /// Visits every valid `<id>.txt` / `<id>.m4a` name without allocating for the rest.
    private static func forEachEntryFile(in dir: UnsafeMutablePointer<DIR>, _ body: (EntryName) -> Void) {
        let nameOffset = MemoryLayout<dirent>.offset(of: \dirent.d_name)!
        let txt = UInt32(littleEndianBytes: ".txt"), m4a = UInt32(littleEndianBytes: ".m4a")
        while let entry = readdir(dir) {
            let count = Int(entry.pointee.d_namlen)
            guard count >= 23 else { continue }
            let name = UnsafeRawBufferPointer(start: UnsafeRawPointer(entry) + nameOffset, count: count)
            let ext = name.loadUnaligned(fromByteOffset: count - 4, as: UInt32.self)
            guard ext == txt || ext == m4a else { continue }
            let id = UnsafeRawBufferPointer(rebasing: name[..<(count - 4)])
            if isValidID(id) { body(EntryName(id: id, isText: ext == txt)) }
        }
    }

    private struct ReadBuffer {
        var bytes = [UInt8](unsafeUninitializedCapacity: 64 * 1024) { $1 = $0.count }
    }

    /// The entry, or nil if its text is missing, unreadable, or not valid UTF-8.
    private static func entry(
        _ name: EntryName, isM4A: Bool?, in directory: URL, fd: Int32, buffer: inout ReadBuffer
    ) -> HistoryEntry? {
        guard let text = readText(name, directoryFD: fd, buffer: &buffer.bytes) else { return nil }
        let id = name.id
        return HistoryEntry(id: id, text: text, folder: directory, isM4A: isM4A ?? (faccessat(fd, "\(id).m4a", F_OK, 0) == 0))
    }

    private static func entry(_ name: EntryName, isM4A: Bool?, in directory: URL, fd: Int32) -> HistoryEntry? {
        var buffer = ReadBuffer()
        return entry(name, isM4A: isM4A, in: directory, fd: fd, buffer: &buffer)
    }

    private static func readText(_ name: EntryName, directoryFD: Int32, buffer: inout [UInt8]) -> String? {
        let fd = name.withBytes { id in
            withUnsafeTemporaryAllocation(byteCount: EntryName.maximumLength + 5, alignment: 1) { path in
                let length = id.firstIndex(of: 0) ?? id.count
                path.copyMemory(from: UnsafeRawBufferPointer(rebasing: id[..<length]))
                for (i, byte) in ".txt\0".utf8.enumerated() { path[length + i] = byte }
                return openat(directoryFD, path.baseAddress!.assumingMemoryBound(to: CChar.self), O_RDONLY | O_CLOEXEC)
            }
        }
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var length = 0
        while true {
            let capacity = buffer.count - length
            let n = buffer.withUnsafeMutableBytes { read(fd, $0.baseAddress! + length, capacity) }
            if n < 0 {
                if errno == EINTR { continue }
                return nil
            }
            length += n
            // A file gives less than asked for only at its end, so there's no need to ask again.
            if n < capacity { break }
            buffer.append(contentsOf: repeatElement(0, count: buffer.count))
        }
        return buffer.withUnsafeBytes { all in
            let text = UnsafeRawBufferPointer(rebasing: all[..<length])
            // Nearly every transcript, and `String(bytes:encoding:)` takes the long way for it.
            if text.allSatisfy({ $0 < 0x80 }) { return String(decoding: text, as: UTF8.self) }
            return String(bytes: text, encoding: .utf8)
        }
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

private extension UInt32 {
    /// Four characters as they lie in memory on a little-endian Mac, for comparing file extensions at once.
    init(littleEndianBytes text: StaticString) {
        self = UnsafeRawPointer(text.utf8Start).loadUnaligned(as: UInt32.self)
    }
}
