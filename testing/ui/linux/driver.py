"""Drives the real Yap binary inside a `session.Desktop`: starts it, dictates, presses keys, and
reads what it did from the outside (the editor, the clipboard, its files, /proc) and from its
YAP_TEST_EVENT_LOG."""
from __future__ import annotations

import json
import os
import queue
import shutil
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request
import wave
from pathlib import Path

from gi.repository import Gio, GLib

from session import APP_ID, HERE, KEYS_APP_ID, REPO, Desktop, SetupError, wait_for

FIXTURES = REPO / "testing/fixtures"
AUDIO = FIXTURES / "audio"
RELEASE = REPO / "linux/target/release/yap"
ENDPOINT = b"https://speechs3proto2-pa.googleapis.com/s3web/prod/streaming/channel"
RELEASES = b"https://api.github.com/repos/getyap/yap/releases/latest"
#: Printed by every version once shortcuts and pasting are set up, just before it takes commands.
READY_LINE = "paste backend:"
CONFIG = {
    "has_completed_onboarding": True,
    "transcription_model": "cloud",
    "cleanup_enabled": False,
    "smart_context_formatting": False,
    "offline_fallback_enabled": False,
    "fallback_model": None,
    "sound_effects_enabled": False,
    "mute_media_while_dictating": False,
}


class Failure(AssertionError):
    """Yap didn't do what it should."""


def bus() -> Gio.DBusConnection:
    return Gio.bus_get_sync(Gio.BusType.SESSION)


def call(name: str, path: str, method: str, args: GLib.Variant | None = None, timeout: float = 10):
    """Calls `interface.method` and returns its unpacked results."""
    interface, member = method.rsplit(".", 1)
    reply = bus().call_sync(name, path, interface, member, args, None,
                            Gio.DBusCallFlags.NONE, int(timeout * 1000), None)
    return reply.unpack() if reply else ()


def owns_name(name: str) -> bool:
    (owned,) = call("org.freedesktop.DBus", "/org/freedesktop/DBus",
                    "org.freedesktop.DBus.NameHasOwner", GLib.Variant("(s)", (name,)))
    return owned


def name_pid(name: str) -> int | None:
    try:
        (pid,) = call("org.freedesktop.DBus", "/org/freedesktop/DBus",
                      "org.freedesktop.DBus.GetConnectionUnixProcessID", GLib.Variant("(s)", (name,)))
        return pid
    except GLib.Error:
        return None


class Cloud:
    """The control API of testing/cloud_mock/server.py."""

    def __init__(self, url: str, control: str | None = None) -> None:
        self.url = url.rstrip("/")
        control = (control or self.url).rstrip("/")
        self.control = control if control.endswith("/__control") else f"{control}/__control"

    def _request(self, action: str, body: dict | None = None) -> dict:
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(f"{self.control}/{action}", data=data,
                                         headers={"Content-Type": "application/json"})
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        with opener.open(request, timeout=10) as response:
            return json.loads(response.read() or b"{}")

    def configure(self, **settings) -> dict:
        return self._request("configure", settings)

    def reset(self) -> dict:
        return self._request("reset", {})

    def stats(self) -> dict:
        return self._request("stats")

    def speech_requests(self) -> int:
        return self.stats()["speech_requests"]


