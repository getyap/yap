#!/usr/bin/env python3
"""Runs Yap's test suites on Linux, against the real release binary in an isolated desktop session.

    linux_runner.py replay --scenarios FILE --cloud-url URL --control-url URL --output FILE
    linux_runner.py bench  --output FILE [--iterations N] [--binary FILE] [--label TEXT] [--cloud-url URL]
    linux_runner.py soak   --profile smoke|extended [--dictations N] [--window-cycles N]
                           [--duration-secs S] --cloud-url URL --output FILE
    linux_runner.py faults --cloud-url URL --control-url URL --output FILE
    linux_runner.py ui     --cloud-url URL --control-url URL --output FILE

Reports follow testing/gate/report.py. See testing/ui/linux/session.py for the session, what is real
in it and how to choose the display stack (YAP_TEST_DISPLAY). Exits with 0 only if all is well.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import statistics
import subprocess
import sys
import threading
import time
import urllib.request
import wave
from pathlib import Path

TESTING = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TESTING / "ui/linux"))
import session  # noqa: E402

RELEASE = session.REPO / "linux/target/release/yap"
CLEANUP_URL = "https://github.com/anomalyco/hex/releases/download/model-cleanup-tagger-3/HexCleanupTagger-3-onnx.zip"
CLEANUP_HASH = "e8e468e3e36b45a0c62f6aab136a49ecb0de451e43690f02bffe5303140c42ce"
CTRL_F5 = 0x0400_0000 | 0x0100_0034
ON_X11 = "Yap can only restore the clipboard on Wayland, with ext-data-control"
PROFILES = {"smoke": (120, 20), "extended": (3000, 200)}


# --------------------------------------------------------------------------------------- replay


def replay(args: argparse.Namespace) -> dict:
    from driver import Cloud
    from results import Suite
    from session import Desktop

    spec = json.loads(args.scenarios.read_text(encoding="utf-8"))
    cloud = Cloud(args.cloud_url, args.control_url)
    with Desktop() as desktop, Suite("replay", desktop) as suite:
        stage = Stage(desktop, cloud, args.binary)
        for scenario in spec["scenarios"]:
            if args.only and scenario["id"] not in args.only:
                continue
            run = getattr(stage, scenario["id"], None)
            with suite.result(scenario["id"]) as check:
                if run is None:
                    raise NotImplementedError("the Linux runner doesn't know this scenario")
                cloud.reset()
                cloud.configure(**scenario.get("cloud", spec["defaults"]["cloud"]))
                try:
                    run(check, scenario)
                finally:
                    cloud.reset()
                    stage.clean_up()
    return suite.report


class Stage:
    """One method for each scenario, named after its ID. They share an editor and a keyboard."""

    def __init__(self, desktop, cloud, binary: Path) -> None:
        from a11y import Typist
        from driver import Clipboard, Editor

        self.desktop, self.cloud, self.binary = desktop, cloud, binary
        self.clipboard = Clipboard(desktop)
        self.typist = Typist(desktop)
        self.keys = self.typist.keys
        self.editor = Editor(desktop)
        self.running: list = []

    def yap(self, scenario: dict, case: dict | None = None, **config):
        from driver import Yap

        settings = scenario.get("config", {}) | (case or {}).get("config", {}) | config
        yap = Yap(self.desktop, self.cloud, self.binary, config=settings)
        self.running.append(yap)
        return yap

    def clean_up(self) -> None:
        for yap in self.running:
            yap.__exit__()
        self.running.clear()
        if self.keys:
            self.keys.release_all()

    def audio(self, name: str) -> Path:
        from driver import AUDIO
        return AUDIO / name

    def restored_clipboard(self, check, name: str, expected: str) -> None:
        if self.desktop.is_kwin:
            check.equal(name, self.clipboard.get(), expected)
        else:
            check.skip(name, ON_X11)

    # Actions, with the keyboard where the desktop has global shortcuts, else through Yap's test hook

    def press(self, yap, action: str) -> None:
        keys = self.keys
        if keys is None:
            return yap.action({"hold_down": "hold", "hold_up": "release"}.get(action, action))
        if action == "hold_down":
            keys.press(keys.CTRL, keys.SPACE)
        elif action == "hold_up":
            keys.release(keys.CTRL, keys.SPACE)
        elif action == "hands-free":
            keys.tap(keys.CTRL, keys.SHIFT, keys.SPACE)
        elif action == "dismiss":
            keys.tap(keys.ESC)
        elif action == "paste-last":
            keys.tap(keys.CTRL, keys.ALT, ord("v"))

    def label_keys(self, check) -> None:
        if self.keys is None:
            check.simulated("no global shortcuts under Xvfb; shortcut events were sent to Yap over D-Bus")
        else:
            check.note("real key presses through KWin and KGlobalAccel")

    def failure_shown(self, check, yap, since: int) -> dict:
        """Yap says that transcribing failed, keeps the audio and pastes nothing."""
        failed = yap.wait_event("transcribe_failed", since, 45)
        yap.wait_event("idle", since)
        check.equal("the HUD shows the failure", yap.status()["state"], "failed")
        check.true("the audio is kept", failed["retained_for_retry"])
        check.equal("nothing is pasted", self.editor.text, "")
        return failed

    def retry(self, yap) -> int:
        # The HUD isn't in the accessibility tree, so its Retry button is pressed through the hook.
        since = yap.mark()
        yap.action("retry")
        yap.wait_event("idle", since, 45)
        return since

    # Scenarios

    def dictate_cloud_cleanup_off(self, check, scenario: dict) -> None:
        expect = scenario["expect"]
        self.clipboard.set(scenario["setup"]["clipboard"])
        with self.yap(scenario) as yap:
            self.editor.reset()
            since = yap.dictate(self.audio(scenario["audio"]))
            done = yap.wait_event("transcribe_done", since)
            check.equal("engine", done["engine"], "cloud")
            check.equal("pasted", self.editor.text, expect["pasted"])
            check.equal("history", yap.history_texts(), [expect["history_latest"]])
            self.restored_clipboard(check, "clipboard", expect["clipboard_after"])
            check.true("the cloud was asked",
                       self.cloud.speech_requests() >= expect["min_speech_requests"])
            check.equal("the server saw no protocol errors", self.cloud.stats()["protocol_errors"], [])

    def dictate_cloud_cleanup_on(self, check, scenario: dict) -> None:
        from driver import install_cleanup_model

        raw = {"meeting_correction.wav": "Let's meet on Tuesday, sorry, Wednesday."}
        yap = self.yap(scenario)
        has_model = install_cleanup_model(yap)
        with yap:
            for dictation in scenario["dictations"]:
                self.editor.reset()
                since = yap.dictate(self.audio(dictation["audio"]))
                expect, pasted = dictation["expect"], self.editor.text
                if not has_model:
                    if dictation["audio"] in raw:
                        check.equal("pastes the raw transcript without the model", pasted,
                                    raw[dictation["audio"]])
                    continue
                check.equal("cleanup ran", len(yap.events(since, "cleanup_done")), 1)
                if "pasted" in expect:
                    check.equal("pasted", pasted, expect["pasted"])
                for kept in expect.get("pasted_keeps", []):
                    check.true(f"keeps {kept!r}", kept in pasted, pasted)
                check.equal("history has the cleaned text", yap.history_texts()[0], pasted)
            if not has_model:
                check.skip("cleanup", "couldn't get the cleanup model; set YAP_TEST_CLEANUP_ARCHIVE")
                return
            check.note("with the real cleanup model")
            cases = json.loads((TESTING / "fixtures/cleanup_cases.json").read_text())["cases"]
            for case in cases:
                self.cloud.configure(next_transcripts=[case["input"]])
                self.editor.reset()
                yap.dictate(self.audio("context_continuation.wav"), live=False)
                if "expected" in case:
                    check.equal(case["id"], self.editor.text, case["expected"])
                for kept in case.get("keeps", []):
                    check.true(f"{case['id']} keeps {kept!r}", kept in self.editor.text, self.editor.text)

    def smart_context_paste(self, check, scenario: dict) -> None:
        expect = scenario["expect"]
        with self.yap(scenario) as yap:
            self.editor.reset(scenario["setup"]["text_before_cursor"])
            since = yap.dictate(self.audio(scenario["audio"]))
            paste = yap.wait_event("paste_done", since)
            check.true("Yap read the text before the cursor", paste["smart_context"])
            check.equal("pasted", paste["pasted_text"], expect["pasted"])
            check.equal("document", self.editor.text, expect["document"])
            check.equal("history", yap.history_texts(), [expect["history_latest"]])

    def clipboard_preservation(self, check, scenario: dict) -> None:
        self.clipboard.set(scenario["setup"]["clipboard"])
        with self.yap(scenario) as yap:
            self.editor.reset()
            yap.dictate(self.audio(scenario["audio"]))
            check.equal("pasted", self.editor.text, scenario["expect"]["pasted"])
            self.restored_clipboard(check, "clipboard", scenario["expect"]["clipboard_after"])
            if self.desktop.is_kwin:
                # Binary data that isn't text.
                image = bytes(range(256)) * 64
                subprocess.run(["wl-copy", "--type", "image/png"], input=image, check=True,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                self.editor.reset()
                yap.dictate(self.audio(scenario["audio"]), live=False)
                kept = subprocess.run(["wl-paste", "--type", "image/png"], capture_output=True).stdout
                check.true("an image survives too", kept == image, f"{len(kept)} bytes came back")

    def paste_last_and_copy_last(self, check, scenario: dict) -> None:
        expect = scenario["expect"]
        self.clipboard.set(scenario["setup"]["clipboard"])
        with self.yap(scenario) as yap:
            self.editor.reset()
            yap.dictate(self.audio(scenario["audio"]))
            self.editor.reset()
            since = yap.mark()
            self.press(yap, "paste-last")
            yap.wait_event("idle", since)
            check.equal("pasted again", self.editor.text, expect["pasted_again"])
            self.restored_clipboard(check, "clipboard after Paste Last", expect["clipboard_after_paste_last"])
            yap.action("copy-last")
            wanted = expect["clipboard_after_copy_last"]
            session.wait_for(lambda: self.clipboard.get() == wanted, 3, 0.1)
            check.equal("clipboard after Copy", self.clipboard.get(), wanted)
            check.equal("history", len(yap.history_texts()), expect["history_added"])

    def cancel_and_retry(self, check, scenario: dict) -> None:
        wav, expect = self.audio(scenario["audio"]), scenario["expect"]
        self.label_keys(check)
        with self.yap(scenario) as yap:
            self.editor.reset()
            since = yap.mark()
            player = yap.start_recording(wav)
            if player:
                player.wait()
            yap.control("StopRecording")
            yap.wait_event("transcribe_start", since)
            time.sleep(0.2)  # Yap grabs Esc once the HUD is up
            self.press(yap, "dismiss")
            cancelled = yap.wait_event("cancelled", since)
            yap.wait_event("idle", since)
            check.true("the audio is kept", cancelled["retained_for_retry"])
            check.equal("nothing is pasted", self.editor.text, "")
            check.equal("nothing is in History", yap.history_texts(), [])

            self.cloud.configure(mode="ok")
            self.retry(yap)
            check.equal("Retry pastes it", self.editor.text, expect["history_latest"])
            check.equal("history", yap.history_texts(), [expect["history_latest"]])

            self.editor.reset()
            since = yap.mark()
            player = yap.start_recording(wav)
            time.sleep(0.3)
            self.press(yap, "dismiss")
            yap.wait_event("cancelled", since)
            if player:
                player.wait()
            check.equal("cancelling a recording pastes nothing", self.editor.text, "")
            check.equal("and adds nothing to History", len(yap.history_texts()), 1)

    def silence_handling(self, check, scenario: dict) -> None:
        self.clipboard.set(scenario["setup"]["clipboard"])
        kwin = self.desktop.is_kwin

        def muted() -> str:
            return self.desktop.pactl("get-sink-mute", "@DEFAULT_SINK@")

        with self.yap(scenario, mute_media_while_dictating=True) as yap:
            self.editor.reset()
            since = yap.mark()
            player = yap.start_recording(self.audio(scenario["audio"]))
            if kwin:
                check.true("other sound is muted while dictating",
                           session.wait_for(lambda: "yes" in muted(), 3))
                player.wait()
            yap.control("StopRecording")
            failed = yap.wait_event("transcribe_failed", since)
            yap.wait_event("idle", since)
            check.true("it is recognized as silence", failed["no_speech"])
            check.equal("nothing is pasted", self.editor.text, "")
            check.equal("nothing is in History", yap.history_texts(), [])
            check.equal("clipboard", self.clipboard.get(), scenario["expect"]["clipboard_after"])
            check.equal("the cloud got no complete recording",
                        self.cloud.stats()["completed_sessions"], 0)
            if kwin:
                check.true("other sound is back", session.wait_for(lambda: "no" in muted(), 3))
            else:
                check.skip("other sound is back", "no sound server under Xvfb")
            yap.dictate(self.audio("context_continuation.wav"))
            check.equal("the next dictation works", self.editor.text, "And then deploy it.")

    def shortcuts_hold_handsfree_lockin(self, check, scenario: dict) -> None:
        wav = self.audio(scenario["audio"])
        self.label_keys(check)
        with self.yap(scenario) as yap:
            for case in scenario["cases"]:
                self.editor.reset()
                before = len(yap.history_texts())
                since = getattr(self, f"_{case['id']}")(check, yap, wav)
                expect = case["expect"]
                check.equal(f"{case['id']}: pasted", self.editor.text, expect["pasted"] or "")
                check.equal(f"{case['id']}: recordings", len(yap.events(since, "record_start")), 1)
                added = expect.get("history_added", 1 if expect["pasted"] else 0)
                check.equal(f"{case['id']}: history", len(yap.history_texts()) - before, added)

    def _hold(self, check, yap, wav: Path) -> int:
        since = yap.dictate(wav, start=lambda: self.press(yap, "hold_down"),
                            stop=lambda: self.press(yap, "hold_up"))
        check.equal("hold: mode", yap.wait_event("record_start", since)["mode"], "hold")
        return since

    def _hands_free(self, check, yap, wav: Path) -> int:
        tap = lambda: self.press(yap, "hands-free")  # noqa: E731
        since = yap.dictate(wav, start=tap, stop=tap)
        check.equal("hands_free: mode", yap.wait_event("record_start", since)["mode"], "hands_free")
        return since

    def _lock_in(self, check, yap, wav: Path) -> int:
        """With the default keys, letting go of Space to press Ctrl+Shift+Space ends the hold, so
        nobody can lock in with them. Ctrl+F5 can be pressed meanwhile."""
        def lock() -> None:
            if self.keys:
                self.keys.tap(0xFFC2)  # F5, with Ctrl still down
            else:
                self.press(yap, "hands-free")

        if self.keys:
            yap.control("SetShortcutBinding", "(sai)", "hands-free", [CTRL_F5])
        since = yap.mark()
        player = yap.start_recording(wav, start=lambda: self.press(yap, "hold_down"))
        lock()
        locked = session.wait_for(lambda: yap.status()["state"] == "recording_hands_free", 3)
        check.true("lock_in: becomes hands-free", locked, yap.status()["state"])
        self.press(yap, "hold_up")
        time.sleep(0.2)
        check.equal("lock_in: still recording", yap.status()["state"], "recording_hands_free")
        if player:
            player.wait()
            time.sleep(0.15)
        if self.keys:
            self.keys.tap(self.keys.CTRL, 0xFFC2)
        else:
            lock()
        yap.wait_event("idle", since)
        if self.keys:
            yap.control("ResetShortcutBinding", "(s)", "hands-free")
            check.note("lock_in with hands-free on Ctrl+F5, as the default keys can't be held together")
        return since

    def _escape(self, check, yap, wav: Path) -> int:
        since = yap.mark()
        player = yap.start_recording(wav, start=lambda: self.press(yap, "hold_down"))
        time.sleep(0.3)
        self.press(yap, "dismiss")
        cancelled = session.wait_for(lambda: yap.events(since, "cancelled"), 2)
        check.true("escape: cancels while the shortcut is held", cancelled,
                   None if cancelled else "Esc did nothing. With the default Ctrl+Space, KWin sees "
                                          "Ctrl+Esc, which Yap doesn't grab")
        self.press(yap, "hold_up")
        if player:
            player.wait()
        if not cancelled:
            yap.wait_event("idle", since)
        return since

    def cloud_offline_fallback(self, check, scenario: dict) -> None:
        wav = self.audio(scenario["audio"])
        off, on = scenario["cases"]
        with self.yap(scenario, off) as yap:
            self.editor.reset()
            since = yap.dictate(wav)
            self.failure_shown(check, yap, since)
            self.cloud.configure(mode="ok")
            self.retry(yap)
            check.equal("Retry works once the cloud is back", self.editor.text, off["expect"]["history_latest"])
            check.equal("history", yap.history_texts(), [off["expect"]["history_latest"]])

        self.cloud.configure(**scenario["cloud"])
        model = local_model()
        yap = self.yap(scenario, on, fallback_model=model[0] if model else "parakeet-v3")
        if model:
            (yap.data / "models").mkdir()
            (yap.data / "models" / model[0]).symlink_to(model[1])
            check.note(f"fallback_on used {model[0]}")
        else:
            check.note("fallback_on ran without a downloaded model, so it expects the same as "
                       "fallback_off; set YAP_ASR_TEST_DIR to use a real one")
        with yap:
            self.editor.reset()
            since = yap.dictate(wav)
            if model:
                done = yap.wait_event("transcribe_done", since)
                check.equal("engine", (done["engine"], done["fallback_used"]), ("local", True))
            else:
                self.failure_shown(check, yap, since)

    def local_privacy_no_cloud_leak(self, check, scenario: dict) -> None:
        wav = self.audio(scenario["audio"])
        for case in scenario["cases"]:
            yap = self.yap(scenario, case, fallback_model="parakeet-v3")
            name = case["id"]
            if case["setup"]["model_files"] == "corrupt":
                corrupt_model(yap, case["config"]["transcription_model"])
            with yap:
                self.editor.reset()
                since = yap.mark()
                if name == "missing_model":
                    yap.use_wav(wav)
                    yap.control("StartRecording", "(b)", False)
                    shown = session.wait_for(lambda: "isn't downloaded" in yap.stderr.read_text(), 5)
                    check.true(f"{name}: Yap says what is missing", shown)
                    yap.control("StopRecording")
                    yap.action("retry")
                    time.sleep(0.5)
                    check.equal(f"{name}: nothing is recorded", yap.events(since, "record_start"), [])
                else:
                    yap.dictate(wav)
                    failed = self.failure_shown(check, yap, since)
                    check.equal(f"{name}: engine", failed["engine"], "local")
                    again = self.retry(yap)
                    failed = yap.wait_event("transcribe_failed", again)
                    check.equal(f"{name}: Retry stays on this computer", failed["engine"], "local")
                check.equal(f"{name}: nothing is pasted", self.editor.text, "")
                check.true(f"{name}: Yap goes on", yap.is_running())
            check.equal(f"{name}: cloud requests", self.cloud.speech_requests(), 0)
        tripwire = self.cloud.stats()["tripwire"]
        check.true("the tripwire was armed", tripwire["armed"])
        check.equal("the tripwire is untouched", tripwire["violations"], 0)

    def fuzzy_search_and_history_export(self, check, scenario: dict) -> None:
        import html
        import re
        from a11y import YapWindow

        cases = {case["id"]: case for case in scenario["cases"]}
        texts = scenario["setup"]["history"]
        yap = self.yap(scenario)
        yap.history.mkdir()
        ids = [f"2026-10-06_14-0{i}-00" for i in range(len(texts))]
        for entry, text in zip(ids, texts):
            (yap.history / f"{entry}.txt").write_text(text)
        with yap:
            # A real recording, as Yap saves it.
            wav = self.audio(cases["export"]["audio"])
            self.editor.reset()
            yap.dictate(wav, live=False)
            recording = yap.newest_recording()
            for entry in ids:
                (yap.history / f"{entry}.wav").write_bytes(recording.read_bytes())
            for file in yap.history.glob(f"{recording.stem}.*"):
                file.unlink()

            self.editor.hide()
            with YapWindow(yap) as window:
                case = cases["search"]
                window.search(self.typist, case["query"])
                rows = session.wait_for(lambda: len(window.rows()) == 1 and window.rows(), 3) or window.rows()
                found = html.unescape(re.sub(r"<[^>]*>", "", rows[0]))
                check.equal("search: first", found, case["expect"]["first"])
                marked = "".join(re.findall(r"<b>(.*?)</b>", rows[0]))
                check.equal("search: highlighted", marked, case["expect"]["highlighted"])
                window.page("History").find("button", "Clear search").act()
                session.wait_for(lambda: len(window.rows()) == len(texts), 3)

                expect = cases["export"]["expect"]
                folder = Path(os.environ["HOME"]) / "Documents"
                folder.mkdir(exist_ok=True)
                exported = folder / f"yap-{ids[2]}.wav"
                window.menu(texts[2], "Save Recording As…")
                save_file(window, exported)
                # Format tag, channels and rate. 1 is PCM, 17 is IMA ADPCM.
                header = exported.read_bytes()[20:36]
                form = tuple(int.from_bytes(header[a:b], "little") for a, b in ((0, 2), (2, 4), (4, 8), (14, 16)))
                check.equal("export: PCM (1), mono, 16 kHz, 16-bit", form, (1, 1, 16000, 16))
                length = recorded_seconds(exported) * 1000
                check.true("export: length", abs(length - expect["duration_ms"]) <= expect["tolerance_ms"],
                           f"{length:.0f} ms")

                window.menu(texts[1], "Delete")
                window.app.find("button", "Cancel")
                check.true("delete: asks first", (yap.history / f"{ids[1]}.txt").exists())
                window.app.find("button", "Delete").act()
                gone = session.wait_for(lambda: not list(yap.history.glob(f"{ids[1]}.*")), 5)
                check.true("delete: removes the text and the recording", gone)
                session.wait_for(lambda: not window.app.find_all("button", "Cancel"), 3)

                window.show("settings").find(
                    "check box", "Confirm before deleting transcriptions", showing=None).act("Toggle")
                window.show("history")
                window.menu(texts[0], "Delete")
                gone = session.wait_for(lambda: not list(yap.history.glob(f"{ids[0]}.*")), 5)
                check.true("delete: doesn't ask when switched off", gone)

    def restart_persistence(self, check, scenario: dict) -> None:
        from a11y import app

        yap = self.yap(scenario, has_completed_onboarding=False)
        with yap:
            yap.wait_event("window_opened", 0, 20)
            frame = app("yap", pid=yap.window_pid()).find("frame", "Yap")
            done = lambda name: name in ("Start Using Yap", "Skip for Now")  # noqa: E731
            frame.find("button", done).act()
            yap.wait_event("window_closed", 0, 10)
            check.true("setup is done", json.loads(yap.config_file.read_text())["has_completed_onboarding"])
            if self.keys:
                yap.control("SetShortcutBinding", "(sai)", "hands-free", [CTRL_F5])
            before = yap.control("GetShortcutBindings")
            self.editor.reset()
            yap.dictate(self.audio(scenario["audio"]), live=False)
            config = json.loads(yap.config_file.read_text())
            check.equal("quits cleanly", yap.quit(), 0)

            since = yap.mark()
            yap.start()
            ready = yap.wait_event("app_ready", since)
            check.equal("onboarding is not shown again", ready["onboarding"], False)
            check.equal("config", json.loads(yap.config_file.read_text()), config)
            for name, value in scenario["config"].items():
                check.equal(f"config: {name}", config[name], value)
            after = yap.control("GetShortcutBindings")
            check.equal("shortcuts", after, before)
            if self.keys:
                check.equal("hands-free", json.loads(after[0])["hands_free"], "Ctrl+F5")
                yap.control("ResetShortcutBinding", "(s)", "hands-free")
            else:
                check.note("no global shortcuts under Xvfb, so there was none to change")
            check.equal("history", yap.history_texts(), [scenario["expect"]["history_latest"]])
            self.editor.reset()
            since = yap.mark()
            self.press(yap, "paste-last")
            yap.wait_event("idle", since)
            check.equal("Paste Last remembers it", self.editor.text, scenario["expect"]["history_latest"])
            check.true("no window opened", yap.window_pid() is None)


def save_file(window, exported: Path) -> None:
    """Accepts the suggested name in whichever file dialog the desktop shows."""
    from a11y import apps
    from driver import Failure

    def button():
        return [b for a in apps() for b in a.find_all("button", lambda name: name.replace("&", "") == "Save")]

    found = session.wait_for(button, 10, 0.1)
    if not found:
        raise Failure("no dialog with a Save button")
    found[0].act("Press" if found[0].raw.get_n_actions() else "click")
    if not session.wait_for(lambda: exported.exists() and exported.stat().st_size > 44, 5):
        raise Failure(f"{exported.name} was not saved, only {[f.name for f in exported.parent.iterdir()]}")


def corrupt_model(yap, model: str) -> None:
    """All the files of a model, none of which work."""
    folder = yap.data / "models" / model
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("nemo128.onnx", "encoder-model.int8.onnx", "decoder_joint-model.int8.onnx",
                 "vocab.txt", "config.json"):
        (folder / name).write_bytes(b"not a model\n" * 100)


def local_model() -> tuple[str, Path] | None:
    """A real on-device model from $YAP_ASR_TEST_DIR/models, as the core's tests use it."""
    models = Path(os.environ.get("YAP_ASR_TEST_DIR", "/nonexistent")) / "models"
    found = sorted(path for path in models.glob("*") if (path / "nemo128.onnx").is_file())
    return (found[0].name, found[0]) if found else None


