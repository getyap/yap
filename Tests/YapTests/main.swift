import CoreText
import YapCore
import Foundation

final class TestRunner: @unchecked Sendable {
    private let lock = NSLock()
    var passed = 0
    var failed = 0

    func expect(_ condition: @autoclosure () throws -> Bool, _ message: String, file: StaticString = #file, line: UInt = #line) {
        do {
            let ok = try condition()
            lock.lock()
            if ok {
                passed += 1
            } else {
                failed += 1
                fputs("FAIL [\(file):\(line)]: \(message)\n", stderr)
            }
            lock.unlock()
        } catch {
            lock.lock()
            failed += 1
            fputs("FAIL [\(file):\(line)]: \(message) (threw \(error))\n", stderr)
            lock.unlock()
        }
    }

    func fail(_ message: String) {
        lock.lock()
        failed += 1
        fputs("\(message)\n", stderr)
        lock.unlock()
    }
}

let runner = TestRunner()

func expect(_ condition: @autoclosure () throws -> Bool, _ message: String, file: StaticString = #file, line: UInt = #line) {
    runner.expect(try condition(), message, file: file, line: line)
}

func runTest(_ name: String, _ body: () throws -> Void) {
    do {
        try body()
        print("  ✓ \(name)")
    } catch {
        runner.fail("  ✗ \(name): \(error)")
    }
}

// Runs inside "seam variables reach a real process" with the seam variables set.
if CommandLine.arguments.contains("--seam-child") {
    AppPaths.defaults.set(true, forKey: "probe")
    AppPaths.defaults.synchronize()
    print("history=\(AppPaths.historyDir().path)")
    print("config=\(AppPaths.configFile().path)")
    print("models=\(AppPaths.modelsDir().path)")
    print("invisible=\(TestSeams.isInvisible)")
    print("trips=\(TestFaults.trips(.micStall)),\(TestFaults.trips(.micDisconnect))")
    TestTelemetry.emit(event: "probe", data: ["text": "naïve \n 😀"])
    exit(0)
}

if let flag = CommandLine.arguments.firstIndex(of: "--bench-json") {
    guard CommandLine.arguments.indices.contains(flag + 1) else {
        fputs("usage: YapTests --bench-json <path>\n", stderr)
        exit(2)
    }
    do {
        try ComponentBench.run(writingTo: URL(fileURLWithPath: CommandLine.arguments[flag + 1]))
        exit(0)
    } catch {
        fputs("component bench failed: \(error)\n", stderr)
        exit(1)
    }
}

print("Running YapCore tests...")

runTest("hold-to-talk starts on press and stops on release") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk) == .startHold, "press starts hold")
    expect(sm.handle(.pressed, action: .pushToTalk) == nil, "repeat ignored")
    expect(sm.handle(.released, action: .pushToTalk) == .stopHold, "release stops hold")
    expect(sm.handle(.released, action: .pushToTalk) == nil, "extra release ignored")
}

runTest("hands-free toggles once per press") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .handsFree) == .toggleHandsFree, "first press toggles")
    expect(sm.handle(.released, action: .handsFree) == nil, "release ignored")
    expect(sm.handle(.pressed, action: .handsFree) == .toggleHandsFree, "second press toggles")
    expect(sm.handle(.released, action: .handsFree) == nil, "second release ignored")
}

runTest("seamless lock-in upgrades hold to hands-free without stopping on release") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk) == .startHold, "hold begins")
    expect(sm.handle(.pressed, action: .handsFree) == .toggleHandsFree, "hands-free locks in mid-hold")
    expect(sm.handle(.released, action: .handsFree) == nil, "hands-free key release ignored")
    expect(sm.handle(.released, action: .pushToTalk) == nil, "releasing held key does not stop hands-free")
    expect(sm.handle(.pressed, action: .handsFree) == .toggleHandsFree, "next hands-free press stops")
}

runTest("escape and paste-last keep release semantics") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .dismiss) == .dismiss, "esc press dismisses")
    expect(sm.handle(.pressed, action: .dismiss) == nil, "esc repeat ignored")
    expect(sm.handle(.released, action: .dismiss) == nil, "esc release ignored")
    expect(sm.handle(.pressed, action: .dismiss) == .dismiss, "next esc dismisses")

    expect(sm.handle(.pressed, action: .pasteLast) == nil, "paste-last press ignored")
    expect(sm.handle(.released, action: .pasteLast) == .pasteLast, "paste-last acts on release")
}

runTest("shortcut display strings") {
    expect(ShortcutBinding.defaultPushToTalk.displayString == "Fn", "default PTT is Fn")
    expect(ShortcutBinding.defaultHandsFree.displayString == "Fn+Space", "default hands-free is Fn+Space")
    expect(ShortcutBinding.defaultPasteLast.displayString == "⌃⌥V", "default paste-last")
    expect(ShortcutBinding(keyCode: 61, isModifierOnly: true).displayString == "Right ⌥", "Right Option")
    expect(ShortcutBinding(keyCode: 63, isModifierOnly: true).displayString == "Fn", "Fn")
}

runTest("config protobuf matches browser bytes with PCM encoding") {
    let browserB64 = "ChViZXlvbmQtYTJhLXJlY29nbml6ZXIQAMKIjwEJEgcKBWVuLVVT4o6PAQkVAAB6RhgLIAGCx48BGBIRYmFyZC13ZWItZnJvbnRlbmRCA1dlYqLmjwERCgdSBWVuLVVTKAHAAgGgAwE="
    var browser = Data(base64Encoded: browserB64)!
    for i in 0..<(browser.count - 1) {
        if browser[i] == 0x18 && browser[i + 1] == 11 {
            browser[i + 1] = 0
            break
        }
    }
    expect(GoogleSpeechProtocol.configMessage() == browser, "config bytes match exactly")
}

runTest("protobuf reply parsing") {
    func hex(_ s: String) -> Data {
        var data = Data()
        var idx = s.startIndex
        while idx < s.endIndex {
            let next = s.index(idx, offsetBy: 2)
            data.append(UInt8(s[idx..<next], radix: 16)!)
            idx = next
        }
        return data
    }

    expect(try GoogleSpeechProtocol.parseReply(hex("2800ca8fe4040e120c080010c0a3860118c0a38601")) == nil, "progress ignored")
    expect(try GoogleSpeechProtocol.parseReply(hex("08012803")) == nil, "end ignored")
    expect(try GoogleSpeechProtocol.parseReply(hex("2801ca8fe404180a1608011a08080010001a020a002a08080010001a020a00")) == nil, "silence ignored")

    var threw = false
    do {
        _ = try GoogleSpeechProtocol.parseReply(hex("080210022800320708022203525043"))
    } catch is SpeechServiceError {
        threw = true
    }
    expect(threw, "service error throws")

    var textField = Data([0x08, 0x00])
    textField.append(GoogleSpeechProtocol.field(3, GoogleSpeechProtocol.field(1, Data("Hello there.".utf8))))
    var result = Data([0x08, 0x01])
    result.append(GoogleSpeechProtocol.field(3, textField))
    result.append(GoogleSpeechProtocol.field(5, Data("ignored".utf8)))
    var msg = Data([0x28, 0x02])
    msg.append(GoogleSpeechProtocol.field(GoogleSpeechProtocol.replyField, GoogleSpeechProtocol.field(1, result)))
    expect(try GoogleSpeechProtocol.parseReply(msg) == "Hello there.", "transcript extracted")
}

runTest("webchannel frames split across chunks") {
    var frames = WebChannelFrames()
    frames.push(Data("14\n[[1,[\"noop\"]]]15\n[[2,".utf8))
    let f1 = try frames.next() as? [Any]
    expect(((f1?[0] as? [Any])?[1] as? [Any])?[0] as? String == "noop", "first frame noop")
    expect(try frames.next() == nil, "incomplete second frame waits")

    frames.push(Data("[\"close\"]]]".utf8))
    let f2 = try frames.next() as? [Any]
    expect(((f2?[0] as? [Any])?[1] as? [Any])?[0] as? String == "close", "second frame close")
    expect(try frames.next() == nil, "buffer drained")
}

runTest("audio level meter and local VAD") {
    let silence = [Int16](repeating: 0, count: 16_000)
    expect(AudioUtils.level(samples: silence) == 0.0, "silence level 0")
    expect(!AudioUtils.hasSpeech(samples: silence), "silence has no speech")

    let tone: [Int16] = (0..<16_000).map { i in
        Int16(sin(2.0 * Double.pi * 440.0 * Double(i) / 16_000.0) * 10_000.0)
    }
    expect(AudioUtils.level(samples: tone) > 0.7, "tone level high")
    expect(AudioUtils.hasSpeech(samples: tone), "tone detected as speech")
}