class Editor:
    """target_editor.py, which Yap pastes into."""

    def __init__(self, desktop: Desktop, text: str = "") -> None:
        self.file = desktop.root / f"editor-{time.monotonic_ns()}.txt"
        self.process = subprocess.Popen(
            ["/usr/bin/python3", "-u", str(HERE / "target_editor.py"), "--file", str(self.file),
             "--text", text],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
            stderr=open(desktop.root / "editor.log", "a"),
        )
        self.events: queue.Queue[dict] = queue.Queue()
        self.text = text
        self.changed_ns = 0
        self.focused = False
        self.lock = threading.Condition()
        threading.Thread(target=self._read, daemon=True).start()
        if not self.wait_focus(10):
            raise SetupError(f"the editor didn't get the keyboard focus: {desktop.log_tail('editor')}")

    def _read(self) -> None:
        for line in self.process.stdout:
            event = json.loads(line)
            with self.lock:
                if event["event"] == "changed":
                    self.text, self.changed_ns = event["text"], event["mono_ns"]
                else:
                    self.focused = event["focused"]
                self.lock.notify_all()

    def _send(self, **request) -> None:
        self.process.stdin.write(json.dumps(request) + "\n")
        self.process.stdin.flush()

    def wait_focus(self, timeout: float = 5) -> bool:
        with self.lock:
            return self.lock.wait_for(lambda: self.focused, timeout)

    def reset(self, text: str = "") -> None:
        """Replaces the text and asks for the focus."""
        before = self.changed_ns
        self._send(text=text, focus=True)
        with self.lock:
            self.lock.wait_for(lambda: self.changed_ns != before and self.text == text, 5)
        if not self.wait_focus():
            raise Failure("the editor lost the keyboard focus")

    def hide(self) -> None:
        """Lets go of the focus, which another window can't take without a window manager."""
        self._send(hide=True)
        with self.lock:
            self.lock.wait_for(lambda: not self.focused, 3)

    def wait_change(self, since_ns: int, timeout: float = 10) -> str | None:
        """The text after a change later than `since_ns`."""
        with self.lock:
            changed = self.lock.wait_for(lambda: self.changed_ns > since_ns, timeout)
            return self.text if changed else None

    def close(self) -> None:
        self.process.stdin.close()
        try:
            self.process.wait(3)
        except subprocess.TimeoutExpired:
            self.process.kill()


