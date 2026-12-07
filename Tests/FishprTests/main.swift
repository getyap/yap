import FishprCore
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

print("Running FishprCore tests...")

runTest("hold mode starts on press and stops on release") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: false) == .start, "press starts")
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: false) == nil, "repeat ignored")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: false) == .stop, "release stops")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: false) == nil, "extra release ignored")
}

runTest("toggle mode toggles once per press") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: true) == .toggle, "first press toggles")
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: true) == nil, "repeat ignored")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: true) == nil, "release ignored")
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: true) == .toggle, "second press toggles")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: true) == nil, "second release ignored")
}

runTest("changing mode mid-hold finishes old gesture") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: false) == .start, "press in hold")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: true) == .stop, "release stops old hold")
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: true) == .toggle, "next press toggles")
}

runTest("changing mode mid-toggle finishes old gesture") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: true) == .toggle, "press in toggle")
    expect(sm.handle(.released, action: .pushToTalk, toggleMode: false) == .stop, "release stops after switch to hold")
    expect(sm.handle(.pressed, action: .pushToTalk, toggleMode: false) == .start, "next press starts hold")
}

runTest("escape and paste-last keep release semantics") {
    var sm = ShortcutStateMachine()
    expect(sm.handle(.pressed, action: .dismiss, toggleMode: false) == .dismiss, "esc press dismisses")
    expect(sm.handle(.pressed, action: .dismiss, toggleMode: false) == nil, "esc repeat ignored")
    expect(sm.handle(.released, action: .dismiss, toggleMode: false) == nil, "esc release ignored")
    expect(sm.handle(.pressed, action: .dismiss, toggleMode: false) == .dismiss, "next esc dismisses")

    expect(sm.handle(.pressed, action: .pasteLast, toggleMode: false) == nil, "paste-last press ignored")
    expect(sm.handle(.released, action: .pasteLast, toggleMode: false) == .pasteLast, "paste-last acts on release")
}

runTest("shortcut display strings") {
    expect(ShortcutBinding.defaultPushToTalk.displayString == "⌃Space", "default PTT")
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

runTest("history save, list, delete, and ID validation") {
    expect(HistoryStore.isValidID("2026-10-06_14-03-22"), "valid ID")
    expect(HistoryStore.isValidID("2026-10-06_14-03-22-2"), "valid suffixed ID")
    expect(!HistoryStore.isValidID("2026-10-06_14-03-22-"), "trailing dash invalid")
    expect(!HistoryStore.isValidID("../etc/passwd"), "path traversal invalid")

    let tmpDir = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: tmpDir) }

    let e1 = try HistoryStore.save(text: "First note", samples: [0, 100, -100, 0], in: tmpDir)
    let e2 = try HistoryStore.save(text: "Second note", samples: [0, 200, -200, 0], in: tmpDir)
    let listed = HistoryStore.list(in: tmpDir)
    expect(listed.count == 2, "two entries saved")
    expect(Set(listed.map(\.text)) == Set(["First note", "Second note"]), "both texts match")
    expect(FileManager.default.fileExists(atPath: e1.audioURL.path), "e1 wav exists")
    expect(FileManager.default.fileExists(atPath: e2.audioURL.path), "e2 wav exists")

    try HistoryStore.delete(id: e1.id, in: tmpDir)
    expect(HistoryStore.list(in: tmpDir).count == 1, "one entry after delete")
}

runTest("config JSON round-trip") {
    let tmpFile = FileManager.default.temporaryDirectory
        .appendingPathComponent(UUID().uuidString)
        .appendingPathComponent("config.json")
    defer { try? FileManager.default.removeItem(at: tmpFile.deletingLastPathComponent()) }

    var cfg = AppConfig.default
    cfg.shortcutMode = .toggle
    cfg.pushToTalk = ShortcutBinding(keyCode: 61, isModifierOnly: true)
    cfg.confirmDelete = false
    cfg.selectedMicUID = "BuiltInMicrophoneDevice"
    cfg.soundEffectsEnabled = true
    cfg.muteMediaWhileDictating = false
    cfg.offlineFallbackEnabled = false
    cfg.smartContextFormatting = false
    try ConfigStore.save(cfg, to: tmpFile)
    expect(ConfigStore.load(from: tmpFile) == cfg, "config round-trips cleanly")

    // Legacy v0.1.0 config without new fields still decodes with defaults.
    let legacyJSON = """
    {"confirmDelete":false,"pasteLast":{"isModifierOnly":false,"keyCode":9,"modifiers":3},"pushToTalk":{"isModifierOnly":false,"keyCode":49,"modifiers":1},"shortcutMode":"hold"}
    """
    try Data(legacyJSON.utf8).write(to: tmpFile)
    let loadedLegacy = ConfigStore.load(from: tmpFile)
    expect(loadedLegacy.confirmDelete == false, "legacy confirmDelete preserved")
    expect(loadedLegacy.selectedMicUID == nil, "legacy selectedMicUID defaults to nil")
    expect(loadedLegacy.soundEffectsEnabled == false, "legacy soundEffectsEnabled defaults to false")
    expect(loadedLegacy.muteMediaWhileDictating == true, "legacy muteMediaWhileDictating defaults to true")
    expect(loadedLegacy.offlineFallbackEnabled == true, "legacy offlineFallbackEnabled defaults to true")
    expect(loadedLegacy.smartContextFormatting == true, "legacy smartContextFormatting defaults to true")
}

runTest("solo modifier Fn normalization") {
    expect(ShortcutBinding.normalizedModifierKeyCode(179) == 63, "alternate Globe keyCode normalizes to 63")
    expect(ShortcutBinding.isModifierKeyCode(179), "179 recognized as modifier key")
    expect(ShortcutBinding(keyCode: 63, isModifierOnly: true).displayString == "Fn", "Fn displays cleanly")
    expect(ShortcutBinding(keyCode: 179, isModifierOnly: true).displayString == "Fn", "179 displays as Fn")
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

// Optional live streaming test: `swift run FishprTests --live /path/to/16khz-mono-s16le.pcm`
let args = Array(CommandLine.arguments.dropFirst())
if args.count == 2 && args[0] == "--live" {
    let pcmPath = args[1]
    let sem = DispatchSemaphore(value: 0)
    Task.detached {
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
        sem.signal()
    }
    sem.wait()
}

print("Done: \(runner.passed) checks passed, \(runner.failed) failed.")
exit(runner.failed == 0 ? 0 : 1)