runTest("audio math on several samples at once agrees with one at a time") {
    func referenceLevel(_ samples: [Int16]) -> Float {
        var sum = 0.0
        for v in samples { sum += Double(v) * Double(v) }
        let power = sum / (32768.0 * 32768.0) / Double(samples.count)
        guard power > 0 else { return 0 }
        return max(0, min(1, (Float(10 * log10(power)) + 60) / 40))
    }
    func referenceHasSpeech(_ samples: [Int16]) -> Bool {
        let frames = stride(from: 0, to: samples.count / 320 * 320, by: 320).map { Array(samples[$0..<($0 + 320)]) }
        guard samples.count >= 960 else { return false }
        let dbs = frames.map { frame -> Float in
            var sum = 0.0
            for v in frame { sum += Double(v) * Double(v) }
            let power = sum * (1 / (32768.0 * 32768.0) / 320)
            return power > 1e-14 ? Float(10 * log10(power)) : -120
        }
        let crossings = frames.map { frame in zip(frame, frame.dropFirst()).filter { ($0 < 0) != ($1 < 0) }.count }
        let threshold = max(-45, min(-28, dbs.sorted()[min(dbs.count - 1, dbs.count / 5)] + 8))
        return zip(dbs, crossings).filter { $0 >= threshold && Float($1) * (1 / 320) <= 0.45 }.count >= 4
    }
    var generator = SystemRandomNumberGenerator()
    var disagreements = 0, speech = 0
    for round in 0..<400 {
        let loudness = [3.0, 60, 150, 400, 2_000, 32_767][round % 6], hz = Double.random(in: 60...7_000, using: &generator)
        let samples = (0..<Int.random(in: 900...9_000, using: &generator)).map { i -> Int16 in
            let envelope = round % 2 == 0 ? 1 : (i / 1_600) % 2 == 0 ? 1 : 0.02
            let noise = Double.random(in: -0.3...0.3, using: &generator)
            return Int16(max(-32_768, min(32_767, (sin(Double(i) * hz * 2 * .pi / 16_000) + noise) * loudness * envelope)))
        }
        if AudioUtils.level(samples: samples) != referenceLevel(samples) { disagreements += 1 }
        if AudioUtils.hasSpeech(samples: samples) != referenceHasSpeech(samples) { disagreements += 1 }
        if referenceHasSpeech(samples) { speech += 1 }
    }
    expect(disagreements == 0, "\(disagreements) of 800 results differ from the reference")
    expect(speech > 40 && speech < 360, "the samples include both speech and silence (\(speech) of 400)")
    expect(AudioUtils.level(samples: [Int16.min, Int16.min]) == 1, "full scale doesn't overflow")
}

runTest("microphone ring buffer keeps every sample in order") {
    let ring = SampleRing(frames: 100)
    var next: Float = 0
    var heard: [Float] = []
    func write(_ count: Int, stride: Int = 1) {
        var block = [Float](repeating: -1, count: count * stride)
        for i in 0..<count { block[i * stride] = next + Float(i) }
        block.withUnsafeBufferPointer { ring.write($0.baseAddress!, stride: stride, frames: count) }
        next += Float(count)
    }
    expect(!ring.hasDelivered, "nothing delivered yet")
    for count in [30, 60, 45, 100, 1, 99] {
        write(count, stride: count % 2 + 1)
        ring.read { heard += $0 }
    }
    expect(heard == (0..<335).map(Float.init), "in order across the wrap, first channel only")
    expect(ring.hasDelivered, "delivered")
    heard = []
    write(90)
    write(40) // Only 10 fit, and the rest is dropped rather than overwriting what waits.
    ring.read { heard += $0 }
    expect(heard == (335..<435).map(Float.init), "a full buffer keeps the oldest")

    let shared = SampleRing(frames: 4_800)
    let total = 480_000
    let writer = Thread {
        var sent = 0
        while sent < total {
            let block = (0..<480).map { Float((sent + $0) % 65_536) }
            block.withUnsafeBufferPointer { shared.write($0.baseAddress!, stride: 1, frames: 480) }
            sent += 480
            usleep(20)
        }
    }
    writer.qualityOfService = .userInteractive
    writer.start()
    var received = 0, wrong = 0
    let end = Date().addingTimeInterval(10)
    while received < total, Date() < end {
        shared.read { for value in $0 { if value != Float(received % 65_536) { wrong += 1 }; received += 1 } }
    }
    expect(received == total && wrong == 0, "a writer on another thread: \(received) of \(total) samples, \(wrong) wrong")
}

runTest("deadline runs once, and not at all when cancelled") {
    let fired = DispatchSemaphore(value: 0)
    let kept = Deadline(after: 0.03) { fired.signal() }
    let cancelled = Deadline(after: 0.03) { runner.fail("a cancelled deadline ran") }
    cancelled.cancel()
    expect(fired.wait(timeout: .now() + 2) == .success, "it runs")
    expect(fired.wait(timeout: .now() + 0.15) == .timedOut, "only once")
    withExtendedLifetime(kept) {}
}

runTest("google speech default session disables caching and storage") {
    let cfg = GoogleSpeechSession.defaultSession.configuration
    expect(cfg.urlCache == nil, "defaultSession has no URLCache")
    expect(cfg.httpCookieStorage == nil, "defaultSession has no cookie storage")
    expect(cfg.urlCredentialStorage == nil, "defaultSession has no credential storage")
    expect(cfg.requestCachePolicy == .reloadIgnoringLocalCacheData, "defaultSession ignores local cache")
    expect(cfg.httpShouldSetCookies == false, "defaultSession does not store cookies")
}

runTest("audio WAV and little-endian encoding round-trip") {
    let samples: [Int16] = [0, 1000, -1000, Int16.max, Int16.min]
    let le = AudioUtils.toLittleEndianBytes(samples)
    expect(le == Data([0x00, 0x00, 0xE8, 0x03, 0x18, 0xFC, 0xFF, 0x7F, 0x00, 0x80]), "little-endian bytes exact")
    let wav = AudioUtils.encodeWAV(samples: samples, sampleRate: 16_000)
    expect(wav.count == 44 + le.count, "WAV header + PCM size exact")
    expect(wav.subdata(in: 44..<wav.count) == le, "WAV PCM payload matches little-endian bytes")
}

runTest("history save, list, latest, compressed m4a, legacy wav, delete, and ID validation") {
    expect(HistoryStore.isValidID("2026-10-06_14-03-22"), "valid ID")
    expect(HistoryStore.isValidID("2026-10-06_14-03-22-2"), "valid suffixed ID")
    expect(!HistoryStore.isValidID("2026-10-06_14-03-22-"), "trailing dash invalid")
    expect(!HistoryStore.isValidID("../etc/passwd"), "path traversal invalid")

    let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: tmpDir) }

    // Save a 2-second tone and verify AAC .m4a is dramatically smaller than raw WAV.
    let tone: [Int16] = (0..<32_000).map { i in
        Int16(sin(2.0 * Double.pi * 440.0 * Double(i) / 16_000.0) * 10_000.0)
    }
    let e1 = try HistoryStore.save(text: "First note", samples: tone, in: tmpDir)
    let e2 = try HistoryStore.save(text: "Second note", samples: [0, 100, -100, 0], in: tmpDir)
    expect(e1.audioURL.pathExtension == "m4a", "new recordings save as compressed m4a")
    let m4aSize = (try? FileManager.default.attributesOfItem(atPath: e1.audioURL.path)[.size] as? Int) ?? 0
    let wavSize = AudioUtils.encodeWAV(samples: tone, sampleRate: 16_000).count
    expect(m4aSize > 0 && m4aSize * 5 < wavSize, "m4a (\(m4aSize)B) is at least 5x smaller than wav (\(wavSize)B)")

    // Add a legacy .wav entry and verify both list() and latest() support it seamlessly.
    let legacyID = "2026-01-01_10-00-00"
    try Data("Legacy note".utf8).write(to: tmpDir.appendingPathComponent("\(legacyID).txt"))
    try AudioUtils.encodeWAV(samples: [0, 100], sampleRate: 16_000).write(to: tmpDir.appendingPathComponent("\(legacyID).wav"))

    let listed = HistoryStore.list(in: tmpDir)
    expect(listed.count == 3, "three entries listed (m4a + legacy wav)")
    expect(Set(listed.map(\.text)) == Set(["First note", "Second note", "Legacy note"]), "all texts match")
    expect(listed.first(where: { $0.id == legacyID })?.audioURL.pathExtension == "wav", "legacy wav resolved")
    expect(listed.first(where: { $0.id == e1.id })?.audioURL.pathExtension == "m4a", "new m4a resolved")
    expect(HistoryStore.latest(in: tmpDir)?.id == listed.first?.id, "latest() matches newest entry in list()")
    expect(FileManager.default.fileExists(atPath: e1.audioURL.path), "e1 audio exists")
    expect(FileManager.default.fileExists(atPath: e2.audioURL.path), "e2 audio exists")

    try HistoryStore.delete(id: e1.id, in: tmpDir)
    expect(HistoryStore.list(in: tmpDir).count == 2, "two entries after delete")
    expect(!FileManager.default.fileExists(atPath: e1.audioURL.path), "e1 audio deleted")
    try HistoryStore.delete(id: legacyID, in: tmpDir)
    expect(!FileManager.default.fileExists(atPath: tmpDir.appendingPathComponent("\(legacyID).wav").path), "legacy wav deleted")
}