class Clipboard:
    def __init__(self, desktop: Desktop) -> None:
        wayland = desktop.is_kwin
        self.copy = ["wl-copy"] if wayland else ["xclip", "-selection", "clipboard"]
        self.paste = ["wl-paste", "--no-newline"] if wayland else ["xclip", "-selection", "clipboard", "-o"]

    def set(self, text: str) -> None:
        subprocess.run(self.copy, input=text.encode(), check=True, timeout=10,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def get(self) -> str:
        done = subprocess.run(self.paste, capture_output=True, timeout=10)
        return done.stdout.decode("utf-8", "replace")


class Keys:
    """Presses keys in the virtual KWin through the desktop portal, like a remote desktop app. They
    pass through KWin's input handling, so global shortcuts and focus apply."""

    CTRL, ALT, SHIFT, ESC, SPACE = 0xFFE3, 0xFFE9, 0xFFE1, 0xFF1B, 0x20
    DESKTOP = ("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop")

    def __init__(self) -> None:
        # Its own connection, as a portal remembers one app per connection.
        address = Gio.dbus_address_get_for_bus_sync(Gio.BusType.SESSION)
        flags = Gio.DBusConnectionFlags
        self.bus = Gio.DBusConnection.new_for_address_sync(
            address, flags.AUTHENTICATION_CLIENT | flags.MESSAGE_BUS_CONNECTION)
        self._call("org.freedesktop.host.portal.Registry.Register",
                   GLib.Variant("(sa{sv})", (KEYS_APP_ID, {})))
        self.count = 0
        self.down: list[int] = []
        started = self._request("CreateSession", "(a{sv})", (),
                                {"session_handle_token": GLib.Variant("s", "yapkeys")})
        self.session = started["session_handle"]
        self._request("SelectDevices", "(oa{sv})", (self.session,), {"types": GLib.Variant("u", 1)})
        self._request("Start", "(osa{sv})", (self.session, ""), {})

    def _call(self, method: str, args: GLib.Variant):
        interface, member = method.rsplit(".", 1)
        return self.bus.call_sync(*self.DESKTOP, interface, member, args, None,
                                  Gio.DBusCallFlags.NONE, 10_000, None)

    def _request(self, method: str, signature: str, args: tuple, options: dict) -> dict:
        self.count += 1
        token = f"yap{self.count}"
        sender = self.bus.get_unique_name()[1:].replace(".", "_")
        path = f"{self.DESKTOP[1]}/request/{sender}/{token}"
        answers = []
        context = GLib.MainContext.default()
        subscription = self.bus.signal_subscribe(
            None, "org.freedesktop.portal.Request", "Response", path, None,
            Gio.DBusSignalFlags.NONE, lambda *signal: answers.append(signal[5].unpack()))
        try:
            options = {**options, "handle_token": GLib.Variant("s", token)}
            self._call(f"org.freedesktop.portal.RemoteDesktop.{method}",
                       GLib.Variant(signature, (*args, options)))
            wait_for(lambda: (context.iteration(False), answers)[1], 10, 0.005)
        finally:
            self.bus.signal_unsubscribe(subscription)
        if not answers or answers[0][0] != 0:
            raise SetupError(f"the portal refused {method}: {answers}")
        return answers[0][1]

    def key(self, keysym: int, down: bool) -> None:
        self._call("org.freedesktop.portal.RemoteDesktop.NotifyKeyboardKeysym",
                   GLib.Variant("(oa{sv}iu)", (self.session, {}, keysym, int(down))))

        self.down.append(keysym) if down else self.down.remove(keysym)

    def release_all(self) -> None:
        for keysym in list(self.down):
            self.key(keysym, False)

    def press(self, *keysyms: int) -> None:
        for keysym in keysyms:
            self.key(keysym, True)

    def release(self, *keysyms: int) -> None:
        for keysym in reversed(keysyms):
            self.key(keysym, False)

    def tap(self, *keysyms: int) -> None:
        self.press(*keysyms)
        time.sleep(0.03)
        self.release(*keysyms)


def redirected_copy(binary: Path, folder: Path, cloud_url: str) -> tuple[Path, bool]:
    """A copy of an old release that talks to the test server, which it has no setting for. The
    addresses in the binary are replaced with ones of the same length, padded as a user name."""
    data = binary.read_bytes()
    host = cloud_url.split("//", 1)[1].rstrip("/").encode()

    redirected = True
    for old, path in ((ENDPOINT, b"/s3web/prod/streaming/channel"), (RELEASES, b"/releases/latest")):
        fill = len(old) - len(b"http://@" + host + path)
        new = b"http://" + b"y" * fill + b"@" + host + path if fill > 0 else None
        if new is None or old not in data:
            redirected = False
        else:
            data = data.replace(old, new)
    copy = folder / "yap-redirected"
    copy.write_bytes(data)
    copy.chmod(0o755)
    return copy, redirected


def proc_status(pid: int) -> dict[str, int]:
    fields = {}
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        name, _, value = line.partition(":")
        first = value.split()[:1]
        if first and first[0].isdigit():
            fields[name] = int(first[0])
    return fields


def rss_mb(pid: int) -> float:
    return proc_status(pid)["VmRSS"] / 1024


def open_fds(pid: int) -> int:
    return len(os.listdir(f"/proc/{pid}/fd"))


def cpu_ticks(pid: int) -> int:
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return int(fields[11]) + int(fields[12])


def context_switches(pid: int) -> int:
    """Voluntary and involuntary switches of every thread. /proc/<pid>/status alone only covers the
    main thread, which sleeps while Yap's workers run."""
    total = 0
    for task in Path(f"/proc/{pid}/task").iterdir():
        try:
            status = (task / "status").read_text()
        except (FileNotFoundError, ProcessLookupError):
            continue
        total += sum(int(line.split(":")[1]) for line in status.splitlines() if "ctxt_switches" in line)
    return total


class Yap:
    """One profile, and the daemon that runs in it."""

    def __init__(self, desktop: Desktop, cloud: Cloud | None, binary: Path = RELEASE, *,
                 config: dict | None = None, env: dict | None = None, hooks: bool = True) -> None:
        self.desktop, self.cloud, self.binary, self.hooks = desktop, cloud, binary, hooks
        self.profile = Path(tempfile.mkdtemp(prefix="profile-", dir=desktop.root))
        # Older versions only know the XDG folders.
        self.config_file = self.profile / "config/yap/config.json"
        self.data = self.profile / "data/yap"
        self.history = self.data / "history"
        self.log = self.profile / "events.jsonl"
        self.stderr = self.profile / "stderr.log"
        self.extra_env = env or {}
        self.process: subprocess.Popen | None = None
        self.startup_ms: float | None = None
        self.config_file.parent.mkdir(parents=True)
        self.data.mkdir(parents=True)
        self.set_config(reload=False, **{**CONFIG, **(config or {})})

    # Process

    def env(self) -> dict[str, str]:
        dead = "http://127.0.0.1:9"  # nothing listens there
        url = self.cloud.url if self.cloud else dead
        env = {
            **os.environ,
            "XDG_CONFIG_HOME": str(self.profile / "config"),
            "XDG_DATA_HOME": str(self.profile / "data"),
            "YAP_SPEECH_ENDPOINT": f"{url}/s3web/prod/streaming/channel",
            "YAP_UPDATE_API_URL": f"{url}/releases/latest",
            "YAP_LOCAL_ASR_BASE_URL": f"{url}/models",
            "YAP_CLEANUP_MODEL_URL": f"{url}/models/cleanup/HexCleanupTagger-3-onnx.zip",
        }
        for name in ("YAP_TEST_EVENT_LOG", "YAP_TEST_AUDIO_WAV", "YAP_TEST_FAULT"):
            env.pop(name, None)
        if self.hooks:
            env["YAP_TEST_EVENT_LOG"] = str(self.log)
        return env | self.extra_env

    def start(self, timeout: float = 20) -> "Yap":
        if self.process and self.process.poll() is None:
            raise SetupError("already running")
        read, write = os.pipe()
        started = time.monotonic_ns()
        self.process = subprocess.Popen([str(self.binary)], env=self.env(), stdin=subprocess.DEVNULL,
                                        stdout=subprocess.DEVNULL, stderr=write)
        os.close(write)
        ready = threading.Event()

        def copy_stderr() -> None:
            with os.fdopen(read, errors="replace") as lines, open(self.stderr, "a") as log:
                for line in lines:
                    if READY_LINE in line and not ready.is_set():
                        self.startup_ms = (time.monotonic_ns() - started) / 1e6
                        ready.set()
                    log.write(line)
                    log.flush()

        threading.Thread(target=copy_stderr, daemon=True).start()
        if not ready.wait(timeout):
            raise Failure(f"Yap didn't start: {self.stderr.read_text()[-500:]}")
        if self.hooks:
            self.wait_event("app_ready", 0, timeout)
        return self

    @property
    def pid(self) -> int:
        return self.process.pid

    def is_running(self) -> bool:
        return self.process is not None and self.process.poll() is None

    def quit(self) -> int:
        """Quits as the tray menu does, and returns the exit code."""
        if self.is_running():
            self.control("Quit")
            try:
                self.process.wait(10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                raise Failure("Yap didn't quit within 10 s")
        return self.process.returncode

    def __enter__(self) -> "Yap":
        return self if self.is_running() else self.start()

    def __exit__(self, *_) -> None:
        pid = self.window_pid()
        if pid:
            os.kill(pid, 15)
        if self.is_running():
            self.process.terminate()
            try:
                self.process.wait(5)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()

    # Commands

    def control(self, method: str, signature: str = "()", *args):
        return call(APP_ID, "/io/github/mohiwalla/yap", f"{APP_ID}.{method}",
                    GLib.Variant(signature, args))

    def cli(self, *args: str) -> str:
        done = subprocess.run([str(self.binary), *args], env=self.env(), capture_output=True,
                              text=True, timeout=30)
        if done.returncode:
            raise Failure(f"yap {' '.join(args)}: {done.stderr.strip()}")
        return done.stdout

    def status(self) -> dict:
        return json.loads(self.control("Status")[0])

    def set_config(self, reload: bool = True, **settings) -> None:
        current = json.loads(self.config_file.read_text()) if self.config_file.exists() else {}
        self.config_file.write_text(json.dumps(current | settings))
        if reload and self.is_running():
            self.control("ReloadConfig")
            # Commands are handled in order, so this waits for the new settings.
            time.sleep(0.15)

    def action(self, name: str) -> None:
        self.control("TestAction", "(s)", name)

    def set_fault(self, name: str) -> None:
        self.control("SetFault", "(s)", name)

    # Events

    def mark(self) -> int:
        """Where the event log ends now. Pass it to `events` for what happens afterwards."""
        return self.log.stat().st_size if self.log.exists() else 0

    def events(self, since: int = 0, name: str | None = None) -> list[dict]:
        if not self.log.exists():
            return []
        with open(self.log, "rb") as log:
            log.seek(since)
            lines = log.read().split(b"\n")[:-1]
        events = [json.loads(line) for line in lines]
        return [event for event in events if name in (None, event["event"])]

    def find_event(self, name: str, since: int) -> dict | None:
        found = self.events(since, name)
        return found[0]["data"] if found else None

    def wait_event(self, name: str, since: int, timeout: float = 15) -> dict:
        def found():
            if not self.is_running() and name not in ("window_closed", "window_opened"):
                raise Failure(f"Yap exited with {self.process.poll()} while waiting for {name}")
            events = self.events(since, name)
            return events[0] if events else None

        event = wait_for(found, timeout, 0.005)
        if event is None:
            names = [event["event"] for event in self.events(since)]
            raise Failure(f"no {name} within {timeout:g} s, only {names}")
        return event["data"]

    # Dictation

    def use_wav(self, wav: Path | None) -> None:
        """Records from a file instead of the microphone from now on."""
        self.control("SetAudioFile", "(s)", str(wav or ""))

    def start_recording(self, wav: Path, *, live: bool | None = None, start=None) -> subprocess.Popen | None:
        """Starts recording `wav`. With a live microphone, returns the player."""
        live = self.desktop.is_kwin if live is None else live
        since = self.mark()
        self.use_wav(None if live else wav)
        (start or (lambda: self.control("StartRecording", "(b)", False)))()
        self.wait_event("record_start", since)
        return self.speak(wav) if live else None

    def speak(self, wav: Path) -> subprocess.Popen:
        if not wait_for(self.desktop.is_recording, 5):
            raise Failure("Yap isn't recording from PipeWire")
        return self.desktop.speak(wav)

    def dictate(self, wav: Path, *, live: bool | None = None, start=None, stop=None) -> int:
        """Records all of `wav`, stops, and waits until Yap is done. Returns the event log mark from
        before."""
        since = self.mark()
        player = self.start_recording(wav, live=live, start=start)
        if player:
            player.wait(30)
            time.sleep(0.15)  # what is still in PipeWire's buffers
        (stop or (lambda: self.control("StopRecording")))()
        self.wait_event("idle", since, 40)
        return since

    # Files

    def history_texts(self) -> list[str]:
        """Newest first."""
        files = sorted(self.history.glob("[0-9]*.txt"), key=lambda path: path.stem, reverse=True)
        return [file.read_text(encoding="utf-8") for file in files]

    def newest_recording(self) -> Path | None:
        return max(self.history.glob("[0-9]*.wav"), key=lambda path: path.stem, default=None)

    # Window

    def window_pid(self) -> int | None:
        return name_pid(f"{APP_ID}.Window")

    def open_window(self, tab: str = "history", timeout: float = 20) -> dict:
        since = self.mark()
        said = self.stderr.stat().st_size
        self.control("OpenTab", "(s)", tab)
        opened = lambda: self.events(since, "window_opened") or self.events(since, "window_closed")  # noqa: E731
        wait_for(opened, timeout, 0.005)
        if not self.events(since, "window_opened"):
            with open(self.stderr, "rb") as log:
                log.seek(said)
                # For example, that a QML module such as Kirigami isn't installed.
                raise Failure(f"the window didn't open: {log.read().decode(errors='replace').strip()[-600:]}")
        return self.wait_event("window_opened", since, timeout)

    def close_window(self) -> None:
        since = self.mark()
        call(f"{APP_ID}.Window", "/io/github/mohiwalla/yap/Window", f"{APP_ID}.Window.Close")
        self.wait_event("window_closed", since, 10)
        if not wait_for(lambda: not owns_name(f"{APP_ID}.Window"), 5):
            raise Failure("the window process is still running")


def wav_seconds(path: Path) -> float:
    with wave.open(str(path)) as file:
        return file.getnframes() / file.getframerate()


def install_cleanup_model(yap: Yap) -> bool:
    """Copies the real cleanup model from YAP_TEST_CLEANUP_ARCHIVE into the profile."""
    path = os.environ.get("YAP_TEST_CLEANUP_ARCHIVE")
    if not path or not Path(path).is_file():
        return False
    (yap.data / "models").mkdir(exist_ok=True)
    shutil.copy(path, yap.data / "models/cleanup-v3.zip")
    return True