# --------------------------------------------------------------------------------------- bench


def percentiles(values: list[float]) -> dict:
    ordered = sorted(values)

    def at(share: float) -> float:
        # Linear interpolation, like numpy's default.
        index = share * (len(ordered) - 1)
        low = int(index)
        high = min(low + 1, len(ordered) - 1)
        return round(ordered[low] + (ordered[high] - ordered[low]) * (index - low), 3)

    return {"median": at(0.5), "p95": at(0.95), "p99": at(0.99), "min": round(ordered[0], 3),
            "max": round(ordered[-1], 3), "samples": len(ordered)}


def slope(points: list[tuple[float, float]]) -> float:
    """Least-squares growth of y for each x."""
    return statistics.linear_regression(*zip(*points)).slope if len(points) > 1 else 0.0


def short_clip(folder: Path) -> Path:
    """The loudest 600 ms of a fixture: enough to count as speech, and quick to play."""
    from driver import AUDIO

    with wave.open(str(AUDIO / "context_continuation.wav")) as source:
        pcm = source.readframes(source.getnframes())
    samples = memoryview(pcm).cast("h")
    length = 9600
    start = max(range(0, len(samples) - length + 1, 800),
                key=lambda i: sum(abs(s) for s in samples[i:i + length:8]))
    clip = folder / "short.wav"
    with wave.open(str(clip), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(16000)
        out.writeframes(pcm[start * 2:(start + length) * 2])
    return clip


def recorded_seconds(path: Path) -> float:
    """Length of a recording in any of the formats that Yap has saved."""
    data, at, rate, frames, bytes_per_second = path.read_bytes(), 12, 0, 0, 0
    size = len(data)
    while at + 8 <= len(data):
        name, length = data[at:at + 4], int.from_bytes(data[at + 4:at + 8], "little")
        body = data[at + 8:at + 8 + length]
        if name == b"fmt ":
            rate, bytes_per_second = (int.from_bytes(body[i:i + 4], "little") for i in (4, 8))
        elif name == b"fact":
            frames = int.from_bytes(body[:4], "little")
        elif name == b"data":
            size = min(length, len(body))
        at += 8 + length + length % 2
    return frames / rate if frames else size / bytes_per_second


class Bench:
    """Measures the whole app from the outside, the same way for every version of it.

    With KWin, none of Yap's test hooks are on: audio comes from the virtual microphone, commands
    from the `Toggle` D-Bus call that every version has, and a dictation ends when the text arrives
    in the editor. Under Xvfb, audio has to be injected, which old versions can't do."""

    def __init__(self, desktop, cloud, binary: Path, iterations: int, has_hooks: bool) -> None:
        from driver import Editor

        self.desktop, self.cloud, self.binary = desktop, cloud, binary
        self.iterations = iterations
        self.live = desktop.is_kwin
        self.has_hooks = has_hooks
        self.notes: list[str] = []
        self.editor = Editor(desktop)
        self.clip = short_clip(desktop.root)

    def yap(self, hooks: bool = False):
        from driver import Yap
        return Yap(self.desktop, self.cloud, self.binary, hooks=hooks)

    def startup(self) -> dict:
        times = []
        for _ in range(max(self.iterations, 5)):
            with self.yap() as yap:
                times.append(yap.startup_ms)
        return percentiles(times)

    def idle(self) -> dict:
        from driver import context_switches, cpu_ticks, proc_status, rss_mb

        with self.yap() as yap:
            # The update check runs after 6 s, and threads used while starting end after 10 s.
            time.sleep(17)
            ticks, switches, started = cpu_ticks(yap.pid), context_switches(yap.pid), time.monotonic()
            time.sleep(5)
            seconds = time.monotonic() - started
            busy = (cpu_ticks(yap.pid) - ticks) / os.sysconf("SC_CLK_TCK")
            return {
                "idle_rss_mb": round(rss_mb(yap.pid), 2),
                "idle_cpu_pct": round(busy / seconds * 100, 3),
                "idle_wakeups_per_sec": round((context_switches(yap.pid) - switches) / seconds, 2),
                "idle_threads": proc_status(yap.pid)["Threads"],
            }

    def dictate(self, yap, wav: Path) -> float:
        """Milliseconds from asking Yap to stop until the text is in the editor."""
        from driver import Failure

        self.editor.reset()
        if self.live:
            for _ in range(20):
                yap.control("Toggle")
                if session.wait_for(self.desktop.is_recording, 1.5):
                    break
            else:
                raise Failure("Yap doesn't record")
            self.desktop.speak(wav).wait(30)
        else:
            since = yap.mark()
            yap.use_wav(wav)
            yap.control("Toggle")
            yap.wait_event("record_start", since)
        released = time.monotonic_ns()
        yap.control("Toggle")
        if self.editor.wait_change(released, 15) is None:
            raise Failure(f"nothing was pasted: {yap.stderr.read_text()[-300:]}")
        latency = (self.editor.changed_ns - released) / 1e6
        if self.live:
            # Yap takes commands again after it has restored the clipboard.
            session.wait_for(lambda: not self.desktop.is_recording(), 5)
            time.sleep(0.4)
        else:
            yap.wait_event("idle", since)
        return latency

    def release_to_paste(self) -> dict:
        with self.yap(hooks=not self.live) as yap:
            self.dictate(yap, self.clip)  # the first one connects to the server
            return percentiles([self.dictate(yap, self.clip) for _ in range(max(self.iterations, 20))])

    def storage(self) -> int:
        from driver import AUDIO

        with self.yap(hooks=not self.live) as yap:
            self.dictate(yap, AUDIO / "bench_10s.wav")
            recording = session.wait_for(yap.newest_recording, 5)
            return round(recording.stat().st_size / recorded_seconds(recording) * 10)

    def leak(self, cycles: int = 100) -> tuple[float, dict]:
        """Each cycle is a dictation, and opening and closing the window."""
        from driver import open_fds, rss_mb

        # The hooks save playing each clip in real time.
        self.live, was_live = self.live and not self.has_hooks, self.live
        try:
            with self.yap(hooks=not self.live) as yap:
                points, fds = [], []
                for cycle in range(cycles + 10):
                    self.dictate(yap, self.clip)
                    cycle_window(yap)
                    if cycle >= 10:  # caches fill up first
                        points.append((cycle - 10, rss_mb(yap.pid)))
                        fds.append(open_fds(yap.pid))
                growth = slope(points) * 100
                return round(growth, 3), {
                    "cycles": cycles, "rss_mb_first": points[0][1], "rss_mb_last": points[-1][1],
                    "open_fds_first": fds[0], "open_fds_last": fds[-1],
                }
        finally:
            self.live = was_live

    def measure(self, name: str, work):
        """`None` if it couldn't be measured, which fails the gate. The notes say why."""
        started = time.monotonic()
        try:
            value = work()
        except Exception as error:  # noqa: BLE001, one metric must not take the others down
            self.notes.append(f"{name}: {type(error).__name__}: {error}")
            value = None
        print(f"  {name}: {value} ({time.monotonic() - started:.1f} s)", file=sys.stderr)
        return value


def cycle_window(yap) -> None:
    """Opens and closes the window, in versions with and without a command to close it."""
    from driver import Failure, owns_name
    from session import APP_ID

    name = f"{APP_ID}.Window"
    if yap.hooks:
        yap.open_window()
        return yap.close_window()
    window = subprocess.Popen([str(yap.binary), "--window", "history"], env=yap.env(),
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if not session.wait_for(lambda: owns_name(name), 10):
        raise Failure("the window didn't open")
    time.sleep(0.2)
    window.terminate()
    window.wait(10)


def bench(args: argparse.Namespace) -> dict:
    from driver import Cloud, redirected_copy
    from results import new_report
    from session import Desktop

    cloud = Cloud(args.cloud_url)
    with Desktop() as desktop:
        report = new_report("bench", desktop)
        print(f"linux bench: {report['ui_mode']}, {args.binary}", file=sys.stderr)
        usage = subprocess.run([str(args.binary), "--help"], capture_output=True, text=True).stdout
        has_hooks = "--bench-components" in usage
        cloud.reset()
        cloud.configure(transcript="And then deploy it.")
        binary, redirected = args.binary, True
        if not has_hooks:
            binary, redirected = redirected_copy(args.binary, desktop.root, cloud.url)
        runs = Bench(desktop, cloud, binary, args.iterations, has_hooks)

        whole = {"cold_startup_ms": runs.measure("cold_startup_ms", runs.startup)}
        idle = runs.measure("idle", runs.idle) or {}
        for name in ("idle_rss_mb", "idle_cpu_pct", "idle_wakeups_per_sec", "idle_threads"):
            whole[name] = idle.get(name)
        whole |= dict.fromkeys(("release_to_paste_ms", "recording_storage_bytes_per_10s",
                                "leak_growth_mb_per_100_cycles"))
        if not redirected:
            runs.notes.append("this version always talks to the real speech service, so nothing was dictated")
        elif not has_hooks and not desktop.is_kwin:
            runs.notes.append("this version can't record from a file, so nothing was dictated under Xvfb")
        else:
            whole["release_to_paste_ms"] = runs.measure("release_to_paste_ms", runs.release_to_paste)
            whole["recording_storage_bytes_per_10s"] = runs.measure(
                "recording_storage_bytes_per_10s", runs.storage)
            leak = runs.measure("leak_growth_mb_per_100_cycles", runs.leak)
            if leak:
                whole["leak_growth_mb_per_100_cycles"], report["leak"] = leak

        components: dict = {}
        if has_hooks:
            file = desktop.root / "components.json"
            subprocess.run([str(args.binary), "--bench-components", str(file)], check=True, timeout=120)
            components = json.loads(file.read_text())
            components.pop("version")
        else:
            runs.notes.append("this version has no --bench-components")
        report |= {
            "label": args.label,
            "binary": str(args.binary),
            "iterations": args.iterations,
            "method": {
                "cold_startup_ms": "from exec until Yap prints that pasting is set up, just before it "
                                   "takes commands",
                "release_to_paste_ms": "from the D-Bus call that stops recording until the text is in "
                                       "another app's text field, measured outside Yap",
                "idle_wakeups_per_sec": "context switches of all threads, from /proc/<pid>/task/*/status",
                "idle": "22 s after starting, over 5 s, without test hooks",
                "test_hooks": "leak cycles only" if desktop.is_kwin else "dictations",
            },
            "whole_app": whole,
            "components": components,
            "notes": runs.notes,
        }
        if not has_hooks:
            report["method"]["test_hooks"] = "none"
            report["method"]["speech_endpoint"] = "address replaced in a copy of the binary"
    return report


# --------------------------------------------------------------------------------------- soak


def soak(args: argparse.Namespace) -> dict:
    from driver import Cloud, Editor, Failure, Yap, open_fds, proc_status, rss_mb
    from results import new_report, write
    from session import Desktop

    dictations, cycles = PROFILES[args.profile]
    dictations = args.dictations or dictations
    cycles = cycles if args.window_cycles is None else args.window_cycles
    duration = args.duration_secs or 0
    cloud = Cloud(args.cloud_url)
    with Desktop() as desktop:
        clip = short_clip(desktop.root)
        editor = Editor(desktop)
        yap = Yap(desktop, cloud, args.binary)
        cloud.configure(transcript="And then deploy it.")
        report = new_report("soak", desktop) | {
            "audio_mode": "injected_wav",
            "profile": args.profile,
            "planned": {"dictations": dictations, "window_cycles": cycles, "duration_s": duration},
            "complete": False, "dictations": 0, "window_cycles": 0, "crashes": 0,
            "failed_dictations": 0, "errors": [], "samples": [],
        }
        print(f"linux soak: {report['ui_mode']}, {dictations} dictations, {cycles} window cycles",
              file=sys.stderr)
        started = time.monotonic()
        latencies: list[float] = []
        saved = 0.0

        def sample() -> None:
            report["samples"].append({
                "dictations": report["dictations"],
                "window_cycles": report["window_cycles"],
                "elapsed_s": round(time.monotonic() - started, 2),
                "rss_mb": round(rss_mb(yap.pid), 3),
                "open_fds": open_fds(yap.pid),
                "threads": proc_status(yap.pid)["Threads"],
                "release_to_paste_ms": round(statistics.median(latencies), 3) if latencies else None,
            })
            latencies.clear()

        with yap:
            sample()
            index = 0
            while index < dictations or time.monotonic() - started < duration:
                if duration:
                    # Spread over the whole time, so that Yap also idles.
                    due = started + index * duration / dictations
                    time.sleep(max(0.0, min(due, started + duration) - time.monotonic()))
                try:
                    editor.reset()
                    since = yap.dictate(clip, live=False)
                    paste = yap.wait_event("paste_done", since)
                    if editor.text != "And then deploy it.":
                        raise Failure(f"the editor has {editor.text!r}")
                    latencies.append(paste["release_to_paste_ms"])
                    report["dictations"] += 1
                    if report["window_cycles"] < cycles * (index + 1) // dictations:
                        cycle_window(yap)
                        report["window_cycles"] += 1
                except Exception as error:  # noqa: BLE001, keeps the samples of a long run
                    report["errors"].append(f"dictation {index}: {type(error).__name__}: {error}")
                    if not yap.is_running():
                        report["crashes"] += 1
                        report["errors"].append(yap.stderr.read_text()[-500:])
                        break
                    report["failed_dictations"] += 1
                    if len(report["errors"]) >= 20:
                        report["error"] = "stopped after 20 errors"
                        break
                index += 1
                if index % 10 == 0:
                    sample()
                    if time.monotonic() - saved > 5:
                        saved = time.monotonic()
                        write(report, args.output)
                if index % 500 == 0:
                    # Only the test's own bookkeeping, which would fill the disk in a long run.
                    os.truncate(yap.log, 0)
                    os.truncate(yap.stderr, 0)
            if yap.is_running():
                report["exit_code"] = yap.quit()
                if report["exit_code"]:
                    report["crashes"] += 1
        # Caches and the allocator settle during the first fifth.
        steady = [s for s in report["samples"] if s["dictations"] >= report["dictations"] / 5]
        growth = slope([(s["dictations"], s["rss_mb"]) for s in steady]) * 1000 if steady else None
        timed = [s["release_to_paste_ms"] for s in steady if s["release_to_paste_ms"] is not None]
        quarter = max(1, len(timed) // 4)
        report |= {
            "complete": not report.get("error"),
            "duration_s": round(time.monotonic() - started, 1),
            "rss_growth_mb_per_1000_dictations": growth and round(growth, 3),
            "open_fds_growth": steady[-1]["open_fds"] - steady[0]["open_fds"] if steady else None,
            "latency_drift_ms": round(statistics.median(timed[-quarter:])
                                      - statistics.median(timed[:quarter]), 3) if timed else None,
        }
    return report


# -------------------------------------------------------------------------------------- faults


def faults(args: argparse.Namespace) -> dict:
    from driver import AUDIO, Clipboard, Cloud, Editor, Yap
    from results import Suite
    from session import Desktop, wait_for

    wav, words = AUDIO / "context_continuation.wav", "And then deploy it."
    cloud = Cloud(args.cloud_url, args.control_url)
    with Desktop() as desktop, Suite("faults", desktop) as suite:
        editor, clipboard = Editor(desktop), Clipboard(desktop)

        def works_again(check, yap, name: str = "the next dictation works") -> None:
            yap.set_fault("none")
            editor.reset()
            yap.dictate(wav, live=False)
            check.equal(name, editor.text, words)
            check.true("Yap never stopped", yap.is_running())

        # network_outage
        for mode in ("http_503", "http_500", "connection_reset", "mid_stream_drop"):
            with suite.result(f"network_outage.{mode}") as check, Yap(desktop, cloud, args.binary) as yap:
                cloud.reset()
                clipboard.set("before")
                cloud.configure(mode=mode)
                editor.reset()
                since = yap.dictate(wav, live=False)
                failed = yap.wait_event("transcribe_failed", since)
                check.true("the audio is kept", failed["retained_for_retry"])
                check.equal("nothing is pasted", editor.text, "")
                check.equal("the clipboard is untouched", clipboard.get(), "before")
                cloud.configure(mode="ok")
                since = yap.mark()
                yap.action("retry")
                yap.wait_event("idle", since)
                check.equal("Retry recovers the words", editor.text, words)
                check.equal("History has them once", yap.history_texts(), [words])
                works_again(check, yap)
        cloud.reset()

        with suite.result("network_outage.unreachable") as check:
            offline = Cloud("http://127.0.0.1:9")
            with Yap(desktop, offline, args.binary) as yap:
                editor.reset()
                since = yap.dictate(wav, live=False)
                failed = yap.wait_event("transcribe_failed", since)
                check.true("the audio is kept", failed["retained_for_retry"])
                check.equal("nothing is pasted", editor.text, "")
                check.true("Yap never stopped", yap.is_running())

        # mic_disconnect
        if desktop.is_kwin:
            with suite.result("mic_disconnect.unplugged_while_recording") as check, \
                    Yap(desktop, cloud, args.binary) as yap:
                since = yap.mark()
                editor.reset()
                player = yap.start_recording(wav)
                time.sleep(1)
                desktop.unplug_mic()
                try:
                    player.wait(10)
                    time.sleep(0.3)
                    check.true("Yap survives losing the microphone", yap.is_running())
                    yap.control("StopRecording")
                    yap.wait_event("idle", since, 40)
                    ended = [e["event"] for e in yap.events(since)]
                    check.true("the dictation ends", any(
                        name in ended for name in ("transcribe_done", "transcribe_failed", "record_failed")))
                finally:
                    desktop.plug_in_mic()
                time.sleep(0.5)
                editor.reset()
                yap.dictate(wav)
                check.equal("recording works once it is back", editor.text, words)
        with suite.result("mic_disconnect.partial_recording") as check, Yap(desktop, cloud, args.binary) as yap:
            yap.set_fault("mic_disconnect")
            cloud.configure(next_transcripts=["And then"])
            editor.reset()
            since = yap.dictate(wav, live=False)
            check.equal("half a second was recorded",
                        yap.wait_event("record_stop", since)["duration_ms"], 500)
            check.equal("what was recorded is transcribed", editor.text, "And then")
            works_again(check, yap)
        with suite.result("mic_disconnect.stalled") as check, Yap(desktop, cloud, args.binary) as yap:
            yap.set_fault("mic_stall")
            editor.reset()
            since = yap.dictate(wav, live=desktop.is_kwin)
            check.true("Yap reports an empty recording",
                       "empty" in yap.wait_event("record_failed", since)["error"])
            check.equal("nothing is pasted", editor.text, "")
            works_again(check, yap)

        # permission_change
        with suite.result("permission_change.accessibility_switched_off") as check, \
                Yap(desktop, cloud, args.binary, config={"smart_context_formatting": True}) as yap:
            def pasted_after(text: str) -> tuple[str, bool]:
                editor.reset(text)
                since = yap.dictate(wav, live=False)
                return editor.text, yap.wait_event("paste_done", since)["smart_context"]

            check.equal("with accessibility", pasted_after("said that"),
                        ("said that and then deploy it.", True))
            desktop.set_accessibility(False)
            try:
                time.sleep(0.3)
                check.equal("without it, the text is pasted as it is", pasted_after("said that"),
                            (f"said that{words}", False))
            finally:
                desktop.set_accessibility(True)
            time.sleep(0.5)
            check.equal("and it recovers without a restart", pasted_after("said that"),
                        ("said that and then deploy it.", True))
        with suite.result("permission_change.paste_unavailable") as check, Yap(desktop, cloud, args.binary) as yap:
            denied = desktop.root / "portal.ready.deny"
            if desktop.is_kwin:
                yap.set_fault("paste_unavailable")
                check.note("KDE would ask the user, so pressing keys fails inside Yap instead")
            else:
                denied.touch()
                check.note("the portal refuses")
            clipboard.set("before")
            editor.reset()
            since = yap.dictate(wav, live=False)
            check.equal("nothing is pasted", yap.wait_event("paste_done", since)["pasted"], False)
            check.equal("the editor is untouched", editor.text, "")
            check.equal("the words are in History", yap.history_texts(), [words])
            if desktop.is_kwin:
                check.equal("and offered in the HUD", yap.status()["state"], "offering")
                check.equal("the clipboard is untouched", clipboard.get(), "before")
            yap.action("copy-last")
            check.true("they can be copied", wait_for(lambda: clipboard.get() == words, 3, 0.1))
            denied.unlink(missing_ok=True)
            works_again(check, yap)
        with suite.result("permission_change.microphone_denied") as check, Yap(desktop, cloud, args.binary) as yap:
            yap.set_fault("permission_denied")
            since = yap.mark()
            yap.control("StartRecording", "(b)", False)
            check.true("Yap reports it", "permission_denied" in yap.wait_event("record_failed", since)["error"])
            check.equal("and is ready again", yap.status()["state"], "idle")
            works_again(check, yap)
        with suite.result("permission_change.no_uinput") as check, Yap(desktop, cloud, args.binary) as yap:
            check.true("Yap can't open /dev/uinput here", "no /dev/uinput access" in yap.stderr.read_text())
            works_again(check, yap, "it pastes through the portal instead")

        # model_failure
        local = {"transcription_model": "parakeet-v3", "offline_fallback_enabled": True}
        cloud.reset()
        with suite.result("model_failure.missing") as check, \
                Yap(desktop, cloud, args.binary, config=local) as yap:
            since = yap.mark()
            yap.use_wav(wav)
            yap.control("StartRecording", "(b)", False)
            check.true("Yap says so", wait_for(lambda: "isn't downloaded" in yap.stderr.read_text(), 5))
            check.equal("nothing is recorded", yap.events(since, "record_start"), [])
            check.equal("nothing reaches the cloud", cloud.speech_requests(), 0)
            yap.set_config(transcription_model="cloud")
            works_again(check, yap, "Yap Cloud works after switching")
        cloud.reset()
        with suite.result("model_failure.corrupt_file") as check:
            yap = Yap(desktop, cloud, args.binary, config=local)
            corrupt_model(yap, "parakeet-v3")
            with yap:
                editor.reset()
                since = yap.dictate(wav, live=False)
                failed = yap.wait_event("transcribe_failed", since)
                check.equal("the local model fails", failed["engine"], "local")
                check.true("the audio is kept", failed["retained_for_retry"])
                check.equal("nothing is pasted", editor.text, "")
                check.equal("nothing reaches the cloud", cloud.speech_requests(), 0)
                yap.set_config(transcription_model="cloud")
                works_again(check, yap, "Yap Cloud works after switching")
        with suite.result("model_failure.corrupt_fallback_during_outage") as check:
            yap = Yap(desktop, cloud, args.binary,
                      config={"offline_fallback_enabled": True, "fallback_model": "parakeet-v3"})
            corrupt_model(yap, "parakeet-v3")
            with yap:
                cloud.configure(mode="http_503")
                editor.reset()
                since = yap.dictate(wav, live=False)
                check.true("the audio is kept", yap.wait_event("transcribe_failed", since)["retained_for_retry"])
                check.true("the fallback was tried", "using parakeet-v3" in yap.stderr.read_text())
                cloud.reset()
                since = yap.mark()
                yap.action("retry")
                yap.wait_event("idle", since)
                check.equal("Retry recovers the words", editor.text, words)
                works_again(check, yap)

        # clipboard_contention
        with suite.result("clipboard_contention.another_app_keeps_copying") as check, \
                Yap(desktop, cloud, args.binary) as yap:
            stop = threading.Event()
            copies = 0

            def contend() -> None:
                nonlocal copies
                while not stop.is_set():
                    clipboard.set(f"contender {copies}")
                    copies += 1

            contender = threading.Thread(target=contend)
            editor.reset()
            contender.start()
            try:
                outcomes = []
                for _ in range(5):
                    editor.reset()
                    since = yap.dictate(wav, live=False)
                    paste = yap.wait_event("paste_done", since)
                    # Whatever was on the clipboard when the app asked for it.
                    outcomes.append(paste["pasted"])
            finally:
                stop.set()
                contender.join()
            check.true("the other app copied a lot meanwhile", copies >= 5, f"{copies} times")
            check.equal("no words are lost", yap.history_texts(), [words] * 5)
            check.info(copies=copies, pasted=outcomes.count(True), offered=outcomes.count(False))
            clipboard.set("after")
            works_again(check, yap)
            if desktop.is_kwin:
                check.equal("the clipboard is restored again", clipboard.get(), "after")
        with suite.result("clipboard_contention.clipboard_busy") as check, Yap(desktop, cloud, args.binary) as yap:
            yap.set_fault("clipboard_busy")
            editor.reset()
            yap.dictate(wav, live=False)
            check.equal("it pastes without borrowing the clipboard", editor.text, words)
            check.equal("History has the words", yap.history_texts(), [words])
            works_again(check, yap)
        cloud.reset()
    return suite.report


# ---------------------------------------------------------------------------------------- main


def cleanup_archive() -> str | None:
    """The pinned cleanup model that Yap itself downloads, kept in ~/.cache/yap-testing."""
    given = os.environ.get("YAP_TEST_CLEANUP_ARCHIVE")
    if given:
        return str(Path(given).resolve())
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "yap-testing"
    file = cache / CLEANUP_URL.rsplit("/", 1)[1]
    if not file.exists():
        try:
            with urllib.request.urlopen(CLEANUP_URL, timeout=60) as response:
                data = response.read()
        except OSError as error:
            print(f"couldn't download the cleanup model: {error}", file=sys.stderr)
            return None
        if hashlib.sha256(data).hexdigest() != CLEANUP_HASH:
            print("the cleanup model is not the pinned one", file=sys.stderr)
            return None
        cache.mkdir(parents=True, exist_ok=True)
        partial = file.with_suffix(f".{os.getpid()}.part")
        partial.write_bytes(data)
        partial.replace(file)
    return str(file)


def parse(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    suites = parser.add_subparsers(dest="suite", required=True)
    for name in ("replay", "bench", "soak", "faults", "ui"):
        suite = suites.add_parser(name)
        suite.add_argument("--output", type=lambda p: Path(p).resolve(), required=True)
        suite.add_argument("--binary", type=lambda p: Path(p).resolve(), default=RELEASE)
        suite.add_argument("--cloud-url", required=name != "bench")
        suite.add_argument("--control-url")
    suites.choices["replay"].add_argument("--scenarios", type=lambda p: Path(p).resolve(),
                                          default=TESTING / "fixtures/scenarios.json")
    suites.choices["replay"].add_argument("--only", nargs="+", metavar="ID",
                                          help="for debugging; the orchestrator fails missing scenarios")
    suites.choices["bench"].add_argument("--iterations", type=int, default=20)
    suites.choices["bench"].add_argument("--label")
    suites.choices["soak"].add_argument("--profile", choices=PROFILES, default="smoke")
    suites.choices["soak"].add_argument("--dictations", type=int)
    suites.choices["soak"].add_argument("--window-cycles", type=int)
    suites.choices["soak"].add_argument("--duration-secs", type=float)
    return parser.parse_args(argv)


def main() -> int:
    argv = sys.argv[1:]
    args = parse(argv)
    if not args.binary.is_file():
        print(f"{args.binary} doesn't exist; build it with "
              "`cargo build --manifest-path linux/Cargo.toml --release`", file=sys.stderr)
        return 2
    if args.suite == "ui":
        script = TESTING / "ui/linux/atspi_ui_test.py"
        command = ["/usr/bin/python3", str(script), "--cloud-url", args.cloud_url,
                   "--control-url", args.control_url or args.cloud_url,
                   "--binary", str(args.binary), "--output", str(args.output)]
        os.execv(command[0], command)
    if not session.is_inside():
        sys.path[:0] = [str(TESTING / "fixtures"), str(TESTING / "cloud_mock")]
        import generate_fixtures
        generate_fixtures.ensure()
        if args.suite == "replay":
            archive = cleanup_archive()
            if archive:
                os.environ["YAP_TEST_CLEANUP_ARCHIVE"] = archive
        if args.cloud_url:
            return session.reenter(Path(__file__).resolve(), argv)
        from server import MockServer
        with MockServer() as server:
            return session.reenter(Path(__file__).resolve(), [*argv, "--cloud-url", server.base_url])

    from results import finish, write
    report = {"replay": replay, "bench": bench, "soak": soak, "faults": faults}[args.suite](args)
    if args.suite in ("replay", "faults"):
        return finish(report, args.output)
    write(report, args.output)
    if args.suite == "soak":
        clean = report["complete"] and not report["crashes"] and not report["failed_dictations"]
        return 0 if clean else 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