runTest("large history lists in order, skipping junk and unreadable entries") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    var expected: [HistoryEntry] = []
    for i in 0..<300 {
        let id = String(format: "2026-03-%02d_10-%02d-00", 1 + i / 60, i % 60)
        // Includes empty text, multi-byte text, and one entry larger than the read buffer.
        let text = i == 0 ? "" : i == 7 ? String(repeating: "café 👍 ", count: 20_000) : "note \(i) é"
        try Data(text.utf8).write(to: dir.appendingPathComponent("\(id).txt"))
        let ext = i % 3 == 0 ? "m4a" : "wav"
        if i % 3 == 0 { try Data().write(to: dir.appendingPathComponent("\(id).m4a")) }
        expected.append(HistoryEntry(id: id, text: text, audioURL: dir.appendingPathComponent("\(id).\(ext)")))
    }
    for junk in ["notes.txt", ".2026-04-01_10-00-00.txt", "2026-04-01_10-00-00-.txt", "2026-04-01_10-00-00.txt.bak"] {
        try Data("junk".utf8).write(to: dir.appendingPathComponent(junk))
    }
    expect(HistoryStore.latest(in: dir) == expected.last, "latest() ignores junk names")
    try Data([0xFF, 0xFE, 0x41]).write(to: dir.appendingPathComponent("2026-01-01_09-00-00.txt"))
    try Data([0xFF, 0xFE, 0x42]).write(to: dir.appendingPathComponent("2026-12-31_23-59-59.txt"))
    expect(HistoryStore.latest(in: dir) == expected.last, "latest() falls back when newest entry is unreadable")
    expect(HistoryStore.list(in: dir) == Array(expected.reversed()), "every entry, newest first, with the right audio file")
    expect(HistoryStore.list(in: dir.appendingPathComponent("missing")).isEmpty, "missing directory lists nothing")
    expect(HistoryStore.latest(in: dir.appendingPathComponent("missing")) == nil, "missing directory has no latest")
    expect(expected[61].timeString == "10:01", "time label")
    expect(HistoryEntry.groupByDay(expected).map(\.items.count) == [60, 60, 60, 60, 60], "grouped by day")
}

runTest("latest() notices every change to the folder, by Yap or anyone else") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    func add(_ id: String, _ text: String) throws { try Data(text.utf8).write(to: dir.appendingPathComponent("\(id).txt")) }
    func remove(_ id: String) throws { try FileManager.default.removeItem(at: dir.appendingPathComponent("\(id).txt")) }
    var texts: [String?] = [HistoryStore.latest(in: dir)?.text]
    // Twice each: the first call after a change scans and leaves a note, the second uses the note.
    func look() { for _ in 0..<2 { texts.append(HistoryStore.latest(in: dir)?.text) } }
    try add("2026-05-01_10-00-00", "first")
    look()
    try add("2026-05-01_10-00-01", "second")
    look()
    try add("2026-04-01_10-00-00", "older")
    look()
    try remove("2026-05-01_10-00-01")
    look()
    try add("2026-05-01_10-00-00-2", "same second")
    look()
    expect(texts == [nil, "first", "first", "second", "second", "second", "second", "first", "first", "same second", "same second"],
           "follows additions and removals: \(texts)")
    let saved = try HistoryStore.save(text: "saved by Yap", samples: [0, 1, 2], in: dir)
    expect(HistoryStore.latest(in: dir) == saved, "and Yap's own")

    // Saving carries the note over, so the next launch needs no scan: pointed at another entry, it is believed.
    _ = try HistoryStore.save(text: "saved again", samples: [0, 1, 2], in: dir)
    let attribute = "io.github.mohiwalla.yap.latest"
    var note = [UInt8](repeating: 0, count: 256)
    let size = getxattr(dir.path, attribute, &note, note.count, 0, 0)
    let older = Array("2026-05-01_10-00-00".utf8) + [UInt8](repeating: 0, count: 28)
    if size > older.count {
        note.replaceSubrange((size - 48)..<(size - 1), with: older)
        setxattr(dir.path, attribute, note, size, 0, 0)
    }
    expect(HistoryStore.latest(in: dir)?.text == "first", "the note is in use right after saving")
    try add("2026-05-01_10-00-03", "from elsewhere")
    expect(HistoryStore.latest(in: dir)?.text == "saved again", "and ignored once anything else changes the folder")
    try HistoryStore.delete(id: HistoryStore.latest(in: dir)!.id, in: dir)
    try remove("2026-05-01_10-00-03")
    try HistoryStore.delete(id: saved.id, in: dir)
    expect(HistoryStore.latest(in: dir)?.text == "same second", "and its deletions")
    // Rewriting a transcript in place leaves the folder as it was. The text is still read from the file.
    let handle = try FileHandle(forWritingTo: dir.appendingPathComponent("2026-05-01_10-00-00-2.txt"))
    try handle.write(contentsOf: Data("SAME second".utf8))
    try handle.close()
    expect(HistoryStore.latest(in: dir)?.text == "SAME second", "an edited transcript is read afresh")
}

runTest("latest() is right after two overlapping saves") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let start = Date(timeIntervalSince1970: 1_780_000_000)
    try HistoryStore.save(text: "before", samples: [0, 1, 2], in: dir, now: start)
    expect(HistoryStore.latest(in: dir)?.text == "before", "one entry")
    // A long recording is still being encoded when the short one after it is saved.
    let long = DispatchGroup()
    DispatchQueue.global().async(group: long) {
        _ = try? HistoryStore.save(text: "long", samples: [Int16](repeating: 100, count: 16_000 * 120), in: dir, now: start + 1)
    }
    while try FileManager.default.contentsOfDirectory(atPath: dir.path).count < 3 { usleep(200) }
    try HistoryStore.save(text: "short", samples: [0, 1, 2], in: dir, now: start + 2)
    long.wait()
    expect(HistoryStore.latest(in: dir)?.text == "short", "the newest, not the one saved last")
    expect(HistoryStore.list(in: dir).map(\.text) == ["short", "long", "before"], "all three are there")
}

runTest("history entries compare by what they are, not how they were made") {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: dir) }
    let saved = try HistoryStore.save(text: "one", samples: [Int16](repeating: 900, count: 4_000), in: dir)
    let listed = HistoryStore.list(in: dir)
    expect(listed == [saved] && [saved] == listed, "a saved entry equals the same entry listed")
    expect(Set(listed + [saved]).count == 1, "and hashes alike")
    expect(listed[0].audioURL == saved.audioURL && FileManager.default.fileExists(atPath: listed[0].audioURL.path), "same recording")
    expect(listed[0] != HistoryEntry(id: saved.id, text: "two", audioURL: saved.audioURL), "different text")
    expect(listed[0] != HistoryEntry(id: saved.id, text: "one", audioURL: dir.appendingPathComponent("other.wav")), "different recording")
}

runTest("form encoding") {
    let body = GoogleSpeechProtocol.formEncode([("count", Data("1".utf8)), ("req0___data__", Data("aZ9+/=-._* ~".utf8))])
    expect(String(data: body, encoding: .utf8) == "count=1&req0___data__=aZ9%2B%2F%3D-._*%20%7E", "percent-encodes reserved bytes")
    expect(GoogleSpeechProtocol.formEncode([]).isEmpty, "empty form")
}

runTest("wrapped line estimates agree with CoreText") {
    let font = CTFontCreateUIFontForLanguage(.system, 13, nil)!
    let counter = WrappedLineCounter(font: font)
    func reference(_ text: String, _ width: Double) -> Int {
        let string = NSAttributedString(string: text, attributes: [NSAttributedString.Key(kCTFontAttributeName as String): font])
        let typesetter = CTTypesetterCreateWithAttributedString(string)
        var index = 0, lines = 0
        while index < string.length && lines < 4 {
            index += CTTypesetterSuggestLineBreak(typesetter, index, width)
            lines += 1
        }
        return max(1, lines)
    }
    let words = ["i", "ill", "WAVE", "To.", "AV", "yap", "transcription", "https://example.com/a/very/long/path", "a  b", "café", "👍", "x\ny"]
    var mismatches = 0
    for length in 0..<400 {
        let text = (0..<(length % 90)).map { _ in words.randomElement()! }.joined(separator: " ")
        for width in [120.0, 247.0, 600.0] where counter.count(text, maxWidth: width, limit: 4) != reference(text, width) {
            mismatches += 1
        }
    }
    let long = String(repeating: "naïve words ", count: 1_000)
    expect(counter.count(long, maxWidth: 247, limit: 4) == 4, "long text hits the limit")
    expect(mismatches == 0, "\(mismatches) line counts differ from CoreText")
}

