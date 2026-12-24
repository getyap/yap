import Foundation
import YapCore

/// Component timings for `YapTests --bench-json <path>`. They cover YapCore calls in isolation and
/// say nothing about whole-app latency, which `testing/runners/macos_runner.py` measures.
///
/// The runner also compiles this file against older checkouts to compare releases, with
/// `YAP_BENCH_LEGACY_CORE` for v0.8.0 and earlier. Keep it free of anything newer than that API
/// outside `#if`.
enum ComponentBench {
    static func run(writingTo output: URL) throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("yap-bench-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: root) }
        let history = root.appendingPathComponent("history")
        try writeHistory(count: 900, to: history)

        var report: [String: Any] = [
            "schema": 1,
            "kind": "components",
            "execution_mode": "component_in_process",
        ]
        report["history_list_ms"] = summary(measure(iterations: 60) {
            precondition(HistoryStore.list(in: history).count == 900)
        })
        report["history_latest_ms"] = summary(measure(iterations: 200) {
            #if YAP_BENCH_LEGACY_CORE
            let latest = HistoryStore.list(in: history).first
            #else
            let latest = HistoryStore.latest(in: history)
            #endif
            precondition(latest != nil)
        })
        report["fuzzy_search_1500_ms"] = summary(fuzzySearch())
        report["shortcut_engine_us"] = summary(shortcutEvents())
        report["recording_storage_bytes_per_10s"] = try recordingBytes(in: root.appendingPathComponent("audio"))
        report["raw_wav_bytes_per_10s"] = 320_000

        try JSONSerialization.data(withJSONObject: report, options: [.prettyPrinted, .sortedKeys]).write(to: output)
        print("Wrote \(output.path)")
    }

    // MARK: - Workloads

    private static let words = """
    the quick meeting about deploying our release notes should happen before friday because every \
    customer wants faster search and smaller recordings while the team reviews shortcuts settings \
    history cleanup models and the offline fallback for travel days without any network connection
    """.split(separator: " ").map(String.init)

    /// Fixed generator so every run and every build sees the same text.
    private struct Generator {
        var state: UInt64
        mutating func next(below bound: Int) -> Int {
            state = state &* 6_364_136_223_846_793_005 &+ 1_442_695_040_888_963_407
            return Int((state >> 33) % UInt64(bound))
        }
    }

    private static func transcripts(_ count: Int) -> [String] {
        var random = Generator(state: 42)
        return (0..<count).map { _ in
            (0..<(6 + random.next(below: 30))).map { _ in words[random.next(below: words.count)] }.joined(separator: " ")
        }
    }

    private static func writeHistory(count: Int, to directory: URL) throws {
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        for (index, text) in transcripts(count).enumerated() {
            let id = String(format: "2026-%02d-%02d_%02d-%02d-00",
                            index / 280 + 1, index / 10 % 28 + 1, index % 10 + 8, index % 60)
            try Data(text.utf8).write(to: directory.appendingPathComponent("\(id).txt"))
            // Only the name matters for listing.
            try Data().write(to: directory.appendingPathComponent("\(id).m4a"))
        }
    }

    /// One keystroke in History's search box over 1,500 prepared transcripts.
    private static func fuzzySearch() -> [Double] {
        let candidates = transcripts(1_500).map(FuzzySearch.Candidate.init)
        let queries = ["d", "dply", "release notes", "ofline falback", "smaller recordings", "zzqx"]
        return queries.flatMap { query in
            measure(iterations: 25) {
                let prepared = FuzzySearch.prepare(query)
                var matches = 0
                for candidate in candidates where FuzzySearch.match(prepared: prepared, in: candidate) != nil {
                    matches += 1
                }
                precondition(matches <= candidates.count)
            }
        }
    }

    /// Microseconds per key event: ordinary typing with a push-to-talk hold every 20 letters.
    private static func shortcutEvents() -> [Double] {
        var engine = ShortcutEngine(config: .default)
        var events: [ShortcutKeyEvent] = []
        for index in 0..<1_000 {
            let key = UInt16(index % 12)
            events.append(ShortcutKeyEvent(kind: .keyDown, keyCode: key, modifiers: [], rawFlags: 0, isRepeat: false, timestamp: Double(index)))
            events.append(ShortcutKeyEvent(kind: .keyUp, keyCode: key, modifiers: [], rawFlags: 0, isRepeat: false, timestamp: Double(index)))
            if index % 20 == 0 {
                events.append(ShortcutKeyEvent(kind: .flagsChanged, keyCode: 63, modifiers: [.fn], rawFlags: 0x80_0000, isRepeat: false, timestamp: Double(index)))
                events.append(ShortcutKeyEvent(kind: .flagsChanged, keyCode: 63, modifiers: [], rawFlags: 0, isRepeat: false, timestamp: Double(index) + 0.9))
            }
        }
        var emitted = 0
        let samples = measure(iterations: 300) {
            for event in events {
                #if !YAP_BENCH_LEGACY_CORE
                // The event tap asks this first, so ordinary typing never reaches `handle`.
                if engine.passesThrough(kind: event.kind, keyCode: event.keyCode) { continue }
                #endif
                if engine.handle(event).event != nil { emitted += 1 }
            }
        }
        precondition(emitted > 0, "push-to-talk never fired")
        return samples.map { $0 * 1_000 / Double(events.count) }
    }

    /// Bytes on disk for a saved 10 s dictation (320,000 as raw PCM).
    private static func recordingBytes(in directory: URL) throws -> Int {
        var random = Generator(state: 7)
        let samples: [Int16] = (0..<160_000).map { index in
            let time = Double(index) / 16_000
            let syllable = 0.5 + 0.5 * sin(2 * .pi * 3.5 * time)
            let voice = sin(2 * .pi * 140 * time) + 0.6 * sin(2 * .pi * 720 * time) + 0.3 * sin(2 * .pi * 1_900 * time)
            let noise = Double(random.next(below: 200) - 100) / 1_000
            return Int16((voice / 2 * syllable + noise) * 9_000)
        }
        let entry = try HistoryStore.save(text: "bench", samples: samples, in: directory)
        return try FileManager.default.attributesOfItem(atPath: entry.audioURL.path)[.size] as? Int ?? 0
    }

    // MARK: - Statistics

    /// Milliseconds per call, after a short warm-up.
    private static func measure(iterations: Int, _ body: () -> Void) -> [Double] {
        for _ in 0..<max(3, iterations / 10) { body() }
        return (0..<iterations).map { _ in
            let start = DispatchTime.now().uptimeNanoseconds
            body()
            return Double(DispatchTime.now().uptimeNanoseconds - start) / 1e6
        }
    }

    private static func summary(_ samples: [Double]) -> [String: Any] {
        let sorted = samples.sorted()
        func percentile(_ p: Double) -> Double {
            sorted[min(sorted.count - 1, Int((p * Double(sorted.count)).rounded(.up)) - 1)]
        }
        return ["median": percentile(0.5), "p95": percentile(0.95), "p99": percentile(0.99), "samples": sorted.count]
    }
}
