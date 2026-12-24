#!/usr/bin/python3
"""Operates the real Yap window and dictates into a real editor through AT-SPI2.

    atspi_ui_test.py --cloud-url URL [--control-url URL] [--binary FILE] [--output FILE]

Needs python3-gi with Atspi 2.0 and GTK 3. Runs in an isolated session, see session.py. Set
YAP_TEST_DISPLAY to kwin or xvfb to choose the display stack. Exits with 0 only if everything passed.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import session  # noqa: E402

TRANSCRIPTS = {
    "2026-10-05_09-00-00": "Do not run --force without 3 backups at 10.30.",
    "2026-10-05_10-00-00": "Let's meet on Wednesday.",
    "2026-10-06_14-03-22": "Buy milk & bread.",
}


def parse(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--cloud-url", required=True)
    parser.add_argument("--control-url")
    parser.add_argument("--binary", type=Path, default=session.REPO / "linux/target/release/yap")
    parser.add_argument("--output", type=Path)
    return parser.parse_args(argv)


def run(args: argparse.Namespace) -> dict:
    from a11y import State, Typist, YapWindow, app
    from driver import AUDIO, Clipboard, Cloud, Editor, Yap
    from results import Suite
    from session import Desktop, wait_for

    cloud = Cloud(args.cloud_url, args.control_url)
    with Desktop() as desktop, Suite("ui", desktop) as suite:
        cloud.reset()
        yap = Yap(desktop, cloud, args.binary, config={"smart_context_formatting": True})
        yap.history.mkdir()
        for entry, text in TRANSCRIPTS.items():
            (yap.history / f"{entry}.txt").write_text(text)
            (yap.history / f"{entry}.wav").write_bytes((AUDIO / "context_continuation.wav").read_bytes())

        with yap:
            typist = Typist(desktop)
            window = None

            with suite.result("window_in_accessibility_tree") as check:
                window = YapWindow(yap)
                check.equal("application", window.app.name, "yap")
                check.equal("process", window.app.raw.get_process_id(), yap.window_pid())
                check.equal("window", window.frame.name, "Yap")
                check.info(open_ms=window.opened["open_ms"], window_rss_kb=window.opened["rss_kb"])
            if window is None:
                return suite.report

            with suite.result("navigate_tabs") as check:
                for tab, title in [*YapWindow.TABS.items(), ("history", "History")]:
                    window.show(tab)
                    check.true(f"{title} opens", window.page(title).find_all("panel", title))
                    others = [t for t in YapWindow.TABS.values() if t != title]
                    check.true(f"only {title} shows", not any(
                        window.frame.find_all("panel", other) for other in others))

            with suite.result("history_controls") as check:
                page = window.show("history")
                search = page.find("text", "Search")
                check.true("the search field is editable", search.has(State.EDITABLE))
                newest_first = list(reversed(TRANSCRIPTS.values()))
                wait_for(lambda: window.rows() == newest_first, 3)
                check.equal("transcripts, newest first", window.rows(), newest_first)
                for button in ("Copy", "Play Recording", "More"):
                    check.equal(f"every transcript has {button}", len(page.find_all("button", button)), 3)

            with suite.result("history_search_filters") as check:
                window.show("history")
                window.search(typist, "wdnsday")
                shown = ["Let's meet on Wednesday."]
                wait_for(lambda: [plain(row) for row in window.rows()] == shown, 3)
                check.equal("fuzzy matches", [plain(row) for row in window.rows()], shown)
                window.page("History").find("button", "Clear search").act()
                check.true("clearing brings all back", wait_for(lambda: len(window.rows()) == 3, 3))

            with suite.result("history_delete_asks_first") as check:
                window.menu("Buy milk & bread.", "Delete")
                window.app.find("button", "Cancel").act()
                check.true("Cancel keeps it", (yap.history / "2026-10-06_14-03-22.txt").exists())
                wait_for(lambda: not window.app.find_all("button", "Cancel"), 3)
                window.menu("Buy milk & bread.", "Delete")
                window.app.find("button", "Delete").act()
                gone = wait_for(lambda: not list(yap.history.glob("2026-10-06*")), 5)
                check.true("Delete removes the text and the recording", gone)
                check.true("it leaves the list", wait_for(lambda: len(window.rows()) == 2, 3))

            with suite.result("models_page") as check:
                page = window.show("models")
                for model in ("Yap Cloud", "Cohere Transcribe 2.0 Nano", "Parakeet Ultra",
                              "Parakeet v3", "Parakeet v2"):
                    check.true(model, page.find_all("radio button", model, showing=None))
                check.true("Yap Cloud is selected", page.find("radio button", "Yap Cloud").has(State.CHECKED))
                fallback = page.find("combo box", "Nothing (show an error)", showing=None)
                check.true("the offline fallback can be chosen", fallback.has(State.ENABLED))
                check.true("cleanup is offered", page.find_all("check box", "Clean up dictation", showing=None))

                def fits(button) -> bool:
                    left, _, width, _ = window.frame.extents()
                    x, _, w, _ = button.extents()
                    return w > 0 and left <= x and x + w <= left + width

                buttons = page.find_all("button", "Download", showing=None)
                check.equal("every on-device model has a Download button", len(buttons), 4)
                # The page slides in first.
                check.true("they are inside the window", wait_for(lambda: all(map(fits, buttons)), 3),
                           f"{[b.extents() for b in buttons]} in {window.frame.extents()}")

            with suite.result("settings_page") as check:
                page = window.show("settings")
                if desktop.is_kwin:
                    for keys in ("Ctrl+Space", "Ctrl+Shift+Space", "Ctrl+Alt+V"):
                        check.true(f"{keys} can be changed", page.find_all("button", keys))
                    page.find("combo box", "System Default (Auto)")
                else:
                    # Without KDE, Settings explains how to bind a command instead.
                    check.true("offers `yap --toggle`", page.find_all(
                        "label", lambda name: name.startswith("Bind this command to a key")))
                notice = page.find("label", lambda name: name.startswith("Fits dictation"))
                check.equal("the notice while accessibility is on", notice.name,
                            "Fits dictation to the text around the cursor.")
                confirm = page.find("check box", "Confirm before deleting transcriptions", showing=None)
                check.true("confirm-delete is on", confirm.has(State.CHECKED))
                confirm.act("Toggle" if confirm.raw.get_n_actions() else "Press")
                saved = wait_for(lambda: '"confirm_delete": false' in yap.config_file.read_text(), 3)
                check.true("switching it off is saved", saved)
                check.true("it shows as off", wait_for(lambda: not confirm.has(State.CHECKED), 2))

            with suite.result("settings_accessibility_notice") as check:
                desktop.set_accessibility(False)
                try:
                    window.show("about")
                    page = window.show("settings")
                    off = page.find("label", lambda name: name.startswith("Fits dictation")).name
                    check.true("says that the service is off", off.endswith("which is off."), off)
                finally:
                    desktop.set_accessibility(True)

            with suite.result("about_page") as check:
                page = window.show("about")
                version = yap.status()["version"]
                check.true("shows the running version", page.find_all("label", f"Version {version}"))
                page.find("button", "Check for Updates").act()
                check.true("reports the answer", page.find("button", "Recheck for updates"))
                check.true("asked the release server", cloud.stats()["update_requests"] >= 1)

            with suite.result("close_window") as check:
                yap.close_window()
                check.true("the window process is gone", yap.window_pid() is None)
                check.true("the daemon goes on", yap.is_running())

            with suite.result("dictate_into_editor") as check:
                clipboard = Clipboard(desktop)
                editor = Editor(desktop, "said that")
                accessible = app("target_editor.py").find("text", "Target text")
                clipboard.set("copied earlier")
                editor.reset("said that")
                check.equal("AT-SPI2 sees the text before", accessible.text(), "said that")
                since = yap.dictate(AUDIO / "context_continuation.wav",
                                    start=lambda: yap.cli("--start-recording"),
                                    stop=lambda: yap.cli("--stop-recording"))
                paste = yap.wait_event("paste_done", since)
                start = yap.wait_event("record_start", since)
                source = "live_device" if desktop.is_kwin else "injected_wav"
                check.equal("audio source", start["audio_source"], source)
                check.true("Yap read the text around the cursor", paste["smart_context"])
                check.equal("pasted text", paste["pasted_text"], " and then deploy it.")
                check.equal("editor", editor.text, "said that and then deploy it.")
                check.equal("editor, read through AT-SPI2", accessible.text(), "said that and then deploy it.")
                check.equal("editor's file", editor.file.read_text(), "said that and then deploy it.")
                check.equal("History keeps the original", yap.history_texts()[0], "And then deploy it.")
                if desktop.is_kwin:
                    check.equal("clipboard", clipboard.get(), "copied earlier")
                else:
                    check.skip("clipboard", "Yap can only restore the clipboard on Wayland, with "
                                            "ext-data-control; on X11 it leaves the transcript there")
                check.info(release_to_paste_ms=paste["release_to_paste_ms"])
                editor.close()

            with suite.result("history_shows_the_dictation") as check:
                with YapWindow(yap) as window:
                    window.row("And then deploy it.")
                    check.equal("newest first", window.rows()[0], "And then deploy it.")

            with suite.result("command_line") as check:
                status = json.loads(yap.cli("--status"))
                check.equal("--status: process", status["pid"], yap.pid)
                check.equal("--status: state", status["state"], "idle")
                check.equal("--status: history", status["history_count"], len(yap.history_texts()))
                check.true("--status: usage", all(status[k] > 0 for k in ("rss_kb", "threads", "open_fds")))

                since = yap.mark()
                yap.cli("--open-tab", "about")
                check.equal("--open-tab", yap.wait_event("window_opened", since)["tab"], "about")
                yap.cli("--close-window")
                yap.wait_event("window_closed", since)
                check.true("--close-window", wait_for(lambda: yap.window_pid() is None, 5))

                since = yap.mark()
                yap.cli("--start-recording", "--hold", "--wav", str(AUDIO / "context_continuation.wav"))
                start = yap.wait_event("record_start", since)
                check.equal("--start-recording --hold --wav", (start["mode"], start["audio_source"]),
                            ("hold", "injected_wav"))
                yap.cli("--test-action", "dismiss")
                yap.wait_event("cancelled", since)
                yap.cli("--set-fault", "mic_stall")
                check.equal("--set-fault", yap.status()["fault"], "mic_stall")
                yap.cli("--set-fault", "none")
                for wrong in (("--set-fault", "earthquake"), ("--test-action", "dance")):
                    check.true(f"{' '.join(wrong)} is an error", refuses(yap, *wrong))

            with suite.result("no_crashes") as check:
                check.true("the daemon still runs", yap.is_running())
                check.equal("it quits cleanly", yap.quit(), 0)

        with suite.result("hooks_are_off_for_users") as check:
            with Yap(desktop, cloud, args.binary, hooks=False) as normal:
                check.equal("--status", normal.status()["test_hooks"], False)
                wav = str(AUDIO / "context_continuation.wav")
                for hook in (("--set-fault", "mic_stall"), ("--test-action", "hands-free"),
                             ("--start-recording", "--wav", wav)):
                    check.true(f"{hook[0]} {hook[1]} is refused", refuses(normal, *hook))
                check.equal("nothing was recorded", normal.status()["state"], "idle")

        with suite.result("first_run_setup") as check:
            fresh = Yap(desktop, cloud, args.binary, config={"has_completed_onboarding": False})
            with fresh:
                fresh.wait_event("window_opened", 0, 20)
                frame = app("yap", pid=fresh.window_pid()).find("frame", "Yap")
                for step in ("Microphone", "Pasting", "Shortcut"):
                    check.true(f"checks {step}", frame.find("label", step, timeout=8))
                fresh.close_window()
    return suite.report


def refuses(yap, *command: str) -> bool:
    from driver import Failure
    try:
        yap.cli(*command)
    except Failure:
        return True
    return False


def plain(markup: str) -> str:
    """Text of a History row whose matches are marked up."""
    import html
    import re
    return html.unescape(re.sub(r"<[^>]*>", "", markup))


def main() -> int:
    args = parse(sys.argv[1:])
    if not session.is_inside():
        return session.reenter(Path(__file__).resolve(), sys.argv[1:], 240)
    from results import finish
    return finish(run(args), args.output)


if __name__ == "__main__":
    sys.exit(main())