runTest("config JSON round-trip") {
    let tmpFile = FileManager.default.temporaryDirectory
        .appendingPathComponent(UUID().uuidString)
        .appendingPathComponent("config.json")
    defer { try? FileManager.default.removeItem(at: tmpFile.deletingLastPathComponent()) }

    var cfg = AppConfig.default
    cfg.pushToTalk = ShortcutBinding(keyCode: 61, isModifierOnly: true)
    cfg.handsFree = nil
    cfg.confirmDelete = false
    cfg.selectedMicUID = "BuiltInMicrophoneDevice"
    cfg.soundEffectsEnabled = true
    cfg.muteMediaWhileDictating = false
    cfg.offlineFallbackEnabled = false
    cfg.smartContextFormatting = false
    try ConfigStore.save(cfg, to: tmpFile)
    expect(ConfigStore.load(from: tmpFile) == cfg, "config round-trips cleanly with nil handsFree")

    // Legacy v0.1.0 hold config migrates cleanly.
    let legacyHoldJSON = """
    {"confirmDelete":false,"pasteLast":{"isModifierOnly":false,"keyCode":9,"modifiers":3},"pushToTalk":{"isModifierOnly":false,"keyCode":49,"modifiers":1},"shortcutMode":"hold"}
    """
    try Data(legacyHoldJSON.utf8).write(to: tmpFile)
    let loadedHold = ConfigStore.load(from: tmpFile)
    expect(loadedHold.confirmDelete == false, "legacy confirmDelete preserved")
    expect(loadedHold.pushToTalk == ShortcutBinding(keyCode: 49, modifiers: [.control]), "legacy hold PTT preserved")
    expect(loadedHold.handsFree == .defaultHandsFree, "legacy hold gets default handsFree")
    expect(loadedHold.soundEffectsEnabled == false, "legacy soundEffectsEnabled defaults to false")

    // Legacy toggle config moves old shortcut into handsFree.
    let legacyToggleJSON = """
    {"confirmDelete":true,"pasteLast":{"isModifierOnly":false,"keyCode":9,"modifiers":3},"pushToTalk":{"isModifierOnly":false,"keyCode":49,"modifiers":1},"shortcutMode":"toggle"}
    """
    try Data(legacyToggleJSON.utf8).write(to: tmpFile)
    let loadedToggle = ConfigStore.load(from: tmpFile)
    expect(loadedToggle.handsFree == ShortcutBinding(keyCode: 49, modifiers: [.control]), "legacy toggle moved to handsFree")
    expect(loadedToggle.pushToTalk == .defaultPushToTalk, "legacy toggle gets default Fn PTT")
}

runTest("confirm before deleting defaults on and can be turned back on") {
    expect(AppConfig().confirmDelete, "a new config confirms deletes")
    expect(AppConfig.default.confirmDelete, "the default config confirms deletes")
    let missing = try JSONDecoder().decode(AppConfig.self, from: Data(#"{"soundEffectsEnabled":true}"#.utf8))
    expect(missing.confirmDelete, "a config without the key confirms deletes")

    let tmpFile = FileManager.default.temporaryDirectory
        .appendingPathComponent(UUID().uuidString)
        .appendingPathComponent("config.json")
    defer { try? FileManager.default.removeItem(at: tmpFile.deletingLastPathComponent()) }
    var cfg = AppConfig.default
    for value in [false, true] {
        cfg.confirmDelete = value
        try ConfigStore.save(cfg, to: tmpFile)
        expect(ConfigStore.load(from: tmpFile) == cfg, "confirmDelete=\(value) survives a save and load")
    }
}

runTest("solo modifier Fn normalization") {
    expect(ShortcutBinding.normalizedModifierKeyCode(179) == 63, "alternate Globe keyCode normalizes to 63")
    expect(ShortcutBinding.isModifierKeyCode(179), "179 recognized as modifier key")
    expect(ShortcutBinding(keyCode: 63, isModifierOnly: true).displayString == "Fn", "Fn displays cleanly")
    expect(ShortcutBinding(keyCode: 179, isModifierOnly: true).displayString == "Fn", "179 displays as Fn")
    expect(ShortcutBinding.modifierChord([.control, .option]).displayString == "⌃⌥", "multi-modifier chord displays cleanly")
    expect(ShortcutBinding.modifierChord([.control, .fn]).displayString == "⌃Fn", "Fn chord displays without trailing plus")

    // Legacy Globe (179) toggle config migrates without colliding with default Fn (63) PTT.
    let tmpFile = FileManager.default.temporaryDirectory
        .appendingPathComponent(UUID().uuidString)
        .appendingPathComponent("config.json")
    defer { try? FileManager.default.removeItem(at: tmpFile.deletingLastPathComponent()) }
    try FileManager.default.createDirectory(at: tmpFile.deletingLastPathComponent(), withIntermediateDirectories: true)
    let legacyGlobeJSON = """
    {"pushToTalk":{"isModifierOnly":true,"keyCode":179,"modifiers":0},"shortcutMode":"toggle"}
    """
    try Data(legacyGlobeJSON.utf8).write(to: tmpFile)
    let loaded = ConfigStore.load(from: tmpFile)
    expect(loaded.handsFree == .defaultPushToTalk, "legacy Globe 179 normalizes to Fn 63")
    expect(loaded.pushToTalk == ShortcutBinding(keyCode: 61, modifiers: [], isModifierOnly: true), "legacy Globe toggle picks Right Option PTT instead of colliding with Fn")
    expect(loaded.showMenuBarIcon == true, "showMenuBarIcon defaults to true")
}

runTest("macOS shortcut recorder multi-modifier chords and solo sides") {
    let lCtrl: UInt64 = 0x0000_0001
    let lOpt: UInt64 = 0x0000_0020
    let rOpt: UInt64 = 0x0000_0040
    let lShift: UInt64 = 0x0000_0002
    let rShift: UInt64 = 0x0000_0004

    // Ctrl+Option chord, releasing Ctrl first then Option.
    var rec = ShortcutRecorder(allowModifierOnly: true)
    expect(rec.handleFlagsChanged(keyCode: 59, modifiers: [.control], rawFlags: lCtrl) == .updated, "press Left Ctrl")
    expect(rec.previewLabel == "⌃…", "preview shows Ctrl")
    expect(rec.handleFlagsChanged(keyCode: 58, modifiers: [.control, .option], rawFlags: lCtrl | lOpt) == .updated, "press Left Opt")
    expect(rec.previewLabel == "⌃⌥…", "preview shows Ctrl+Opt")
    expect(rec.handleFlagsChanged(keyCode: 59, modifiers: [.option], rawFlags: lOpt) == .none, "releasing first modifier waits for full release")
    expect(rec.handleFlagsChanged(keyCode: 58, modifiers: [], rawFlags: 0) == .recorded(.modifierChord([.control, .option])), "records Ctrl+Opt chord")

    // Ctrl+Option chord, releasing Option first then Ctrl.
    expect(rec.handleFlagsChanged(keyCode: 59, modifiers: [.control], rawFlags: lCtrl) == .updated, "press Ctrl again")
    expect(rec.handleFlagsChanged(keyCode: 58, modifiers: [.control, .option], rawFlags: lCtrl | lOpt) == .updated, "press Opt again")
    expect(rec.handleFlagsChanged(keyCode: 58, modifiers: [.control], rawFlags: lCtrl) == .none, "releasing second modifier first still waits")
    expect(rec.handleFlagsChanged(keyCode: 59, modifiers: [], rawFlags: 0) == .recorded(.modifierChord([.control, .option])), "records Ctrl+Opt in reverse release order")

    // Solo Right Option preserves side.
    expect(rec.handleFlagsChanged(keyCode: 61, modifiers: [.option], rawFlags: rOpt) == .updated, "press Right Opt")
    expect(rec.handleFlagsChanged(keyCode: 61, modifiers: [], rawFlags: 0) == .recorded(ShortcutBinding(keyCode: 61, modifiers: [], isModifierOnly: true)), "preserves Right Opt side")

    // Left Shift + Right Shift does not record a bogus single-modifier chord.
    expect(rec.handleFlagsChanged(keyCode: 56, modifiers: [.shift], rawFlags: lShift) == .updated, "press Left Shift")
    expect(rec.handleFlagsChanged(keyCode: 60, modifiers: [.shift], rawFlags: lShift | rShift) == .none, "press Right Shift")
    expect(rec.handleFlagsChanged(keyCode: 56, modifiers: [.shift], rawFlags: rShift) == .none, "release Left Shift")
    expect(rec.handleFlagsChanged(keyCode: 60, modifiers: [], rawFlags: 0) == .updated, "double-shift clears without recording")

    // PasteLast rejects modifier-only chord and accepts Ctrl+Opt+V.
    var pasteRec = ShortcutRecorder(allowModifierOnly: false)
    _ = pasteRec.handleFlagsChanged(keyCode: 59, modifiers: [.control], rawFlags: lCtrl)
    _ = pasteRec.handleFlagsChanged(keyCode: 58, modifiers: [.control, .option], rawFlags: lCtrl | lOpt)
    expect(pasteRec.handleFlagsChanged(keyCode: 58, modifiers: [.control], rawFlags: lCtrl) == .none, "pasteLast waits")
    expect(pasteRec.handleFlagsChanged(keyCode: 59, modifiers: [], rawFlags: 0) == .updated, "pasteLast ignores modifier-only chord")
    expect(pasteRec.handleKeyDown(keyCode: 9, modifiers: [.control, .option]) == .recorded(ShortcutBinding(keyCode: 9, modifiers: [.control, .option])), "pasteLast records Ctrl+Opt+V")
    expect(pasteRec.handleKeyDown(keyCode: 53, modifiers: []) == .cancelled, "Esc cancels recording")
}

runTest("macOS shortcut engine chords, side-specific release, and paired consumption") {
    let lCtrl: UInt64 = 0x0000_0001
    let lOpt: UInt64 = 0x0000_0020
    let rOpt: UInt64 = 0x0000_0040

    // 1. Multi-modifier PTT (⌃⌥) + PasteLast (⌃⌥V) coexistence & chord-abort.
    var cfg = AppConfig.default
    cfg.pushToTalk = .modifierChord([.control, .option])
    cfg.handsFree = .modifierChord([.control, .shift])
    cfg.pasteLast = ShortcutBinding(keyCode: 9, modifiers: [.control, .option])
    var engine = ShortcutEngine(config: cfg)

    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.control], rawFlags: lCtrl, timestamp: 1.0)).event == nil, "Ctrl alone does not start Ctrl+Opt PTT")
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [.control, .option], rawFlags: lCtrl | lOpt, timestamp: 1.05)).event == .startHold, "Ctrl+Opt starts hold")
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.option], rawFlags: lOpt, timestamp: 1.5)).event == .stopHold, "releasing Ctrl stops hold")
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [], rawFlags: 0, timestamp: 1.55)).event == nil, "releasing remaining Opt is quiet")

    // Pressing Ctrl+Opt+V quickly aborts the accidental PTT hold and triggers PasteLast cleanly.
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.control], rawFlags: lCtrl, timestamp: 2.0))
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [.control, .option], rawFlags: lCtrl | lOpt, timestamp: 2.05)).event == .startHold, "Ctrl+Opt starts hold before V")
    let vDown = engine.handle(.init(kind: .keyDown, keyCode: 9, modifiers: [.control, .option], rawFlags: lCtrl | lOpt, timestamp: 2.15))
    expect(vDown.event == .dismiss && vDown.swallow, "Ctrl+Opt+V aborts hold and swallows V down")
    // Release modifier before V -> PasteLast fires, and subsequent V keyUp is STILL swallowed!
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.option], rawFlags: lOpt, timestamp: 2.2)).event == .pasteLast, "releasing modifier fires PasteLast")
    let vUp = engine.handle(.init(kind: .keyUp, keyCode: 9, modifiers: [.option], rawFlags: lOpt, timestamp: 2.25))
    expect(vUp.swallow && vUp.event == nil, "V keyUp stays paired and swallowed")
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [], rawFlags: 0, timestamp: 2.3))

    // 2. Multi-modifier Hands-Free (⌃⇧) fires on clean release, NOT when pressing ⌃⇧T.
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.control], rawFlags: lCtrl, timestamp: 3.0))
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 56, modifiers: [.control, .shift], rawFlags: lCtrl | 0x2, timestamp: 3.05))
    expect(engine.handle(.init(kind: .keyDown, keyCode: 17, modifiers: [.control, .shift], rawFlags: lCtrl | 0x2, timestamp: 3.1)).event == nil, "Ctrl+Shift+T does not toggle HF")
    _ = engine.handle(.init(kind: .keyUp, keyCode: 17, modifiers: [.control, .shift], rawFlags: lCtrl | 0x2, timestamp: 3.15))
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 56, modifiers: [.control], rawFlags: lCtrl, timestamp: 3.2)).event == nil, "releasing Shift after T does not toggle HF")
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [], rawFlags: 0, timestamp: 3.25))

    // Clean Ctrl+Shift tap toggles Hands-Free on first modifier release.
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [.control], rawFlags: lCtrl, timestamp: 4.0))
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 56, modifiers: [.control, .shift], rawFlags: lCtrl | 0x2, timestamp: 4.05))
    expect(engine.handle(.init(kind: .flagsChanged, keyCode: 56, modifiers: [.control], rawFlags: lCtrl, timestamp: 4.1)).event == .toggleHandsFree, "clean Ctrl+Shift release toggles HF")
    _ = engine.handle(.init(kind: .flagsChanged, keyCode: 59, modifiers: [], rawFlags: 0, timestamp: 4.15))

    // 3. Side-specific Right Option release while Left Option is held.
    var sideCfg = AppConfig.default
    sideCfg.pushToTalk = ShortcutBinding(keyCode: 61, modifiers: [], isModifierOnly: true) // Right ⌥
    sideCfg.handsFree = ShortcutBinding(keyCode: 49, modifiers: [.fn], isModifierOnly: false) // Fn+Space
    var sideEngine = ShortcutEngine(config: sideCfg)
    expect(sideEngine.handle(.init(kind: .flagsChanged, keyCode: 61, modifiers: [.option], rawFlags: rOpt, timestamp: 1.0)).event == .startHold, "Right Opt starts hold")
    // Press Left Opt later (> 0.8s so no chord abort), then release Right Opt while Left Opt stays held.
    expect(sideEngine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [.option], rawFlags: rOpt | lOpt, timestamp: 2.0)).event == nil, "Left Opt after abort window keeps hold")
    expect(sideEngine.handle(.init(kind: .flagsChanged, keyCode: 61, modifiers: [.option], rawFlags: lOpt, timestamp: 2.2)).event == .stopHold, "releasing Right Opt stops hold even while Left Opt held")
    _ = sideEngine.handle(.init(kind: .flagsChanged, keyCode: 58, modifiers: [], rawFlags: 0, timestamp: 2.3))

    // 4. Holding bare Space + pressing Fn without active PTT does NOT lock into Fn+Space Hands-Free.
    expect(sideEngine.handle(.init(kind: .keyDown, keyCode: 49, modifiers: [], timestamp: 3.0)).event == nil, "bare Space down")
    expect(sideEngine.handle(.init(kind: .flagsChanged, keyCode: 63, modifiers: [.fn], timestamp: 3.05)).event == nil, "adding Fn to bare Space without active PTT must not trigger HF")
}

