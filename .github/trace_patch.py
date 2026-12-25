"""Adds timings to a copy of the sources: every step of a paste, and when another app took the clipboard."""
import pathlib, sys
root = pathlib.Path(sys.argv[1])
def patch(name, pairs):
    p = root / name; s = p.read_text()
    for old, new in pairs:
        assert s.count(old) == 1, (s.count(old), old); s = s.replace(old, new)
    p.write_text(s)
patch("Sources/Yap/ClipboardPaster.swift", [
    ("/// Pastes text into the focused app with Cmd+V while", '''enum Steps {
    nonisolated(unsafe) static var began = 0.0, line = ""
    static func now() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e6 }
    static func start() { began = now(); line = "" }
    static func mark(_ name: String) { line += " \\(name)=" + String(format: "%.2f", now() - began) }
}

/// Pastes text into the focused app with Cmd+V while'''),
    ("        isPasting = true\n", "        isPasting = true\n        Steps.mark(\"paste\")\n"),
    ("        // 2. Check Accessibility permission", "        Steps.mark(\"modifiers\")\n        // 2. Check Accessibility permission"),
    ("        // 3. Adjust spacing", "        Steps.mark(\"trusted\")\n        // 3. Adjust spacing"),
    ("        // 4. Borrow the clipboard.\n", "        // 4. Borrow the clipboard.\n        Steps.mark(\"context\")\n"),
    ("        await Self.pause(milliseconds: isQuiet ? Self.quietSettleMilliseconds : Self.settleMilliseconds)\n", '''        Steps.mark("lent")
        let settling = Steps.now(), settle = Double(isQuiet ? Self.quietSettleMilliseconds : Self.settleMilliseconds)
        var noticed = false
        while Steps.now() - settling < settle {
            await Self.pause(milliseconds: 1)
            if !noticed, pasteboard.changeCount != lent { noticed = true; fputs("NOTICED \\(Steps.now() - settling)\\n", stderr) }
        }
        Steps.mark("settled")
'''),
    ("        // 6. Wait for the focused app to read the text.\n", "        Steps.mark(\"posted\")\n        // 6. Wait for the focused app to read the text.\n"),
    ("        report?.fetchedAt = provider.fetchedAt\n", "        report?.fetchedAt = provider.fetchedAt\n        if let at = provider.fetchedAt { Steps.line += \" read=\" + String(format: \"%.2f\", Steps.now() - Steps.began - Date().timeIntervalSince(at) * 1000) }\n        fputs(\"STEPS\\(Steps.line)\\n\", stderr)\n"),
    ("        // A clipboard manager read it already.", "        // A clipboard manager read it already."),
])
patch("Sources/Yap/AppDelegate.swift", [
    ("        if TestTelemetry.isEnabled { testTrace = TestTrace(releasedAt: Date()) }\n", "        if TestTelemetry.isEnabled { testTrace = TestTrace(releasedAt: Date()) }\n        Steps.start()\n"),
    ("        if case .success = recording { session?.finishAudio() }\n", "        if case .success = recording { session?.finishAudio() }\n        Steps.mark(\"audio_sent\")\n"),
    ("                let text: String\n                var source = plan.primary\n", "                Steps.mark(\"speech_check\")\n                let text: String\n                var source = plan.primary\n"),
    ("                let raw = text.trimmingCharacters(in: .whitespacesAndNewlines)\n", "                let raw = text.trimmingCharacters(in: .whitespacesAndNewlines)\n                Steps.mark(\"transcript\")\n"),
])