runTest("shortcut engine typing fast path matches the full path") {
    let solo = { (code: UInt16) in ShortcutBinding(keyCode: code, modifiers: [], isModifierOnly: true) }
    let bindings: [ShortcutBinding?] = [
        nil, solo(63), solo(61), .modifierChord([.control, .option]), .modifierChord([.control, .shift]),
        ShortcutBinding(keyCode: 49, modifiers: [.fn]), ShortcutBinding(keyCode: 9, modifiers: [.control, .option]),
        ShortcutBinding(keyCode: 96), ShortcutBinding(keyCode: 0, modifiers: [.control])
    ]
    let modifierKeys: [(UInt16, ModifierFlags)] = [(59, .control), (58, .option), (61, .option), (56, .shift), (63, .fn)]
    let keys: [UInt16] = [0, 9, 49, 53, 96, 17, 200, 61]
    var mismatches = 0
    var fast = 0
    for _ in 0..<400 {
        var config = AppConfig.default
        config.pushToTalk = bindings.randomElement()!
        config.handsFree = bindings.randomElement()!
        config.pasteLast = bindings.compactMap { $0 }.randomElement()!
        var full = ShortcutEngine(config: config)
        var quick = full
        var down: Set<UInt16> = []
        for step in 0..<200 {
            if Int.random(in: 0..<40) == 0 {
                let flag = Bool.random()
                full.setHudVisible(flag); quick.setHudVisible(flag)
            }
            let modifiers = modifierKeys.filter { down.contains($0.0) }.reduce(into: ModifierFlags()) { $0.formUnion($1.1) }
            var event: ShortcutKeyEvent
            if Bool.random() {
                let (code, _) = modifierKeys.randomElement()!
                if down.remove(code) == nil { down.insert(code) }
                let after = modifierKeys.filter { down.contains($0.0) }.reduce(into: ModifierFlags()) { $0.formUnion($1.1) }
                event = .init(kind: .flagsChanged, keyCode: code, modifiers: after)
            } else {
                event = .init(kind: Bool.random() ? .keyDown : .keyUp, keyCode: keys.randomElement()!, modifiers: modifiers, isRepeat: Int.random(in: 0..<4) == 0)
            }
            event.timestamp = Double(step) * 0.3
            let expected = full.handle(event)
            let actual: ShortcutDecision
            if quick.passesThrough(kind: event.kind, keyCode: event.keyCode) {
                fast += 1
                actual = ShortcutDecision()
            } else {
                actual = quick.handle(event)
            }
            if actual != expected { mismatches += 1 }
        }
    }
    expect(mismatches == 0, "\(mismatches) decisions differ")
    expect(fast > 1_000, "fast path is exercised (\(fast) events)")
}

runTest("cursor context smart spacing and capitalization") {
    expect(TextContextFormatter.format("Hello world", beforeCursor: nil, afterCursor: nil) == "Hello world", "no context leaves text unchanged")
    expect(TextContextFormatter.format("Hello world", beforeCursor: "", afterCursor: "") == "Hello world", "empty field keeps capital")
    expect(TextContextFormatter.format("Hello world", beforeCursor: "First sentence. ", afterCursor: "") == "Hello world", "after period keeps capital")
    expect(TextContextFormatter.format("Hello world", beforeCursor: "First line.\n", afterCursor: "") == "Hello world", "after newline keeps capital")
    expect(TextContextFormatter.format("World", beforeCursor: "Hello", afterCursor: "") == " world", "inserts leading space and lowercases mid-sentence")
    expect(TextContextFormatter.format("World", beforeCursor: "Hello ", afterCursor: "today") == "world ", "inserts trailing space when followed by word")
    expect(TextContextFormatter.format("World", beforeCursor: "Hello ", afterCursor: ".") == "world", "no trailing space before period")
    expect(TextContextFormatter.format("I'm here", beforeCursor: "Hello, ", afterCursor: "") == "I'm here", "preserves pronoun I'm mid-sentence")
    expect(TextContextFormatter.format("API key", beforeCursor: "the ", afterCursor: "") == "API key", "preserves acronym API mid-sentence")
    expect(TextContextFormatter.format("GitHub repo", beforeCursor: "my ", afterCursor: "") == "GitHub repo", "preserves PascalCase mid-sentence")
    expect(TextContextFormatter.format("Test", beforeCursor: "(", afterCursor: ")") == "test", "no space inside parens")
}

// Optional live streaming test: `swift run YapTests --live /path/to/16khz-mono-s16le.pcm`
let args = Array(CommandLine.arguments.dropFirst())
if args.count == 2 && args[0] == "--live" {
    let pcmPath = args[1]
    await Task.detached {
        do {
            let pcm = try Data(contentsOf: URL(fileURLWithPath: pcmPath))
            let samples: [Int16] = pcm.withUnsafeBytes { raw in
                Array(raw.bindMemory(to: Int16.self))
            }
            expect(AudioUtils.hasSpeech(samples: samples), "live audio passes local VAD")

            let session = GoogleSpeechSession()
            let chunkBytes = 16_000 // 0.5s chunks
            var offset = 0
            while offset < pcm.count {
                let end = min(offset + chunkBytes, pcm.count)
                session.sendAudio(pcm.subdata(in: offset..<end))
                offset = end
                if offset < pcm.count {
                    try await Task.sleep(nanoseconds: 100_000_000)
                }
            }
            let releaseTime = Date()
            let transcript = try await session.finish()
            let ms = Int(Date().timeIntervalSince(releaseTime) * 1000)
            print("  ✓ live Google WebChannel streaming (\(ms)ms post-release): \"\(transcript)\"")
            expect(!transcript.isEmpty, "live transcript is non-empty")
        } catch {
            runner.fail("  ✗ live Google WebChannel test failed: \(error)")
        }
    }.value
}

// MARK: - Fuzzy history search

do {
    func ranges(_ q: String, _ t: String) -> [Range<Int>]? { FuzzySearch.match(q, in: t)?.ranges }

    expect(ranges("prox", "The proxy selects this account") == [4..<8], "contiguous match highlights one run")
    expect(ranges("PROX", "the proxy") == [4..<8], "matching is case-insensitive")
    expect(ranges("gh pr", "Open the GitHub PR now") != nil, "query whitespace is ignored and characters may be skipped")
    expect(ranges("gh pr", "Open the GitHub PR now") == [9..<10, 12..<13, 16..<18], "skipped-character match highlights word starts")
    expect(FuzzySearch.match("xyz", in: "proxy") == nil, "out-of-order characters don't match")
    expect(FuzzySearch.match("", in: "anything") == nil, "empty query yields no match")
    expect(FuzzySearch.match("hello", in: "hel") == nil, "query longer than text doesn't match")

    // Prefers the word-start alignment over an earlier mid-word one.
    expect(ranges("run", "a brunch and run") == [13..<16], "best alignment wins over first occurrence")

    // Letters scattered across a long sentence are noise, not a match.
    let long = "Please check the overview of the deployment process and then report back on the results tomorrow"
    expect(FuzzySearch.match("prox", in: long) == nil, "scattered letters across a long transcript are rejected")
    expect(FuzzySearch.match("deploy", in: long)?.ranges == [33..<39], "real word in long transcript still matches")

    expect(ranges("shorcut", "set the shortcut for it") == [8..<12, 13..<16], "typo with a missing letter still matches and highlights")
    expect(FuzzySearch.match("release", in: "r xxxx e xxxx l xxxx e xxxx a xxxx s xxxx e") == nil, "a query can't be assembled from letters spread across many words")

    // Offsets are Characters, so emoji and accents don't shift highlights.
    expect(ranges("time", "👍 café time") == [7..<11], "highlight offsets count Characters, not UTF-16 units")

    let a = FuzzySearch.match("proxy", in: "proxy server")!.score
    let b = FuzzySearch.match("proxy", in: "pr ox y server")!.score
    expect(a > b, "contiguous match scores higher than a split one")

    // Plain ASCII is matched as bytes and everything else as Characters: both must agree. Trailing
    // "é"s force the Character path without being able to take part in a match.
    let alphabet = Array("aabcdeAB  .-/x1")
    var disagreements = 0
    var matched = 0
    for _ in 0..<4_000 {
        let text = String((0..<Int.random(in: 1...160)).map { _ in alphabet.randomElement()! })
        let query = FuzzySearch.prepare(String((0..<Int.random(in: 1...7)).map { _ in alphabet.randomElement()! }))
        let bytes = FuzzySearch.match(prepared: query, in: .init(text))
        if bytes != nil { matched += 1 }
        if bytes != FuzzySearch.match(prepared: query, in: .init(text + "é")) { disagreements += 1 }
    }
    expect(disagreements == 0 && matched > 100, "ASCII and Character matching agree (\(disagreements) differ, \(matched) matched)")
    expect(ranges("b", "a\r\nb") == [2..<3], "CRLF counts as one Character")
    expect(ranges("caf", "👍 Café") == [2..<5], "non-ASCII text still matches ASCII queries")
    expect(FuzzySearch.match("é", in: "cafe") == nil, "accented query doesn't match plain ASCII")

    let words = "the quick brown fox jumps over lazy dog yap dictation history scroll performance proxy GitHub issues".split(separator: " ")
    var rng = SystemRandomNumberGenerator()
    let corpus: [String] = (0..<1500).map { _ in
        (0..<Int.random(in: 3...120, using: &rng)).map { _ in String(words.randomElement(using: &rng)!) }.joined(separator: " ")
    }
    let candidates = corpus.map(FuzzySearch.Candidate.init)
    let prepared = FuzzySearch.prepare("gh iss")
    let start = Date()
    var hits = 0
    for c in candidates where FuzzySearch.match(prepared: prepared, in: c) != nil { hits += 1 }
    let ms = Date().timeIntervalSince(start) * 1000
    print("  fuzzy search over 1,500 transcripts: \(String(format: "%.2f", ms)) ms (\(hits) hits)")
    #if DEBUG
    // `swift run YapTests` (CI) is an unoptimized debug build, ~50× slower; the app ships optimized.
    print("  (debug build: per-keystroke budget only asserted in release builds)")
    #else
    expect(ms < 100, "fuzzy search over 1,500 transcripts stays under 100 ms per keystroke")
    #endif
}

runTest("configs from before the Models tab keep Yap Cloud and their fallback choice") {
    let legacy = Data(#"{"confirmDelete":true,"offlineFallbackEnabled":false,"handsFree":null,"pushToTalk":null}"#.utf8)
    let config = try JSONDecoder().decode(AppConfig.self, from: legacy)
    expect(config.transcriptionModel == .cloud, "legacy config defaults to Yap Cloud")
    expect(config.fallbackModel == .appleSpeech, "legacy fallback model is Apple Speech")
    expect(config.offlineFallbackEnabled == false, "legacy fallback toggle carries over")
}

runTest("an unknown model ID falls back to Yap Cloud without resetting other settings") {
    let future = Data(#"{"transcriptionModel":"whisper-9000","soundEffectsEnabled":true}"#.utf8)
    let config = try JSONDecoder().decode(AppConfig.self, from: future)
    expect(config.transcriptionModel == .cloud, "unknown model decodes to cloud")
    expect(config.soundEffectsEnabled == true, "other settings survive")
}

runTest("model settings round-trip through config.json") {
    var config = AppConfig()
    config.transcriptionModel = .parakeetUltra
    config.fallbackModel = .parakeetUltra
    let decoded = try JSONDecoder().decode(AppConfig.self, from: JSONEncoder().encode(config))
    expect(decoded == config, "round-trip preserves model settings")
}

runTest("transcription plan keeps chosen on-device models off the network") {
    var config = AppConfig()
    let none: Set<TranscriptionModelID> = []
    let ultra: Set<TranscriptionModelID> = [.parakeetUltra]

    expect(TranscriptionPlan.make(config: config, downloaded: none) == .init(primary: .cloud, fallback: .appleSpeech),
           "cloud falls back to Apple Speech by default")

    config.fallbackModel = .parakeetUltra
    expect(TranscriptionPlan.make(config: config, downloaded: ultra) == .init(primary: .cloud, fallback: .parakeetUltra),
           "cloud falls back to a downloaded Parakeet")
    expect(TranscriptionPlan.make(config: config, downloaded: none) == .init(primary: .cloud, fallback: .appleSpeech),
           "missing fallback model degrades to Apple Speech")

    config.offlineFallbackEnabled = false
    expect(TranscriptionPlan.make(config: config, downloaded: ultra) == .init(primary: .cloud, fallback: nil),
           "fallback off means no fallback")

    config.transcriptionModel = .parakeetUltra
    let local = TranscriptionPlan.make(config: config, downloaded: ultra)
    expect(local == .init(primary: .parakeetUltra, fallback: .appleSpeech), "Parakeet falls back on-device only")
    expect(!local.usesCloud, "no hosted session for an on-device model")

    let missing = TranscriptionPlan.make(config: config, downloaded: none)
    expect(missing == .init(primary: .appleSpeech, fallback: nil), "deleted Parakeet uses Apple Speech, never the cloud")

    config.transcriptionModel = .appleSpeech
    expect(TranscriptionPlan.make(config: config, downloaded: none) == .init(primary: .appleSpeech, fallback: nil),
           "Apple Speech has no fallback")
}

runTest("model catalog sizes and tiered on-device lineup") {
    expect(ModelCatalog.sizeLabel(bytes: 632_000_000) == "632 MB", "MB label")
    expect(ModelCatalog.sizeLabel(bytes: 4_300_000_000) == "4.3 GB", "GB label")
    expect(ModelCatalog.info(for: .bark3).isRecommended, "Underdog Bark 3.0 is the recommended local model")
    expect(!ModelCatalog.info(for: .cohereTranscribe2Nano).isRecommended, "Cohere Transcribe 2.0 Nano is not the default recommendation")
    expect(ModelCatalog.onDevice.first?.id == .bark3, "recommended model appears first")
    let downloadable = ModelCatalog.onDevice.filter(\.id.needsDownload)
    expect(downloadable.count == 5, "five downloadable local models")
    for info in downloadable {
        expect(info.downloadBytes != nil && info.creditURL != nil, "\(info.name) has size and credit")
        var cfg = AppConfig.default
        cfg.transcriptionModel = info.id
        expect(TranscriptionPlan.make(config: cfg, downloaded: [info.id]) == .init(primary: info.id, fallback: .appleSpeech),
               "\(info.id.rawValue) runs on-device and falls back only to Apple Speech")
        expect(TranscriptionPlan.make(config: cfg, downloaded: []) == .init(primary: .appleSpeech, fallback: nil),
               "missing \(info.id.rawValue) degrades to Apple Speech, never cloud")
    }
}

runTest("AudioUtils.trimSilence strips dead margins and ignores transient clicks") {
    let sr = 16_000
    let silence = [Int16](repeating: 0, count: sr)
    expect(AudioUtils.trimSilence(samples: silence).count == silence.count, "silence-only returns unchanged")

    // 500 ms silence with a 20 ms transient key click at 200 ms, then 500 ms 440 Hz tone, then 500 ms silence.
    var clip = [Int16](repeating: 0, count: sr / 2)
    for i in (sr / 5)..<(sr / 5 + 160) {
        clip[i] = (i % 2 == 0) ? 12_000 : -12_000
    }
    let tone = (0..<(sr / 2)).map { i in
        Int16(sin(2.0 * Double.pi * 440.0 * Double(i) / Double(sr)) * 10_000.0)
    }
    clip.append(contentsOf: tone)
    clip.append(contentsOf: [Int16](repeating: 0, count: sr / 2))

    let trimmed = AudioUtils.trimSilence(samples: clip, sampleRate: sr, prePadMs: 80, postPadMs: 120)
    // Expect ~700 ms (80 ms pre + 500 ms tone + 120 ms post), far shorter than 1500 ms.
    expect(trimmed.count >= Int(Double(sr) * 0.65) && trimmed.count <= Int(Double(sr) * 0.80),
           "trimmed clip keeps speech plus margins (got \(trimmed.count) samples)")
    expect(AudioUtils.hasSpeech(samples: trimmed), "trimmed clip still contains speech")
}

@MainActor
func testMicrophoneStartup() async {
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    let startup = MicrophoneStartup<Int>(queue: queue)
    let release = DispatchSemaphore(value: 0)
    let discarded = DispatchSemaphore(value: 0)
    let entered = DispatchSemaphore(value: 0)
    var timedOut = false
    startup.start(timeout: .milliseconds(150), open: { cancelled in
        entered.signal()
        _ = release.wait(timeout: .now() + 3)
        expect(cancelled(), "stalled open observes cancellation")
        return 1
    }, discard: { value in
        expect(value == 1, "only the expired recorder is discarded")
        discarded.signal()
    }) { result in
        if case .failure(MicrophoneStartup<Int>.Failure.timedOut) = result { timedOut = true }
        else { runner.fail("expired recorder reached the UI") }
    }
    for _ in 0..<100 where !timedOut { try? await Task.sleep(for: .milliseconds(10)) }
    expect(entered.wait(timeout: .now()) == .success, "hardware operation started")
    expect(timedOut, "main actor handles timeout while hardware is still blocked")
    release.signal()

    var opened: Int?
    startup.start(open: { _ in 2 }, discard: { _ in runner.fail("discarded retry") }) {
        opened = try? $0.get()
    }
    for _ in 0..<100 where opened == nil { try? await Task.sleep(for: .milliseconds(10)) }
    expect(opened == 2, "retry succeeds after driver recovers")
    func isSignalled(_ signal: DispatchSemaphore) -> Bool { signal.wait(timeout: .now()) == .success }
    var cleaned = false
    for _ in 0..<100 {
        if isSignalled(discarded) { cleaned = true; break }
        try? await Task.sleep(for: .milliseconds(10))
    }
    expect(cleaned, "late recorder cleaned up")

    queue.isSuspended = true
    startup.start(open: { _ in runner.fail("cancelled press opened microphone"); return 3 },
                  discard: { _ in }) { _ in runner.fail("cancelled press completed") }
    startup.cancel()
    queue.isSuspended = false
    await withCheckedContinuation { done in queue.addOperation { done.resume() } }
}

await testMicrophoneStartup()
runTest("cleanup is opt-in for new and existing installations") {
    var config = try JSONDecoder().decode(AppConfig.self, from: Data("{}".utf8))
    expect(!AppConfig.default.cleanupEnabled && !config.cleanupEnabled, "cleanup defaults off")
    config.cleanupEnabled = true
    let saved = try JSONEncoder().encode(config)
    expect(try JSONDecoder().decode(AppConfig.self, from: saved).cleanupEnabled, "cleanup preference persists")
}

runTest("cleanup atomization preserves lossless roundtrip") {
    let cases: [(String, [String])] = [
        ("So—um—the", ["So", "um", "the"]),
        ("嗯，useState很好。", ["嗯", "，", "useState", "很", "好", "。"]),
        ("a--um–b", ["a", "um", "b"]),
        ("--no-verify follow-up", ["--no-verify", "follow-up"]),
        ("https://x.test/a--b?q=中 a@b.test", ["https://x.test/a--b?q=中", "a@b.test"]),
        ("  “hello,”\tworld!  ", ["“hello,”", "world!"]),
    ]
    for (text, expected) in cases {
        let atoms = CleanupAtoms(text)
        expect(atoms.items.map(\.core) == expected, "atoms for \(text)")
        let rebuilt = atoms.leading + atoms.items.map { $0.core + $0.trailingSep }.joined()
        expect(rebuilt == text, "lossless roundtrip for \(text)")
    }
}

runTest("cleanup safety preserves protected speech and contextual like while allowing paired corrections") {
    func enforced(_ text: String, actions input: [CleanupAction], paired: [Bool]? = nil, cues: [Bool]? = nil) -> [CleanupAction] {
        let words = CleanupAtoms(text).items.map(\.core)
        var out = input
        CleanupSafety.enforce(
            words: words,
            actions: &out,
            paired: paired ?? Array(repeating: false, count: words.count),
            cues: cues ?? Array(repeating: false, count: words.count)
        )
        return out
    }

    // Protected tokens cannot be deleted by unpaired edits.
    for token in ["not", "don't", "never", "no", "3", "foo.bar", "--force", "a@b", "src/main", "Monday."] {
        let line = "keep \(token) here"
        let out = enforced(line, actions: [.keep, .deleteRestart, .keep])
        expect(out == [.keep, .keep, .keep], "protect \(token)")
    }

    // Contextual "like": grammatical/quotative stays, filler deletes.
    expect(enforced("I do like the layout", actions: [.keep, .keep, .deleteFiller, .keep, .keep])[2] == .keep, "grammatical like kept")
    expect(enforced("she was like wait", actions: [.keep, .keep, .deleteFiller, .keep])[2] == .keep, "quotative like kept")
    expect(enforced("meet at like 5 pm", actions: [.keep, .keep, .deleteFiller, .keep, .keep])[2] == .deleteFiller, "filler like deleted")

    // Leading filler unmerges from protected restart.
    let unmerged = enforced("Um, keep 8080 here", actions: [.deleteFiller, .keep, .deleteRestart, .keep])
    expect(unmerged == [.deleteFiller, .keep, .keep, .keep], "filler unmerges from protected number")

    // Never erase the entire line.
    expect(enforced("Um, uh", actions: [.deleteFiller, .deleteFiller]) == [.keep, .keep], "never erase all")

    // Paired clock correction across ASR-inserted `?` and bare `No,` cue succeeds, while mismatched count vetoes.
    let okTime = enforced(
        "At 5 pm? No, 6 pm.",
        actions: [.keep, .deleteCorrection, .deleteCorrection, .deleteCorrection, .keep, .keep],
        paired: [false, true, true, true, false, false],
        cues: [false, false, false, true, false, false]
    )
    expect(okTime == [.keep, .deleteCorrection, .deleteCorrection, .deleteCorrection, .keep, .keep], "paired clock correction allowed")

    let badTime = enforced(
        "At 5 pm? No, 6 people.",
        actions: [.keep, .deleteCorrection, .deleteCorrection, .deleteCorrection, .keep, .keep],
        paired: [false, true, true, true, false, false],
        cues: [false, false, false, true, false, false]
    )
    expect(badTime == Array(repeating: .keep, count: 6), "mismatched time-to-count vetoed")
}

runTest("test seams are inert without their environment variables") {
    expect(TestSeams.dataDir == nil && TestSeams.controlDir == nil && TestSeams.pasteboardName == nil, "no seams")
    expect(!TestSeams.isAutomated && !TestSeams.isInvisible, "windows and icons show normally")
    expect(AppPaths.dataDir().path.hasSuffix("Library/Application Support/Yap"), "real data directory")
    expect(AppPaths.defaults === UserDefaults.standard, "standard defaults")
    expect(TestAudio.wavPath == nil, "microphone")
    TestFaults.set([.micStall])
    expect(!TestFaults.trips(.micStall), "faults need YAP_TEST_FAULT or a control directory")
    TestFaults.set([])
    var evaluated = false
    TestTelemetry.emit(event: "x", data: { evaluated = true; return [:] }())
    expect(!TestTelemetry.isEnabled && !evaluated, "telemetry data is never built when off")
}

runTest("YAP_DATA_DIR resolves to an isolated directory") {
    expect(TestSeams.resolveDataDir(nil) == nil && TestSeams.resolveDataDir("") == nil, "unset and empty mean default")
    expect(TestSeams.resolveDataDir("/tmp/yap x/../yap-data")?.path == "/tmp/yap-data", "standardized path")
}

runTest("YAP_SPEECH_ENDPOINT accepts only usable http URLs") {
    let google = GoogleSpeechProtocol.endpoint
    expect(google.host == "speechs3proto2-pa.googleapis.com", "production endpoint unchanged")
    for bad in [nil, "", "not a url", "file:///tmp/x", "/relative", "http://"] as [String?] {
        expect(TestSeams.resolveURL(bad, default: google) == google, "\(bad ?? "nil") falls back")
    }
    let mock = "http://127.0.0.1:8765/s3web/prod/streaming/channel"
    expect(TestSeams.resolveURL(mock, default: google).absoluteString == mock, "override used as given")
}

runTest("seam variables reach a real process") {
    // Seams are read once per process, so check them set in a child running this same binary.
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("yap-seams-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    let log = dir.appendingPathComponent("events.jsonl")
    let child = Process()
    child.executableURL = URL(fileURLWithPath: CommandLine.arguments[0])
    child.arguments = ["--seam-child"]
    child.environment = ProcessInfo.processInfo.environment.merging([
        "YAP_DATA_DIR": dir.path, "YAP_TEST_HEADLESS": "1", "YAP_TEST_EVENT_LOG": log.path, "YAP_TEST_FAULT": "mic_stall, model_corrupt",
    ]) { $1 }
    let output = Pipe()
    child.standardOutput = output
    try child.run()
    let printed = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
    child.waitUntilExit()
    let expected = dir.standardizedFileURL.path
    expect(child.terminationStatus == 0, "child exits cleanly")
    expect(printed.contains("history=\(expected)/history\n"), "history inside YAP_DATA_DIR: \(printed)")
    expect(printed.contains("config=\(expected)/config.json\n"), "config inside YAP_DATA_DIR")
    expect(printed.contains("models=\(expected)/models\n"), "models inside YAP_DATA_DIR")
    expect(printed.contains("trips=true,false\n"), "only the listed faults trip")
    expect(printed.contains("invisible=true\n"), "automated runs are invisible unless asked otherwise")
    let events = try String(contentsOf: log, encoding: .utf8).split(separator: "\n").map {
        try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any]
    }
    expect(events.compactMap { $0?["event"] as? String } == ["fault_injected", "probe"], "one line per event")
    expect(events.allSatisfy { $0?["ts_ms"] is Int && $0?["mono_ms"] is Double }, "timestamps")
    expect((events.last??["data"] as? [String: Any])?["text"] as? String == "naïve \n 😀", "data survives JSON")
    expect(FileManager.default.fileExists(atPath: dir.appendingPathComponent("defaults.plist").path), "defaults stay inside")
}

runTest("fault lists reject typos") {
    expect(try TestFaults.parse("") == [] && TestFaults.parse("none") == [], "no faults")
    expect(try TestFaults.parse("mic_disconnect, clipboard_busy") == [.micDisconnect, .clipboardBusy], "list")
    var rejected = false
    do { _ = try TestFaults.parse("mic_disconect") } catch { rejected = true }
    expect(rejected, "a misspelled fault must not run as no fault")
}

runTest("test audio decodes 16 kHz mono PCM and rejects anything else") {
    let samples: [Int16] = [0, 1, -1, 32_767, -32_768, 1_234]
    let wav = AudioUtils.encodeWAV(samples: samples)
    expect(try TestAudio.decodeWAV(wav) == samples, "round trip")
    for (data, message) in [
        (AudioUtils.encodeWAV(samples: samples, sampleRate: 44_100), "44.1 kHz"),
        (Data("not a wav file".utf8), "junk"), (Data(), "empty"), (wav.prefix(20), "truncated header"),
    ] {
        var rejected = false
        do { _ = try TestAudio.decodeWAV(data) } catch { rejected = true }
        expect(rejected, "rejects \(message)")
    }
}

// Opt in with the directory installed by Models → Clean up dictation. No network in normal tests.
if let path = ProcessInfo.processInfo.environment["YAP_CLEANUP_TEST_DIR"] {
    runTest("real Core ML cleanup for each recognizer") {
        let tagger = try CleanupTagger(directory: URL(fileURLWithPath: path))
        let fixture = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .deletingLastPathComponent().appendingPathComponent("cleanup.tsv")
        for row in try String(contentsOf: fixture, encoding: .utf8).split(separator: "\n") {
            let pair = row.split(separator: "\t")
            let actual = try tagger.clean(String(pair[0]), source: .cloud)
            expect(actual == pair[1], "cloud input \(pair[0]) got \(actual)")
        }
        let prefix = String(repeating: "This is a test of the system. ", count: 76)
        let long = prefix + "Let's meet on Tuesday, sorry, Wednesday."
        let result = try tagger.clean(long, source: .parakeetUltra)
        expect(result.hasSuffix("Let's meet on Wednesday."), "correction beyond the first Core ML window")

        // Real Parakeet Ultra recordings from user tests.
        expect(
            try tagger.clean("Hey, can we meet tomorrow at 5 pm? No, 6 pm.", source: .parakeetUltra)
                == "Hey, can we meet tomorrow at 6 pm.",
            "parakeet clip 1"
        )
        expect(
            try tagger.clean("Hey, can we meet at 5 pm? Um no, 6 pm.", source: .parakeetUltra)
                == "Hey, can we meet at 6 pm.",
            "parakeet clip 2a"
        )
        expect(
            try tagger.clean("Hey, can we meet at 5 pm? Uh no, 6 pm.", source: .parakeetUltra)
                == "Hey, can we meet at 6 pm.",
            "parakeet clip 2b"
        )
        expect(
            try tagger.clean("Hey, could you please give me a microphone no, I mean uh microphone stand.", source: .parakeetUltra)
                == "Hey, could you please give me a microphone stand.",
            "parakeet microphone correction"
        )
        expect(
            try tagger.clean("Hey, this seems to work, but um I'm not really sure if we can meet at like 5 pm. I mean uh sorry 6 pm.", source: .parakeetUltra)
                == "Hey, this seems to work, but, I'm not really sure if we can meet at 6 pm.",
            "parakeet clip 3"
        )
        let clip4b = try tagger.clean("Can we meet at five pm? No, six pm tomorrow.", source: .parakeetUltra)
        expect(
            clip4b == "Can we meet at six pm tomorrow." || clip4b == "Can we meet at 6 pm tomorrow.",
            "parakeet clip 4b got \(clip4b)"
        )
        expect(
            try tagger.clean("Hey, can we go out for coffee at 5? No, 6 p.m.", source: .cohereTranscribe2Nano)
                == "Hey, can we go out for coffee at 6 p.m.",
            "cohere coffee bare-hour to clock correction"
        )
        for source in TranscriptionModelID.allCases {
            expect(
                try tagger.clean("Can we meet at park in five no like ten minutes?", source: source)
                    == "Can we meet at park in ten minutes?",
                "clip 5 unpunctuated for \(source)"
            )
            expect(
                try tagger.clean("Can we meet at park in five, no, like ten minutes?", source: source)
                    == "Can we meet at park in ten minutes?",
                "clip 5 with commas for \(source)"
            )
        }
        expect(
            try tagger.clean("Give me five minutes, no, like ten minutes.", source: .parakeetUltra)
                == "Give me ten minutes.",
            "parakeet count with filler like"
        )
        expect(
            try tagger.clean("Book two, no, like three tickets.", source: .parakeetUltra)
                == "Book three tickets.",
            "parakeet tickets with filler like"
        )
        for source in TranscriptionModelID.allCases {
            let keptDay = try tagger.clean("Can we meet at five pm tomorrow? Uh no, six pm.", source: source)
            expect(keptDay.contains("tomorrow"), "preserve day for \(source) got \(keptDay)")
            let mismatched = "Meet at 5 pm? Um no, 6 people."
            expect(try tagger.clean(mismatched, source: source) == mismatched, "keep unmatched time for \(source)")
            let clean = "I don't want to delete --force or port 8080."
            expect(try tagger.clean(clean, source: source) == clean, "unchanged for \(source)")
        }
    }
}

print("Done: \(runner.passed) checks passed, \(runner.failed) failed.")
exit(runner.failed == 0 ? 0 : 1)
