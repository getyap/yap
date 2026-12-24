#!/usr/bin/env python3
"""Runs the test suites against the real Windows app: yap.exe, YapUI.exe, the Win32 clipboard, the
keyboard hook and a rich-edit window to paste into.

    windows_runner.py replay --scenarios <path> --cloud-url <url> --control-url <url> --output <json>
    windows_runner.py bench  --output <json> [--iterations N] [--binary <path>] [--label <label>] [--cloud-url <url>]
    windows_runner.py soak   --profile smoke|extended [--dictations N] [--window-cycles N] [--duration-secs S] --cloud-url <url> --output <json>
    windows_runner.py faults --cloud-url <url> --control-url <url> --output <json>
    windows_runner.py ui     --cloud-url <url> --control-url <url> --output <json>

Needs an interactive desktop session, which GitHub's windows-latest has. Build first:

    cargo build --manifest-path windows/Cargo.toml --release
    dotnet publish windows/YapUI/YapUI.csproj -c Release -r win-x64 -o windows/YapUI/publish

What is real and what isn't:
  * Every instance has its own data folder, mutex and pipes, so the user's own Yap keeps running
    untouched. The clipboard and keyboard are shared with the desktop, so don't use the PC meanwhile.
  * Audio comes from the WAV fixtures through YAP_TEST_AUDIO_WAV, because CI has no microphone. No
    result is therefore called "live_native".
  * Results are "simulated" where a fault is injected inside yap.exe, and always under Wine.
  * Shortcuts are real SendInput events that arrive through the real keyboard hook. They carry a tag,
    without which yap.exe ignores injected keys.

Report format: testing/gate/report.py. Only the standard library is used.
"""
from __future__ import annotations

import argparse
import contextlib
import ctypes
import hashlib
import json
import os
import platform
import re
import shutil
import statistics
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.request
import wave
from ctypes import wintypes
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
FIXTURES = REPO / "testing" / "fixtures"
DEFAULT_EXE = REPO / "windows" / "target" / "release" / "yap.exe"
PUBLISHED_UI = REPO / "windows" / "YapUI" / "publish"
HARNESS = REPO / "testing" / "ui" / "windows" / "WinUiaHarness" / "WinUiaHarness.csproj"
CACHE = REPO / "build" / "test-cache"
SPEECH_PATH = "/s3web/prod/streaming/channel"
AUDIO_MODE = "injected_wav_fixture"
#: What every result here exercised. A result adds what it injected to its `detail`.
COVERAGE = ["live_win32_daemon", AUDIO_MODE]
COORDINATOR_CLASS = "YapSingleInstanceMsgWnd"
DEFAULT_MUTEX = r"Local\io.github.mohiwalla.yap.single_instance"
CREATE_NO_WINDOW = 0x0800_0000

#: Time a key or recording is held. Injected audio arrives whole however short this is.
HOLD = 0.35


# --------------------------------------------------------------------------------------------------
# Win32
# --------------------------------------------------------------------------------------------------

if os.name == "nt":
    user32 = ctypes.WinDLL("user32", use_last_error=True)
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    ntdll = ctypes.WinDLL("ntdll")

    def _declare(library, name, result, *arguments):
        function = getattr(library, name)
        function.restype = result
        function.argtypes = arguments

    H, P, U, I, B = wintypes.HANDLE, ctypes.c_void_p, wintypes.UINT, ctypes.c_int, wintypes.BOOL
    W, S = wintypes.HWND, wintypes.LPCWSTR
    for _spec in (
        ("OpenClipboard", B, W), ("CloseClipboard", B), ("EmptyClipboard", B),
        ("GetClipboardData", H, U), ("SetClipboardData", H, U, H), ("EnumClipboardFormats", U, U),
        ("RegisterClipboardFormatW", U, S), ("GetClipboardSequenceNumber", wintypes.DWORD),
        ("GetClipboardFormatNameW", I, U, wintypes.LPWSTR, I),
        ("GetForegroundWindow", W), ("SetForegroundWindow", B, W), ("SetFocus", W, W),
        ("ShowWindow", B, W, I), ("IsWindowVisible", B, W), ("IsWindow", B, W),
        ("GetWindowRect", B, W, ctypes.POINTER(wintypes.RECT)),
        ("GetClassNameW", I, W, wintypes.LPWSTR, I), ("GetWindowTextW", I, W, wintypes.LPWSTR, I),
        ("GetWindowThreadProcessId", wintypes.DWORD, W, ctypes.POINTER(wintypes.DWORD)),
        ("FindWindowExW", W, W, W, S, S), ("GetDlgItem", W, W, I),
        ("SendMessageW", ctypes.c_ssize_t, W, U, ctypes.c_size_t, P),
        ("PostMessageW", B, W, U, ctypes.c_size_t, ctypes.c_ssize_t),
        ("SendMessageTimeoutW", ctypes.c_ssize_t, W, U, ctypes.c_size_t, P, U, U, P),
        ("MapVirtualKeyW", U, U, U), ("SendInput", U, U, P, I), ("GetSystemMetrics", I, I),
        ("SetCursorPos", B, I, I),
        ("CreateWindowExW", W, wintypes.DWORD, S, S, wintypes.DWORD, I, I, I, I, W, H, H, P),
        ("DefWindowProcW", ctypes.c_ssize_t, W, U, ctypes.c_size_t, ctypes.c_ssize_t),
        ("MoveWindow", B, W, I, I, I, I, B),
    ):
        _declare(user32, *_spec)
    for _spec in (
        ("GlobalAlloc", H, U, ctypes.c_size_t), ("GlobalLock", P, H), ("GlobalUnlock", B, H),
        ("GlobalSize", ctypes.c_size_t, H), ("OpenProcess", H, wintypes.DWORD, B, wintypes.DWORD),
        ("CloseHandle", B, H), ("GetModuleHandleW", H, S),
        ("OpenMutexW", H, wintypes.DWORD, B, S),
        ("GetProcessTimes", B, H, P, P, P, P),
        ("K32GetProcessMemoryInfo", B, H, P, wintypes.DWORD),
        ("LoadLibraryW", H, S),
    ):
        _declare(kernel32, *_spec)
    _declare(ntdll, "NtQuerySystemInformation", ctypes.c_long, U, P, U, P)
    ENUM_PROC = ctypes.WINFUNCTYPE(B, W, P)
    WNDPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, W, U, ctypes.c_size_t, ctypes.c_ssize_t)

HWND_MESSAGE = -3
WM_NULL, WM_SETFOCUS, WM_SIZE, WM_SETTEXT, WM_GETTEXT, WM_GETTEXTLENGTH = 0, 7, 5, 0xC, 0xD, 0xE
WM_DESTROY, WM_CLOSE, WM_COMMAND, EM_SETSEL = 2, 0x10, 0x111, 0xB1
CF_UNICODETEXT = 13


def wine_version() -> str | None:
    """None on real Windows."""
    try:
        function = ntdll.wine_get_version
    except AttributeError:
        return None
    function.restype = ctypes.c_char_p
    return function().decode()


def base_mode() -> str:
    # Never "live_native": the microphone is always replaced by a fixture.
    return "simulated" if wine_version() else "headless_ci_native"


def text_of(function, *arguments) -> str:
    buffer = ctypes.create_unicode_buffer(512)
    function(*arguments, buffer, 512)
    return buffer.value


def pid_of(window) -> int:
    pid = wintypes.DWORD()
    user32.GetWindowThreadProcessId(window, ctypes.byref(pid))
    return pid.value


def top_windows(pid: int, visible: bool = True) -> list[int]:
    found = []

    def visit(window, _):
        if pid_of(window) == pid and (not visible or user32.IsWindowVisible(window)):
            found.append(window)
        return True

    user32.EnumWindows(ENUM_PROC(visit), None)
    return found


def children(pid: int) -> list[int]:
    return [child for child, parent, *_ in processes() if parent == pid]


def message_window(pid: int, class_prefix: str) -> int | None:
    window = None
    while True:
        window = user32.FindWindowExW(HWND_MESSAGE, window, None, None)
        if not window:
            return None
        if pid_of(window) == pid and text_of(user32.GetClassNameW, window).startswith(class_prefix):
            return window


def wait_until(condition, timeout: float, what: str, interval: float = 0.02):
    """The first truthy value of `condition()`."""
    deadline = time.monotonic() + timeout
    while True:
        value = condition()
        if value:
            return value
        if time.monotonic() >= deadline:
            raise TimeoutError(f"timed out after {timeout:g} s waiting for {what}")
        time.sleep(interval)


# Keyboard and mouse

class KeyInput(ctypes.Structure):
    _fields_ = [
        ("vk", ctypes.c_ushort), ("scan", ctypes.c_ushort), ("flags", ctypes.c_uint),
        ("time", ctypes.c_uint), ("extra", ctypes.c_size_t),
    ]


class MouseInput(ctypes.Structure):
    _fields_ = [
        ("dx", ctypes.c_long), ("dy", ctypes.c_long), ("data", ctypes.c_uint),
        ("flags", ctypes.c_uint), ("time", ctypes.c_uint), ("extra", ctypes.c_size_t),
    ]


class InputUnion(ctypes.Union):
    _fields_ = [("key", KeyInput), ("mouse", MouseInput)]


class Input(ctypes.Structure):
    _fields_ = [("type", ctypes.c_uint), ("u", InputUnion)]


#: TEST_KEY_TAG in windows/yap-win/src/shortcuts.rs. Without it Yap ignores injected keys.
KEY_TAG = 0x5941_5054
VK = {"RCtrl": 0xA3, "LCtrl": 0xA2, "Space": 0x20, "Esc": 0x1B, "LAlt": 0xA4, "V": 0x56, "F9": 0x78}
EXTENDED = {0xA3, 0xA5}


def send(*inputs: Input) -> None:
    array = (Input * len(inputs))(*inputs)
    if user32.SendInput(len(inputs), array, ctypes.sizeof(Input)) != len(inputs):
        raise RuntimeError("SendInput was blocked; is this an interactive desktop session?")


def key(name: str, down: bool) -> None:
    vk = VK[name]
    event = Input(type=1)
    flags = (0 if down else 2) | (1 if vk in EXTENDED else 0)
    event.u.key = KeyInput(vk, user32.MapVirtualKeyW(vk, 0), flags, 0, KEY_TAG)
    send(event)
    time.sleep(0.03)


def tap(*names: str) -> None:
    for name in names:
        key(name, True)
    for name in reversed(names):
        key(name, False)


def click(window) -> None:
    rect = wintypes.RECT()
    user32.GetWindowRect(window, ctypes.byref(rect))
    user32.SetCursorPos((rect.left + rect.right) // 2, (rect.top + rect.bottom) // 2)
    events = [Input(type=0), Input(type=0)]
    events[0].u.mouse, events[1].u.mouse = MouseInput(flags=2), MouseInput(flags=4)
    send(*events)


# Clipboard

def own_window() -> int:
    """A hidden window of this thread. A clipboard opened without one may not lock out other programs."""
    window = user32.CreateWindowExW(0, "STATIC", "", 0, 0, 0, 0, 0, HWND_MESSAGE, None, None, None)
    if not window:
        raise ctypes.WinError(ctypes.get_last_error())
    return window


@contextlib.contextmanager
def open_clipboard(timeout: float = 3, window: int | None = None):
    wait_until(lambda: user32.OpenClipboard(window), timeout, "the clipboard", 0.01)
    try:
        yield
    finally:
        user32.CloseClipboard()


def set_clipboard(text: str, extra: dict[str, bytes] | None = None) -> None:
    items = {CF_UNICODETEXT: text.encode("utf-16-le") + b"\0\0"}
    for name, data in (extra or {}).items():
        items[user32.RegisterClipboardFormatW(name)] = data
    with open_clipboard():
        user32.EmptyClipboard()
        for kind, data in items.items():
            handle = kernel32.GlobalAlloc(2, len(data))
            ctypes.memmove(kernel32.GlobalLock(handle), data, len(data))
            kernel32.GlobalUnlock(handle)
            if not user32.SetClipboardData(kind, handle):
                raise ctypes.WinError(ctypes.get_last_error())


def clipboard_bytes(kind: int) -> bytes | None:
    with open_clipboard():
        handle = user32.GetClipboardData(kind)
        if not handle:
            return None
        pointer = kernel32.GlobalLock(handle)
        try:
            return ctypes.string_at(pointer, kernel32.GlobalSize(handle))
        finally:
            kernel32.GlobalUnlock(handle)


def clipboard_text() -> str | None:
    data = clipboard_bytes(CF_UNICODETEXT)
    return None if data is None else data.decode("utf-16-le").split("\0")[0]


# Processes

class Memory(ctypes.Structure):
    """PROCESS_MEMORY_COUNTERS_EX"""

    _fields_ = [("cb", ctypes.c_uint), ("faults", ctypes.c_uint)] + [
        (name, ctypes.c_size_t)
        for name in ("peak", "working_set", "a", "b", "c", "d", "e", "f", "private")
    ]


class Process:
    """Measures a process from outside, so older builds without test hooks are measured alike."""

    def __init__(self, pid: int) -> None:
        self.pid = pid
        self.handle = kernel32.OpenProcess(0x1000 | 0x0010 | 0x0400, False, pid)
        if not self.handle:
            raise ctypes.WinError(ctypes.get_last_error())

    def close(self) -> None:
        kernel32.CloseHandle(self.handle)

    def memory_mb(self) -> tuple[float, float]:
        """Working set and private bytes."""
        memory = Memory(cb=ctypes.sizeof(Memory))
        if not kernel32.K32GetProcessMemoryInfo(self.handle, ctypes.byref(memory), memory.cb):
            raise ctypes.WinError(ctypes.get_last_error())
        return memory.working_set / 2**20, memory.private / 2**20

    def cpu_seconds(self) -> float:
        times = [ctypes.c_uint64() for _ in range(4)]
        if not kernel32.GetProcessTimes(self.handle, *map(ctypes.byref, times)):
            raise ctypes.WinError(ctypes.get_last_error())
        return (times[2].value + times[3].value) / 1e7

    def threads(self) -> tuple[int, int, int]:
        """Threads, handles and context switches so far."""
        for pid, _, count, handles, switches in processes():
            if pid == self.pid:
                return count, handles, switches
        raise ProcessLookupError(self.pid)


def processes():
    """PID, parent PID, threads, handles and context switches of every process, read from
    SYSTEM_PROCESS_INFORMATION on 64-bit Windows."""
    size, needed = 1 << 20, ctypes.c_ulong()
    while True:
        buffer = ctypes.create_string_buffer(size)
        status = ntdll.NtQuerySystemInformation(5, buffer, size, ctypes.byref(needed))
        if status == 0:
            break
        if status & 0xFFFF_FFFF != 0xC000_0004:  # STATUS_INFO_LENGTH_MISMATCH
            raise OSError(f"NtQuerySystemInformation: {status & 0xFFFFFFFF:#x}")
        size *= 2
    at = 0
    while True:
        following, count = struct.unpack_from("<II", buffer, at)
        pid, parent, handles = struct.unpack_from("<QQI", buffer, at + 80)
        switches = sum(struct.unpack_from("<I", buffer, at + 256 + 80 * i + 64)[0] for i in range(count))
        yield pid, parent, count, handles, switches
        if not following:
            return
        at += following


# --------------------------------------------------------------------------------------------------
# The app under test
# --------------------------------------------------------------------------------------------------

def scratch(prefix: str) -> Path:
    return Path(tempfile.mkdtemp(prefix=f"yap-test-{prefix}-"))


def remove(folder: Path) -> None:
    # A folder holding a junction must not be followed into the published UI.
    link = folder / "ui"
    if link.is_dir() and os.path.realpath(link) != str(link):
        with contextlib.suppress(OSError):
            os.rmdir(link)
    shutil.rmtree(folder, ignore_errors=True)


def stage(exe: Path, with_ui: bool) -> Path:
    """Copies yap.exe with its DLLs, next to the WinUI companion or without one.

    yap.exe looks for YapUI.exe beside itself and falls back to its Win32 windows.
    """
    if not exe.is_file():
        raise FileNotFoundError(f"{exe} is missing; build it or pass --binary")
    folder = scratch("app")
    shutil.copy2(exe, folder / "yap.exe")
    for library in exe.parent.glob("*.dll"):
        shutil.copy2(library, folder)
    if with_ui:
        if not (PUBLISHED_UI / "YapUI.exe").is_file():
            raise FileNotFoundError(f"{PUBLISHED_UI / 'YapUI.exe'} is missing; publish it first")
        import _winapi

        _winapi.CreateJunction(str(PUBLISHED_UI), str(folder / "ui"))
    return folder / "yap.exe"


class Events:
    """Follows YAP_TEST_EVENT_LOG."""

    def __init__(self, path: Path) -> None:
        self.path, self.seen, self.offset = path, [], 0

    def read(self) -> list[dict]:
        if self.path.exists():
            with self.path.open("rb") as log:
                log.seek(self.offset)
                data = log.read()
            complete = data[: data.rfind(b"\n") + 1]
            self.offset += len(complete)
            self.seen += [json.loads(line) for line in complete.splitlines()]
        return self.seen

    def mark(self) -> int:
        return len(self.read())

    def since(self, mark: int, *names: str) -> list[dict]:
        return [event for event in self.read()[mark:] if event["event"] in names]

    def wait(self, mark: int, *names: str, timeout: float = 15) -> dict:
        return wait_until(lambda: self.since(mark, *names), timeout, " or ".join(names), 0.01)[0]


class App:
    """One isolated yap.exe."""

    counter = 0

    def __init__(self, exe: Path, cloud_url: str | None = None, config: dict | None = None,
                 data: Path | None = None) -> None:
        App.counter += 1
        self.exe, self.owns_data = exe, data is None
        self.data = data or scratch("data")
        self.name = f"yap-test-{os.getpid()}-{App.counter}"
        self.events = Events(self.data / "events.jsonl")
        self.process: subprocess.Popen | None = None
        if config is not None:
            (self.data / "config.json").write_text(json.dumps(config), encoding="utf-8")
        self.env = {
            **{k: v for k, v in os.environ.items() if not k.startswith("YAP_")},
            "YAP_DATA_DIR": str(self.data),
            "YAP_MUTEX_NAME": self.name,
            "YAP_PIPE_NAME": self.name,
            "YAP_TEST_EVENT_LOG": str(self.events.path),
            "YAP_TEST_AUDIO_WAV": str(FIXTURES / "audio" / "context_continuation.wav"),
            # Builds from before YAP_DATA_DIR find their folder through this.
            "APPDATA": str(self.data / "roaming"),
            # Nothing may reach the real services. Port 9 refuses at once.
            "YAP_SPEECH_ENDPOINT": (cloud_url or "http://127.0.0.1:9") + SPEECH_PATH,
            "YAP_LOCAL_ASR_BASE_URL": (cloud_url or "http://127.0.0.1:9") + "/models",
            "YAP_CLEANUP_MODEL_URL": (cloud_url or "http://127.0.0.1:9") + "/models/cleanup/model.zip",
            "YAP_UPDATE_API_URL": (cloud_url or "http://127.0.0.1:9") + "/releases/latest",
        }

    def __enter__(self) -> App:
        try:
            self.start()
        except BaseException:
            self.close()
            raise
        return self

    def __exit__(self, *_) -> None:
        self.close()

    def start(self) -> float:
        """Starts the app and returns the milliseconds until its message loop answers."""
        started = time.perf_counter()
        self.process = subprocess.Popen(
            [str(self.exe)], env=self.env, cwd=self.exe.parent,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )

        def answers():
            if self.process.poll() is not None:
                raise RuntimeError(f"yap.exe exited at startup with code {self.process.returncode & 0xFFFFFFFF:#x}")
            window = message_window(self.process.pid, COORDINATOR_CLASS)
            # The window exists before the app is ready, but only the message loop answers.
            return window and user32.SendMessageTimeoutW(window, WM_NULL, 0, None, 2, 10_000, None)

        wait_until(answers, 30, "yap.exe to start", 0.001)
        return (time.perf_counter() - started) * 1000

    def has_seams(self) -> bool:
        """False for builds from before the test hooks."""
        try:
            return self.command("status", connect_timeout=2)["ok"]
        except OSError:
            return False

    def alive(self) -> bool:
        return self.process is not None and self.process.poll() is None

    def request(self, message: dict, connect_timeout: float = 5) -> dict:
        path = rf"\\.\pipe\{self.name}.control"
        deadline = time.monotonic() + connect_timeout
        while True:
            try:
                pipe = os.open(path, os.O_RDWR | os.O_BINARY)
                break
            except OSError:
                if not self.alive():
                    raise RuntimeError(f"yap.exe is gone: {self.crash_report()}") from None
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.005)
        try:
            os.write(pipe, json.dumps(message).encode() + b"\n")
            reply = b""
            while not reply.endswith(b"\n"):
                block = os.read(pipe, 65_536)
                if not block:
                    raise RuntimeError("yap.exe closed the control pipe")
                reply += block
        finally:
            os.close(pipe)
        return json.loads(reply)

    def command(self, name: str, connect_timeout: float = 5, **fields) -> dict:
        reply = self.request({"cmd": name, **fields}, connect_timeout)
        if not reply.get("ok"):
            raise RuntimeError(f"{name}: {reply.get('error')}")
        return reply

    def command_line(self, message: dict) -> dict:
        """The same through `yap.exe --test-cmd`."""
        done = subprocess.run([str(self.exe), "--test-cmd", json.dumps(message)], env=self.env,
                              capture_output=True, text=True, encoding="utf-8", timeout=30)
        return {**json.loads(done.stdout), "exit_code": done.returncode}

    def state(self) -> str:
        return self.command("status")["state"]

    def wait_state(self, *states: str, timeout: float = 10) -> str:
        return wait_until(lambda: (s := self.state()) in states and s, timeout, f"state {'/'.join(states)}")

    def config(self) -> dict:
        return self.command("get_config")["config"]

    def set_config(self, **changes) -> None:
        self.command("set_config", config=changes)

    def use_clip(self, name: str) -> None:
        path = FIXTURES / "audio" / name
        if not path.is_file():
            raise FileNotFoundError(path)
        self.command("set_wav", path=str(path))

    def history(self) -> list[tuple[str, str]]:
        """IDs and texts on disk, newest first."""
        # By ID, not by file name: "…-22-2" is newer than "…-22", but "…-22-2.txt" sorts before "…-22.txt".
        files = sorted((self.data / "history").glob("2*.txt"), key=lambda file: file.stem, reverse=True)
        return [(file.stem, file.read_text(encoding="utf-8")) for file in files]

    def crash_report(self) -> str:
        code = self.process.returncode if self.process else None
        log = self.data / "yap.log"
        tail = log.read_text(encoding="utf-8", errors="replace").splitlines()[-4:] if log.exists() else []
        return " | ".join([f"exit code {code}", *tail])

    def quit(self) -> int | None:
        """Closes the app normally and returns its exit code."""
        with contextlib.suppress(OSError, RuntimeError):
            self.command("quit")
        with contextlib.suppress(subprocess.TimeoutExpired):
            return self.process.wait(10)
        return None

    def close(self) -> None:
        if self.alive():
            # With its companion: an open YapUI.exe window outlives a yap.exe that was killed.
            subprocess.run(["taskkill", "/T", "/F", "/PID", str(self.process.pid)], capture_output=True)
            with contextlib.suppress(subprocess.TimeoutExpired):
                self.process.wait(5)
            self.process.kill()
            self.process.wait(10)
        if self.owns_data:
            remove(self.data)


# --------------------------------------------------------------------------------------------------
# The window that receives the paste
# --------------------------------------------------------------------------------------------------

def run_target() -> int:
    """`_target`: a window with a rich-edit control, in its own process like any other app."""
    kernel32.LoadLibraryW("Msftedit.dll")
    edit = None

    @WNDPROC
    def procedure(window, message, w, l):
        if message == WM_SETFOCUS and edit:
            user32.SetFocus(edit)
            return 0
        if message == WM_DESTROY:
            user32.PostQuitMessage(0)
            return 0
        return user32.DefWindowProcW(window, message, w, l)

    class WindowClass(ctypes.Structure):
        _fields_ = [
            ("style", ctypes.c_uint), ("procedure", WNDPROC), ("a", ctypes.c_int), ("b", ctypes.c_int),
            ("instance", wintypes.HANDLE), ("icon", wintypes.HANDLE), ("cursor", wintypes.HANDLE),
            ("background", wintypes.HANDLE), ("menu", wintypes.LPCWSTR), ("name", wintypes.LPCWSTR),
        ]

    instance = kernel32.GetModuleHandleW(None)
    window_class = WindowClass(procedure=procedure, instance=instance, background=6, name="YapTestTarget")
    user32.RegisterClassW(ctypes.byref(window_class))
    # Topmost in the top left corner, away from the HUD and Yap's centred windows.
    window = user32.CreateWindowExW(8, "YapTestTarget", "Yap test target", 0x10CF_0000,
                                    20, 20, 460, 220, None, None, instance, None)
    # WS_CHILD | WS_VISIBLE | WS_VSCROLL | ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
    edit = user32.CreateWindowExW(0, "RICHEDIT50W", "", 0x5020_1044, 0, 0, 440, 180, window, None, instance, None)
    if not window or not edit:
        print(json.dumps({"error": f"couldn't create the window: {ctypes.get_last_error()}"}), flush=True)
        return 1
    user32.SetFocus(edit)  # The window took the focus when it appeared, before the control existed.
    print(json.dumps({"window": window, "edit": edit}), flush=True)
    message = wintypes.MSG()
    while user32.GetMessageW(ctypes.byref(message), None, 0, 0) > 0:
        user32.TranslateMessage(ctypes.byref(message))
        user32.DispatchMessageW(ctypes.byref(message))
    return 0


class ThreadInfo(ctypes.Structure):
    """GUITHREADINFO"""

    _fields_ = [("size", wintypes.DWORD), ("flags", wintypes.DWORD)] + [
        (name, wintypes.HWND) for name in ("active", "focus", "capture", "menu", "move", "caret")
    ] + [("rect", wintypes.RECT)]


class Target:
    def __enter__(self) -> Target:
        self.process = subprocess.Popen([sys.executable, __file__, "_target"], stdout=subprocess.PIPE, text=True)
        reply = json.loads(self.process.stdout.readline() or '{"error": "it exited"}')
        if "error" in reply:
            raise RuntimeError(f"paste target: {reply['error']}")
        self.window, self.edit = reply["window"], reply["edit"]
        try:
            self.warm_up()
        except BaseException:
            self.process.kill()
            raise
        return self

    def __exit__(self, *_) -> None:
        self.process.kill()

    def warm_up(self) -> None:
        """Pastes once without Yap. A failure means that this desktop can't run the tests at all."""
        set_clipboard("warm-up")
        self.focus()
        tap("LCtrl", "V")
        wait_until(lambda: self.text() == "warm-up", 15,
                   "a plain Ctrl+V to work; the tests need an unlocked, interactive desktop")
        self.set_text("")

    def focus(self) -> None:
        def in_front():
            info = ThreadInfo(size=ctypes.sizeof(ThreadInfo))
            # Thread 0 is the foreground one.
            return user32.GetGUIThreadInfo(0, ctypes.byref(info)) and info.focus == self.edit

        if not in_front():
            user32.SetForegroundWindow(self.window)
            time.sleep(0.05)
        if not in_front():
            click(self.edit)  # Windows may refuse a programmatic switch, but never a click.
        wait_until(in_front, 5, "the paste target to get the keyboard (is the desktop interactive?)")

    def text(self) -> str:
        length = user32.SendMessageW(self.edit, WM_GETTEXTLENGTH, 0, None)
        buffer = ctypes.create_unicode_buffer(length + 2)
        user32.SendMessageW(self.edit, WM_GETTEXT, length + 1, ctypes.cast(buffer, ctypes.c_void_p))
        return buffer.value

    def set_text(self, text: str) -> None:
        """Replaces the text and puts the cursor at the end."""
        buffer = ctypes.create_unicode_buffer(text)
        user32.SendMessageW(self.edit, WM_SETTEXT, 0, ctypes.cast(buffer, ctypes.c_void_p))
        user32.SendMessageW(self.edit, EM_SETSEL, len(text), len(text))


# --------------------------------------------------------------------------------------------------
# The mock cloud, checks and results
# --------------------------------------------------------------------------------------------------

class Cloud:
    def __init__(self, cloud_url: str, control_url: str | None = None) -> None:
        self.url, self.control = cloud_url.rstrip("/"), (control_url or cloud_url).rstrip("/")

    def call(self, action: str, body: dict | None = None) -> dict:
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(
            f"{self.control}/__control/{action}", data, {"Content-Type": "application/json"}
        )
        # Never through a proxy from the environment.
        with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=10) as reply:
            return json.loads(reply.read() or b"{}")

    def prepare(self, **settings) -> None:
        self.call("reset", {})
        if settings:
            self.call("configure", settings)

    def configure(self, **settings) -> None:
        self.call("configure", settings)

    def stats(self) -> dict:
        return self.call("stats")


class Checks:
    def __init__(self) -> None:
        self.items: list[dict] = []
        self.mode: str | None = None
        self.notes: list[str] = []

    def that(self, name: str, passed: object, detail: str = "") -> bool:
        item = {"name": name, "status": "passed" if passed else "failed"}
        if detail:
            item["detail"] = str(detail)[:1000]
        self.items.append(item)
        return bool(passed)

    def equal(self, name: str, actual: object, expected: object) -> bool:
        return self.that(name, actual == expected, f"got {actual!r}, expected {expected!r}")

    def skip(self, name: str, why: str) -> None:
        """Something that couldn't be checked. The gate counts it as a failure to cover."""
        self.items.append({"name": name, "status": "skipped", "detail": why})


def run_case(result_id: str, body) -> dict:
    """Runs `body(checks)` and turns it into a result. An exception is a failure."""
    checks, started = Checks(), time.monotonic()
    try:
        body(checks)
        if not checks.items:
            checks.that("checked something", False, "the case made no checks")
    except Exception as error:
        where = traceback.extract_tb(error.__traceback__)[-1]
        checks.that("completed", False, f"{type(error).__name__}: {error} ({where.name}:{where.lineno})")
    statuses = {item["status"] for item in checks.items}
    status = "failed" if "failed" in statuses else "skipped" if "skipped" in statuses else "passed"
    result = {"id": result_id, "status": status, "mode": checks.mode or base_mode(),
              "coverage": COVERAGE, "checks": checks.items,
              "seconds": round(time.monotonic() - started, 2)}
    if base_mode() == "simulated":
        result["mode"] = "simulated"
    if checks.notes:
        result["detail"] = "; ".join(checks.notes)
    print(f"  {status:8} {result_id} ({result['seconds']} s)", flush=True)
    for item in checks.items:
        if item["status"] != "passed":
            print(f"           {item['name']}: {item.get('detail', '')}", flush=True)
    return result


def environment() -> dict:
    return {
        "os": platform.platform(),
        "wine": wine_version(),
        "cpu": platform.processor(),
        "cores": os.cpu_count(),
        "ci": os.environ.get("GITHUB_ACTIONS") == "true",
        "display": f"{user32.GetSystemMetrics(0)}x{user32.GetSystemMetrics(1)}",
        "audio_outputs": ctypes.WinDLL("winmm").waveOutGetNumDevs(),
        "audio_inputs": ctypes.WinDLL("winmm").waveInGetNumDevs(),
    }


def report(suite: str, **fields) -> dict:
    return {"platform": "windows", "suite": suite, "mode": base_mode(), "audio_mode": AUDIO_MODE,
            "environment": environment(), **fields}


def write_json(path: Path, value: object) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_name(path.name + ".tmp")
    partial.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    partial.replace(path)


def cleanup_archive() -> Path:
    """The real cleanup model: $YAP_CLEANUP_TEST_ARCHIVE, or downloaded once and checked."""
    source = (REPO / "crates" / "yap-core" / "src" / "cleanup" / "mod.rs").read_text(encoding="utf-8")
    url = re.search(r'const URL: &str = "([^"]+)"', source)[1]
    digest = re.search(r'const HASH: &str = "([^"]+)"', source)[1]
    given = os.environ.get("YAP_CLEANUP_TEST_ARCHIVE")
    path = Path(given) if given else CACHE / "cleanup-v3.zip"
    if not given and not path.is_file():
        print(f"downloading {url}", flush=True)
        with urllib.request.urlopen(url, timeout=60) as reply:
            data = reply.read()
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    if hashlib.sha256(path.read_bytes()).hexdigest() != digest:
        if not given:
            path.unlink()
        raise RuntimeError(f"{path} isn't the pinned cleanup model")
    return path


def install_cleanup(data: Path) -> None:
    (data / "models").mkdir(parents=True, exist_ok=True)
    shutil.copy2(cleanup_archive(), data / "models" / "cleanup-v3.zip")


# --------------------------------------------------------------------------------------------------
# User actions
# --------------------------------------------------------------------------------------------------

OUTCOMES = ("paste_done", "paste_failed", "transcribe_failed", "record_failed")


class Session:
    """An app, the window it pastes into and the mock cloud."""

    def __init__(self, app: App, target: Target, cloud: Cloud | None) -> None:
        self.app, self.target, self.cloud = app, target, cloud

    def record(self, clip: str | None = None, hold: float = HOLD) -> int:
        """Starts and stops one recording. Returns the event mark from before it."""
        if clip:
            self.app.use_clip(clip)
        self.target.focus()
        mark = self.app.events.mark()
        self.app.command("start_recording")
        time.sleep(hold)
        self.app.command("stop_recording")
        return mark

    def finish(self, mark: int, timeout: float = 20) -> dict:
        """Waits for the outcome of a dictation, and until the app is ready for the next one."""
        outcome = self.app.events.wait(mark, *OUTCOMES, timeout=timeout)
        self.app.wait_state("idle", "failed_no_speech", "failed_error", "failed_cancelled")
        return outcome

    def dictate(self, clip: str | None = None, hold: float = HOLD, timeout: float = 20) -> dict:
        return self.finish(self.record(clip, hold), timeout)

    def fresh(self, text: str = "", clipboard: str | None = None) -> None:
        self.target.set_text(text)
        if clipboard is not None:
            set_clipboard(clipboard)

    def nothing_pasted(self, checks: Checks, mark: int, name: str = "nothing pasted") -> None:
        checks.that(name, self.target.text() == "" and not self.app.events.since(mark, "paste_done"),
                    f"document {self.target.text()!r}")

    def latest(self, count: int) -> str | None:
        """The newest saved transcript, once there are `count`."""
        with contextlib.suppress(TimeoutError):
            wait_until(lambda: len(self.app.history()) >= count, 3, "history")
        entries = self.app.history()
        return entries[0][1] if entries else None

    def works(self, checks: Checks, name: str) -> None:
        """An ordinary dictation succeeds, including the clipboard."""
        self.fresh(clipboard="still here")
        event = self.dictate("context_continuation.wav")
        checks.equal(name, (event["event"], self.target.text()), ("paste_done", "And then deploy it."))
        checks.equal(f"{name}: clipboard restored", clipboard_text(), "still here")


# --------------------------------------------------------------------------------------------------
# replay
# --------------------------------------------------------------------------------------------------

class OutputVolume:
    """Mute state of the default speakers, through Core Audio. `muted()` is None without speakers."""

    def __enter__(self) -> OutputVolume:
        ole32 = ctypes.WinDLL("ole32")
        ole32.CoInitializeEx(None, 0)
        guid = lambda text: (ctypes.c_byte * 16)(*__import__("uuid").UUID(text).bytes_le)
        self.volume = None
        enumerator, device, volume = ctypes.c_void_p(), ctypes.c_void_p(), ctypes.c_void_p()
        if ole32.CoCreateInstance(guid("bcde0395-e52f-467c-8e3d-c4579291692e"), None, 23,
                                  guid("a95664d2-9614-4f35-a746-de8db63617e6"), ctypes.byref(enumerator)):
            return self
        if self.method(enumerator, 4, ctypes.c_int, ctypes.c_int, ctypes.c_void_p)(0, 0, ctypes.byref(device)):
            return self
        activate = self.method(device, 3, ctypes.c_void_p, ctypes.c_uint, ctypes.c_void_p, ctypes.c_void_p)
        if activate(guid("5cdf2c82-841e-4546-9722-0cf74078229a"), 23, None, ctypes.byref(volume)) == 0:
            self.volume = volume
        return self

    def __exit__(self, *_) -> None:
        pass

    @staticmethod
    def method(instance, index: int, *arguments):
        table = ctypes.cast(ctypes.cast(instance, ctypes.POINTER(ctypes.c_void_p))[0], ctypes.POINTER(ctypes.c_void_p))
        prototype = ctypes.WINFUNCTYPE(ctypes.c_long, ctypes.c_void_p, *arguments)
        function = prototype(table[index])
        return lambda *values: function(instance, *values)

    def muted(self) -> bool | None:
        if self.volume is None:
            return None
        value = ctypes.c_int()
        self.method(self.volume, 15, ctypes.c_void_p)(ctypes.byref(value))
        return bool(value.value)


class Replay:
    """One method per scenario ID in scenarios.json."""

    def __init__(self, exe: Path, cloud: Cloud, target: Target, spec: dict) -> None:
        self.exe, self.cloud, self.target, self.spec = exe, cloud, target, spec

    def run(self, scenario: dict) -> dict:
        method = getattr(self, scenario["id"], None)

        def body(checks: Checks) -> None:
            if method is None:
                raise NotImplementedError(f"windows_runner.py has no scenario {scenario['id']}")
            method(scenario, checks)

        return run_case(scenario["id"], body)

    @contextlib.contextmanager
    def session(self, scenario: dict, case: dict | None = None, cleanup: bool = False, **config):
        """A fresh app with the scenario's settings, and the mock cloud set up for it."""
        case = case or {}
        cloud = {**self.spec["defaults"]["cloud"], **scenario.get("cloud", {}), **case.get("cloud", {})}
        config = {**self.spec["defaults"]["config"], **scenario.get("config", {}), **case.get("config", {}), **config}
        self.cloud.prepare(**cloud)
        app = App(self.exe, self.cloud.url, config)
        if cleanup:
            install_cleanup(app.data)
        with app:
            setup = {**scenario.get("setup", {}), **case.get("setup", {})}
            session = Session(app, self.target, self.cloud)
            session.fresh(setup.get("text_before_cursor", ""), setup.get("clipboard", "before"))
            yield session

    def dictate_cloud_cleanup_off(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with self.session(scenario) as s:
            # Once through the documented command line; everything else speaks to the pipe directly.
            reply = s.app.command_line({"cmd": "status"})
            checks.equal("yap.exe --test-cmd answers", (reply["exit_code"], reply["state"]), (0, "idle"))
            event = s.dictate(scenario["audio"])
            checks.equal("pasted into the document", s.target.text(), expect["pasted"])
            checks.equal("history", s.latest(1), expect["history_latest"])
            checks.equal("history entries added", len(s.app.history()), expect["history_added"])
            checks.equal("clipboard restored", clipboard_text(), expect["clipboard_after"])
            requests = self.cloud.stats()["speech_requests"]
            checks.that("used the cloud", requests >= expect["min_speech_requests"], f"{requests} requests")
            checks.equal("no cleanup", len(s.app.events.since(0, "cleanup_done")), 0)
            checks.that("latency measured", event["data"].get("release_to_paste_ms"), str(event["data"]))

    def dictate_cloud_cleanup_on(self, scenario: dict, checks: Checks) -> None:
        with self.session(scenario) as s:
            # The app turns cleanup off without its model, and tries to download it.
            s.dictate(scenario["dictations"][0]["audio"])
            checks.equal("raw transcript without the model", s.target.text(),
                         self.spec["fixtures"][scenario["dictations"][0]["audio"]])
        with self.session(scenario, cleanup=True) as s:
            for number, dictation in enumerate(scenario["dictations"], 1):
                s.fresh()
                s.dictate(dictation["audio"], timeout=40)
                text, expect = s.target.text(), dictation["expect"]
                if "pasted" in expect:
                    checks.equal("correction applied", text, expect["pasted"])
                for kept in expect.get("pasted_keeps", []):
                    checks.that(f"keeps {kept!r}", kept in text, text)
                checks.equal(f"history holds the cleaned text {number}", s.latest(number), text)
            checks.equal("cleanup ran", len(s.app.events.since(0, "cleanup_done")), len(scenario["dictations"]))

    def smart_context_paste(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with self.session(scenario) as s:
            event = s.dictate(scenario["audio"])
            data = event["data"]
            before = scenario["setup"]["text_before_cursor"]
            checks.equal("read the text before the cursor through UI Automation", data.get("context_before"), before)
            checks.equal("pasted", data.get("pasted_text"), expect["pasted"])
            checks.equal("document", s.target.text(), expect["document"])
            checks.equal("history keeps the original", s.latest(1), expect["history_latest"])

    def clipboard_preservation(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        extra = {"HTML Format": b"Version:0.9\r\n<b>bold</b>\0", "Yap Test Format": bytes(range(256))}
        with self.session(scenario) as s:
            set_clipboard(scenario["setup"]["clipboard"], extra)
            s.dictate(scenario["audio"])
            checks.equal("pasted", s.target.text(), expect["pasted"])
            checks.equal("text restored", clipboard_text(), expect["clipboard_after"])
            for name, data in extra.items():
                restored = clipboard_bytes(user32.RegisterClipboardFormatW(name)) or b""
                checks.that(f"{name} restored", restored[: len(data)] == data, repr(restored[:40]))

    def paste_last_and_copy_last(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with self.session(scenario) as s:
            s.dictate(scenario["audio"])
            s.latest(1)
            s.fresh()
            mark = s.app.events.mark()
            s.target.focus()
            s.app.command("paste_last")
            s.finish(mark)
            checks.equal("pasted again", s.target.text(), expect["pasted_again"])
            checks.equal("clipboard after paste last", clipboard_text(), expect["clipboard_after_paste_last"])
            # The same through the default shortcut, Ctrl+Alt+V.
            s.fresh()
            mark = s.app.events.mark()
            tap("LCtrl", "LAlt", "V")
            s.finish(mark)
            checks.equal("pasted with the shortcut", s.target.text(), expect["pasted_again"])
            s.app.command("copy_last")
            checks.equal("clipboard after copy last", clipboard_text(), expect["clipboard_after_copy_last"])
            checks.equal("history entries added", len(s.app.history()), expect["history_added"])

    def cancel_and_retry(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with self.session(scenario) as s:
            mark = s.app.events.mark()
            s.target.focus()
            s.app.use_clip(scenario["audio"])
            s.app.command("start_recording")
            time.sleep(HOLD)
            s.app.command("cancel")
            checks.equal("cancelled while recording", s.app.state(), "failed_cancelled")
            s.app.command("cancel")
            checks.equal("dismissed", s.app.state(), "idle")

            s.record()
            checks.equal("waiting for the cloud", s.app.wait_state("transcribing"), "transcribing")
            time.sleep(0.3)
            s.app.command("cancel")
            status = s.app.command("status")
            checks.equal("cancelled while transcribing", status["state"], "failed_cancelled")
            checks.equal("audio retained", status["can_retry"], expect["audio_retained"])
            self.cloud.configure(mode="ok")
            time.sleep(0.5)
            s.nothing_pasted(checks, mark, "nothing pasted before retry")
            checks.equal("history before retry", len(s.app.history()), expect["history_added_before_retry"])

            mark = s.app.events.mark()
            s.app.command("retry")
            s.finish(mark)
            checks.equal("pasted after retry", s.target.text(), expect["history_latest"])
            checks.equal("history", s.latest(1), expect["history_latest"])
            checks.equal("history entries added", len(s.app.history()), expect["history_added"])

    def silence_handling(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with OutputVolume() as speakers, self.session(scenario, mute_media_while_dictating=True) as s:
            before = speakers.muted()
            s.app.use_clip(scenario["audio"])
            s.target.focus()
            mark = s.app.events.mark()
            s.app.command("start_recording")
            time.sleep(HOLD)
            during = speakers.muted()
            s.app.command("stop_recording")
            event = s.finish(mark)
            checks.equal("reported as silence", event["data"].get("reason"), "no_speech")
            s.nothing_pasted(checks, mark)
            checks.equal("history entries added", len(s.app.history()), expect["history_added"])
            checks.equal("clipboard", clipboard_text(), expect["clipboard_after"])
            if before is None:
                checks.that("media restored", speakers.muted() is None, "no output device, so nothing is muted")
                checks.notes.append("this machine has no speakers; muting was not exercised")
            else:
                checks.equal("media muted while recording", during, True)
                checks.equal("media restored", speakers.muted(), before)
            s.works(checks, "ready for the next dictation")

    def shortcuts_hold_handsfree_lockin(self, scenario: dict, checks: Checks) -> None:
        with self.session(scenario) as s:
            s.app.use_clip(scenario["audio"])
            checks.that("keyboard hook installed", s.app.command("status")["shortcuts_installed"])
            count = 0
            for case in scenario["cases"]:
                name, expect = case["id"], case["expect"]
                s.fresh()
                s.target.focus()
                mark = s.app.events.mark()
                held = False
                try:
                    for step in case["steps"]:
                        if step == "press_hold":
                            key("RCtrl", True)
                            held = True
                        elif step == "release_hold":
                            key("RCtrl", False)
                            held = False
                        elif step == "tap_hands_free":
                            # Right Ctrl already supplies the Ctrl of Ctrl+Space.
                            tap("Space") if held else tap("LCtrl", "Space")
                        elif step == "escape":
                            tap("Esc")
                        elif step == "still_recording":
                            checks.equal(f"{name}: locked in", s.app.state(), "recording_hands_free")
                        else:
                            raise NotImplementedError(f"step {step}")
                        time.sleep(HOLD)
                finally:
                    if held:
                        key("RCtrl", False)
                if expect["pasted"] is None:
                    checks.equal(f"{name}: cancelled", s.app.state(), "failed_cancelled")
                    s.nothing_pasted(checks, mark, f"{name}: nothing pasted")
                    checks.equal(f"{name}: history", len(s.app.history()), count + expect.get("history_added", 0))
                    s.app.command("cancel")
                else:
                    s.finish(mark)
                    count += 1
                    checks.equal(f"{name}: pasted", s.target.text(), expect["pasted"])
                    s.latest(count)
                if "recordings" in expect:
                    starts = len(s.app.events.since(mark, "record_start"))
                    checks.equal(f"{name}: recordings", starts, expect["recordings"])

    def cloud_offline_fallback(self, scenario: dict, checks: Checks) -> None:
        for case in scenario["cases"]:
            config = {}
            installed = None
            if case["id"] == "fallback_on":
                config["fallback_model"] = "parakeet-v3"
                folder = os.environ.get("YAP_TEST_MODELS_DIR")
                installed = Path(folder) / "parakeet-v3" if folder else None
            with self.session(scenario, case, **config) as s:
                if installed and installed.is_dir():
                    shutil.copytree(installed, s.app.data / "models" / "parakeet-v3")
                    s.dictate(scenario["audio"], timeout=60)
                    done = s.app.events.since(0, "transcribe_done")
                    checks.that("fallback_on: the local model answered",
                                done and done[-1]["data"]["fallback"] and done[-1]["data"]["model"] == "parakeet-v3",
                                str(done))
                    continue
                if case["id"] == "fallback_on":
                    checks.notes.append("fallback_on ran with the fallback model missing; "
                                        "set YAP_TEST_MODELS_DIR to a folder with parakeet-v3 to run it")
                self.outage(s, checks, case["id"], scenario["audio"])

    def outage(self, s: Session, checks: Checks, name: str, clip: str) -> None:
        """A failed cloud dictation keeps the audio, and Retry works once the cloud is back."""
        s.fresh(clipboard="before")
        saved = len(s.app.history())
        mark = s.record(clip)
        event = s.finish(mark, timeout=40)
        status = s.app.command("status")
        checks.equal(f"{name}: failure shown", (event["event"], status["state"]), ("transcribe_failed", "failed_error"))
        checks.equal(f"{name}: audio retained", status["can_retry"], True)
        s.nothing_pasted(checks, mark, f"{name}: nothing pasted before retry")
        checks.equal(f"{name}: clipboard untouched", clipboard_text(), "before")
        self.cloud.configure(mode="ok")
        mark = s.app.events.mark()
        s.target.focus()
        s.app.command("retry")
        s.finish(mark)
        text = self.spec["fixtures"][clip]
        checks.equal(f"{name}: pasted after retry", s.target.text(), text)
        checks.equal(f"{name}: history", s.latest(saved + 1), text)

    def local_privacy_no_cloud_leak(self, scenario: dict, checks: Checks) -> None:
        for case in scenario["cases"]:
            name = case["id"]
            with self.session(scenario, case, fallback_model="parakeet-v2") as s:
                model = case["config"]["transcription_model"]
                if case["setup"]["model_files"] == "corrupt":
                    corrupt_model(s.app, model)
                    checks.that(f"{name}: counts as downloaded", s.app.command("model_files", id=model)["downloaded"])
                mark = s.app.events.mark()
                s.target.focus()
                s.app.use_clip(scenario["audio"])
                s.app.command("start_recording")
                time.sleep(HOLD)
                s.app.command("stop_recording")
                event = s.finish(mark, timeout=60)
                checks.equal(f"{name}: failure shown", event["event"], "transcribe_failed")
                mark_retry = s.app.events.mark()
                s.app.command("retry")
                if s.app.state() == "transcribing":
                    s.finish(mark_retry, timeout=60)
                time.sleep(0.5)
                s.nothing_pasted(checks, mark, f"{name}: nothing pasted")
                checks.equal(f"{name}: speech requests", self.cloud.stats()["speech_requests"],
                             case["expect"]["speech_requests"])
                checks.that(f"{name}: still running", s.app.alive())
            self.cloud.configure(tripwire=False)

    def fuzzy_search_and_history_export(self, scenario: dict, checks: Checks) -> None:
        cases = {case["id"]: case for case in scenario["cases"]}
        with self.session(scenario) as s:
            folder = s.app.data / "history"
            folder.mkdir(parents=True, exist_ok=True)
            for number, text in enumerate(scenario["setup"]["history"]):
                (folder / f"2026-01-0{number + 1}_10-00-00.txt").write_text(text, encoding="utf-8")

            found = s.app.command("search_history", query=cases["search"]["query"])["matches"]
            expect = cases["search"]["expect"]
            checks.that("search: finds it", found and found[0]["text"] == expect["first"], str(found))
            checks.equal("search: highlighted", "".join(found[0]["matched"]) if found else None, expect["highlighted"])
            ranges = found[0]["ranges"] if found else []
            checks.equal("search: ranges fit the text",
                         "".join(expect["first"][a:b] for a, b in ranges), expect["highlighted"])

            expect = cases["export"]["expect"]
            s.dictate(cases["export"]["audio"])
            s.latest(4)
            entry = s.app.history()[0][0]
            exported = s.app.data / "exported.wav"
            s.app.command("ui", msg={"type": "export_audio", "id": entry, "dest_path": str(exported)})
            wait_until(exported.exists, 5, "the exported file")
            with wave.open(str(exported)) as audio:
                kind = (audio.getframerate(), audio.getnchannels(), audio.getsampwidth(), audio.getcomptype())
                checks.equal("export: 16 kHz mono 16-bit PCM", kind, (16_000, 1, 2, "NONE"))
                length = audio.getnframes() / 16
            checks.that("export: length", abs(length - expect["duration_ms"]) <= expect["tolerance_ms"], f"{length} ms")

            self.delete_through_window(s, checks)

    def delete_through_window(self, s: Session, checks: Checks) -> None:
        """Deletes in the built-in Win32 history window. The ui suite covers the WinUI one."""
        list_id, delete_id, lb_setcursel, lbn_selchange = 202, 208, 0x186, 1
        s.app.command("open_window", tab="history")
        pid = s.app.process.pid
        window = wait_until(lambda: next((w for w in top_windows(pid) if user32.GetDlgItem(w, list_id)), None),
                            5, "the history window")

        def dialog():
            return next((w for w in top_windows(pid) if text_of(user32.GetClassNameW, w) == "#32770"), None)

        def delete_first() -> str:
            entry = s.app.history()[0][0]
            entries = user32.GetDlgItem(window, list_id)
            user32.SendMessageW(entries, lb_setcursel, 0, None)
            user32.SendMessageW(window, WM_COMMAND, lbn_selchange << 16 | list_id, entries)
            # Posted, because the click blocks while the question is open.
            user32.PostMessageW(window, WM_COMMAND, delete_id, user32.GetDlgItem(window, delete_id))
            return entry

        def files(entry: str) -> list[str]:
            return [path.name for path in (s.app.data / "history").glob(f"{entry}.*")]

        s.app.set_config(confirm_delete=True)
        entry = delete_first()
        question = wait_until(dialog, 5, "the delete question")
        checks.that("delete: asks first", question)
        user32.PostMessageW(question, WM_COMMAND, 7, 0)  # IDNO
        wait_until(lambda: not dialog(), 5, "the question to close")
        checks.that("delete: No keeps the files", files(entry), entry)
        delete_first()
        user32.PostMessageW(wait_until(dialog, 5, "the delete question"), WM_COMMAND, 6, 0)  # IDYES
        wait_until(lambda: not files(entry), 5, "the files to be deleted")
        checks.equal("delete: files removed", files(entry), [])

        s.app.set_config(confirm_delete=False)
        entry = delete_first()
        wait_until(lambda: not files(entry), 5, "the files to be deleted")
        checks.that("delete: doesn't ask when turned off", not dialog())

    def restart_persistence(self, scenario: dict, checks: Checks) -> None:
        expect = scenario["expect"]
        with self.session(scenario, cleanup=True, has_completed_onboarding=False) as s:
            app, pid = s.app, s.app.process.pid
            checks.that("onboarding shown on the first start",
                        wait_until(lambda: self.onboarding(pid), 5, "the onboarding window"))
            app.command("ui", msg={"type": "complete_onboarding", "open_settings": False})
            app.command("close_window")
            shortcut = {"vk_code": VK["F9"], "modifiers": 1, "is_modifier_only": False}  # Ctrl+F9
            app.set_config(hands_free=shortcut)
            s.dictate(scenario["audio"], timeout=40)
            s.latest(1)
            before = app.config()
            checks.equal("onboarding completed", before["has_completed_onboarding"], True)
            checks.equal("quits cleanly", app.quit(), 0)

            app.start()
            after = app.config()
            checks.equal("config unchanged", after, before)
            for name, value in scenario["config"].items():
                checks.equal(f"{name} kept", after[name], value)
            checks.equal("shortcut unchanged", after["hands_free"], shortcut)
            checks.equal("history", app.command("status")["last_transcript"], expect["history_latest"])
            time.sleep(0.5)
            checks.equal("onboarding shown", bool(self.onboarding(app.process.pid)), expect["onboarding_shown"])
            s.fresh()
            s.target.focus()
            tap("LCtrl", "F9")
            checks.equal("the changed shortcut works",
                         app.wait_state("recording_hands_free", timeout=5), "recording_hands_free")
            app.command("cancel")

    @staticmethod
    def onboarding(pid: int) -> int | None:
        start_button = 507
        return next((w for w in top_windows(pid) if user32.GetDlgItem(w, start_button)), None)


def corrupt_model(app: App, model: str) -> None:
    for path in map(Path, app.command("model_files", id=model)["files"]):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"not a model" * 100)


def replay(args: argparse.Namespace) -> dict:
    spec = json.loads(args.scenarios.read_text(encoding="utf-8"))
    cloud = Cloud(args.cloud_url, args.control_url)
    # Without YapUI.exe, so the built-in windows open. The ui suite drives the WinUI ones.
    exe = stage(args.binary, with_ui=False)
    try:
        with Target() as target:
            suite = Replay(exe, cloud, target, spec)
            results = [suite.run(scenario) for scenario in spec["scenarios"]]
    finally:
        remove(exe.parent)
    return report("replay", results=results)


# --------------------------------------------------------------------------------------------------
# faults
# --------------------------------------------------------------------------------------------------

class Contender(threading.Thread):
    """Another program that keeps opening the clipboard, as clipboard managers do.

    It holds the clipboard on and off until Yap has put its text there, lets the document read it,
    and grabs it again right when Yap wants to restore the old content.
    """

    def __init__(self, target: Target) -> None:
        super().__init__(daemon=True)
        self.target, self.ready, self.stopped = target, threading.Event(), threading.Event()
        self.held = 0

    def hold(self, seconds: float, until_change_from: int | None = None) -> bool:
        """Returns False if Yap got there first."""
        if not user32.OpenClipboard(self.window):
            return True
        try:
            # Nobody else can change it now. Holding on would only lock out the document.
            if until_change_from not in (None, user32.GetClipboardSequenceNumber()):
                return False
            time.sleep(seconds)
            self.held += 1
            return True
        finally:
            user32.CloseClipboard()

    def run(self) -> None:
        self.window = own_window()
        sequence = user32.GetClipboardSequenceNumber()
        self.ready.set()
        while not self.stopped.is_set() and self.hold(0.05, until_change_from=sequence):
            time.sleep(0.02)
        while not self.stopped.is_set() and not self.target.text():
            time.sleep(0.002)
        for _ in range(4):
            self.hold(0.06)
            time.sleep(0.02)


class Faults:
    def __init__(self, exe: Path, cloud: Cloud, target: Target) -> None:
        self.exe, self.cloud, self.target = exe, cloud, target
        self.spec = json.loads((FIXTURES / "scenarios.json").read_text(encoding="utf-8"))

    @contextlib.contextmanager
    def session(self, **config):
        self.cloud.prepare()
        with App(self.exe, self.cloud.url, {**self.spec["defaults"]["config"], **config}) as app:
            session = Session(app, self.target, self.cloud)
            session.fresh(clipboard="before")
            yield session

    def network(self, mode: str):
        def body(checks: Checks) -> None:
            with self.session() as s:
                self.cloud.configure(mode=mode)
                Replay(self.exe, self.cloud, self.target, self.spec).outage(s, checks, mode, "context_continuation.wav")
                s.works(checks, "next dictation")

        return body

    def microphone(self, fault: str):
        def body(checks: Checks) -> None:
            checks.mode = "simulated"
            checks.notes.append("injected in the capture layer; CI has no microphone to unplug")
            with self.session() as s:
                s.app.command("set_fault", fault=fault)
                mark = s.app.events.mark()
                s.target.focus()
                s.app.command("start_recording")
                time.sleep(1)
                checks.that("fault injected", s.app.events.since(mark, "fault_injected"))
                checks.equal("still answers", s.app.state(), "recording")
                started = time.monotonic()
                s.app.command("stop_recording")
                stopped_in = time.monotonic() - started
                checks.that("stops at once", stopped_in < 1, f"{stopped_in:.2f} s")
                s.finish(mark)
                samples = s.app.events.since(mark, "record_stop")[0]["data"]["samples"]
                checks.that("keeps the audio from before the fault", 0 < samples <= 8_000, f"{samples} samples")
                checks.equal("clipboard", clipboard_text(), "before")
                s.app.command("set_fault", fault="")
                s.app.command("cancel")
                s.works(checks, "works again once reconnected")

        return body

    def permission(self, checks: Checks) -> None:
        checks.mode = "simulated"
        checks.notes.append("injected where WASAPI reports E_ACCESSDENIED; the user's privacy setting isn't changed")
        with self.session() as s:
            s.works(checks, "allowed")
            s.fresh(clipboard="before")
            s.app.command("set_fault", fault="permission_denied")
            mark = s.app.events.mark()
            s.app.command("start_recording")
            checks.equal("denied: failure shown", s.app.state(), "failed_error")
            error = s.app.events.wait(mark, "record_failed")["data"]["error"]
            checks.that("denied: says why", "Privacy" in error, error)
            s.nothing_pasted(checks, mark, "denied: nothing pasted")
            checks.equal("denied: clipboard", clipboard_text(), "before")
            s.app.command("set_fault", fault="")
            s.works(checks, "allowed again")

    def corrupt_primary(self, checks: Checks) -> None:
        with self.session(transcription_model="parakeet-v3") as s:
            corrupt_model(s.app, "parakeet-v3")
            mark = s.record()
            event = s.finish(mark, timeout=60)
            checks.equal("failure shown", (event["event"], s.app.state()), ("transcribe_failed", "failed_error"))
            s.nothing_pasted(checks, mark)
            checks.equal("cloud requests", self.cloud.stats()["speech_requests"], 0)
            s.app.command("cancel")
            s.app.set_config(transcription_model="cloud")
            s.works(checks, "works after switching to the cloud")

    def corrupt_fallback(self, checks: Checks) -> None:
        with self.session(offline_fallback_enabled=True, fallback_model="parakeet-v3") as s:
            corrupt_model(s.app, "parakeet-v3")
            self.cloud.configure(mode="http_503")
            Replay(self.exe, self.cloud, self.target, self.spec).outage(
                s, checks, "outage with a corrupt fallback", "context_continuation.wav")

    def corrupt_download(self, checks: Checks) -> None:
        with self.session() as s:
            for mode in ("corrupt", "http_500"):
                self.cloud.configure(model_mode=mode)
                mark = s.app.events.mark()
                s.app.command("ui", msg={"type": "download_model", "id": "parakeet-v3", "select_when_ready": True})
                outcome = s.app.events.wait(mark, "model_download", timeout=60)["data"]["outcome"]
                checks.that(f"{mode}: download fails", outcome.startswith("Failed"), outcome)
                checks.equal(f"{mode}: not selected", s.app.config()["transcription_model"], "cloud")
            s.works(checks, "dictation still works")

    def contended(self, checks: Checks) -> None:
        with self.session() as s:
            for attempt in range(1, 6):
                s.fresh(clipboard=f"precious {attempt}")
                contender = Contender(self.target)
                mark = s.app.events.mark()
                s.target.focus()
                s.app.command("start_recording")
                time.sleep(HOLD)
                contender.start()
                contender.ready.wait(10)
                s.app.command("stop_recording")
                event = s.finish(mark)
                contender.stopped.set()
                contender.join(5)
                checks.equal(f"{attempt}: pasted", (event["event"], s.target.text()),
                             ("paste_done", "And then deploy it."))
                checks.equal(f"{attempt}: clipboard restored", clipboard_text(), f"precious {attempt}")
                checks.that(f"{attempt}: really contended", contender.held >= 3, f"held {contender.held} times")

    def locked(self, checks: Checks) -> None:
        """Another program never lets go of the clipboard."""
        with self.session() as s:
            mark = s.app.events.mark()
            s.target.focus()
            s.app.command("start_recording")
            time.sleep(HOLD)
            with open_clipboard(window=own_window()):
                s.app.command("stop_recording")
                event = s.finish(mark)
                checks.equal("paste reported as failed", event["event"], "paste_failed")
            s.nothing_pasted(checks, mark)
            checks.equal("clipboard untouched", clipboard_text(), "before")
            checks.equal("transcript is in the history", s.latest(1), "And then deploy it.")
            mark = s.app.events.mark()
            s.target.focus()
            s.app.command("paste_last")
            s.finish(mark)
            checks.equal("paste last works afterwards", s.target.text(), "And then deploy it.")
            checks.equal("clipboard restored", clipboard_text(), "before")

    def injected_paste_faults(self, checks: Checks) -> None:
        checks.mode = "simulated"
        with self.session() as s:
            for fault in ("clipboard_busy", "paste_unavailable"):
                s.fresh(clipboard="before")
                s.app.command("set_fault", fault=fault)
                mark = s.app.events.mark()
                event = s.dictate()
                checks.equal(f"{fault}: paste reported as failed", event["event"], "paste_failed")
                s.nothing_pasted(checks, mark, f"{fault}: nothing pasted")
                checks.equal(f"{fault}: clipboard", clipboard_text(), "before")
                s.app.command("set_fault", fault="")
            s.works(checks, "works again")


def faults(args: argparse.Namespace) -> dict:
    exe = stage(args.binary, with_ui=False)
    try:
        with Target() as target:
            suite = Faults(exe, Cloud(args.cloud_url, args.control_url), target)
            cases = {
                "network_outage.http_503": suite.network("http_503"),
                "network_outage.connection_reset": suite.network("connection_reset"),
                "network_outage.mid_stream_drop": suite.network("mid_stream_drop"),
                "mic_disconnect.unplugged": suite.microphone("mic_disconnect"),
                "mic_disconnect.stalled": suite.microphone("mic_stall"),
                "permission_change": suite.permission,
                "model_failure.corrupt": suite.corrupt_primary,
                "model_failure.corrupt_fallback": suite.corrupt_fallback,
                "model_failure.download": suite.corrupt_download,
                "clipboard_contention": suite.contended,
                "clipboard_contention.locked": suite.locked,
                "clipboard_contention.injected": suite.injected_paste_faults,
            }
            results = [run_case(name, body) for name, body in cases.items()]
    finally:
        remove(exe.parent)
    return report("faults", results=results)


# --------------------------------------------------------------------------------------------------
# bench
# --------------------------------------------------------------------------------------------------

def percentiles(values: list[float]) -> dict:
    ordered = sorted(values)

    def rank(share: float) -> float:
        return ordered[max(0, -(-len(ordered) * share // 1).__int__() - 1)]

    return {"median": round(statistics.median(ordered), 3), "p95": round(rank(0.95), 3),
            "p99": round(rank(0.99), 3), "samples": len(ordered)}


def slope(points: list[tuple[float, float]]) -> float:
    """Least-squares growth of y per x."""
    mean_x, mean_y = (statistics.fmean(column) for column in zip(*points))
    spread = sum((x - mean_x) ** 2 for x, _ in points)
    return sum((x - mean_x) * (y - mean_y) for x, y in points) / spread if spread else 0.0


@contextlib.contextmanager
def cloud_or_own(url: str | None):
    if url:
        yield Cloud(url)
        return
    sys.path.insert(0, str(REPO / "testing" / "cloud_mock"))
    from server import MockServer

    server = MockServer()
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        yield Cloud(server.base_url)
    finally:
        server.shutdown()


def measure_idle(app: App, settle: float, seconds: float) -> dict:
    """The app with no window open, after its startup work and update check are over."""
    time.sleep(settle)
    process = Process(app.process.pid)
    try:
        cpu, (_, _, switches), started = process.cpu_seconds(), process.threads(), time.perf_counter()
        memory = []
        while time.perf_counter() - started < seconds:
            time.sleep(1)
            memory.append(process.memory_mb())
        elapsed = time.perf_counter() - started
        threads, handles, later = process.threads()
        cpu = process.cpu_seconds() - cpu
    finally:
        process.close()
    return {
        "idle_rss_mb": round(statistics.median(m[0] for m in memory), 2),
        "idle_private_mb": round(statistics.median(m[1] for m in memory), 2),
        "idle_cpu_pct": round(cpu / elapsed * 100, 3),
        "idle_wakeups_per_sec": round((later - switches) / elapsed, 2),
        "idle_threads": threads,
        "idle_handles": handles,
    }


def bench(args: argparse.Namespace) -> dict:
    if kernel32.OpenMutexW(0x0010_0000, False, DEFAULT_MUTEX) and args.binary != DEFAULT_EXE:
        # Older builds share this mutex, so they would hand over to the running Yap and exit.
        raise RuntimeError("quit your own Yap first: older builds can't run next to it")
    exe = stage(args.binary, with_ui=False)
    config = {
        "has_completed_onboarding": True, "sound_effects_enabled": False,
        "mute_media_while_dictating": False, "smart_context_formatting": False,
    }

    def old_config(app: App) -> None:
        # %APPDATA%\Yap, for builds that don't know YAP_DATA_DIR.
        folder = app.data / "roaming" / "Yap"
        folder.mkdir(parents=True, exist_ok=True)
        (folder / "config.json").write_text(json.dumps(config), encoding="utf-8")

    whole: dict = {}
    unsupported: list[str] = []
    components: dict = {}
    try:
        startups = []
        for number in range(args.startups + 1):
            app = App(exe, None, config)
            old_config(app)
            try:
                elapsed = app.start()
                if number:  # The first start also reads the executable from disk.
                    startups.append(elapsed)
            finally:
                app.close()
        whole["cold_startup_ms"] = percentiles(startups)

        with cloud_or_own(args.cloud_url) as cloud, Target() as target:
            cloud.prepare()
            app = App(exe, cloud.url, config)
            old_config(app)
            with app:
                seams = app.has_seams()
                whole.update(measure_idle(app, settle=9, seconds=args.idle_seconds))
                if seams:
                    session = Session(app, target, cloud)
                    # A real pace, so the audio is already uploaded when the user lets go.
                    latencies = []
                    for number in range(args.iterations + 2):
                        session.fresh()
                        event = session.dictate("context_continuation.wav", hold=2.1)
                        if event["event"] != "paste_done":
                            raise RuntimeError(f"dictation {number}: {event}")
                        if number >= 2:
                            latencies.append(event["data"]["release_to_paste_ms"])
                    whole["release_to_paste_ms"] = percentiles(latencies)

                    before = len(app.history())
                    session.dictate("bench_10s.wav")
                    session.latest(before + 1)
                    clip = app.data / "history" / f"{app.history()[0][0]}.wav"
                    whole["recording_storage_bytes_per_10s"] = clip.stat().st_size

                    process, points = Process(app.process.pid), []
                    for cycle in range(args.leak_cycles + 20):
                        session.fresh()
                        session.dictate("context_continuation.wav", hold=0.05)
                        if cycle >= 20:  # Caches fill up first.
                            points.append((cycle, process.memory_mb()[0]))
                    process.close()
                    whole["leak_growth_mb_per_100_cycles"] = round(slope(points) * 100, 3)
        if seams:
            output = exe.parent / "components.json"
            subprocess.run([str(exe), "--bench-components", str(output)], check=True, timeout=300)
            measured = json.loads(output.read_text(encoding="utf-8"))
            components = {**measured["components"], "p95": measured["p95"]}
        else:
            unsupported = ["release_to_paste_ms", "recording_storage_bytes_per_10s",
                           "leak_growth_mb_per_100_cycles", "components"]
            whole.update({name: None for name in unsupported[:-1]})
    finally:
        remove(exe.parent)
    return report("bench", label=args.label, binary=str(args.binary), whole_app=whole, components=components,
                  unsupported=unsupported, binary_bytes=args.binary.stat().st_size)


# --------------------------------------------------------------------------------------------------
# soak
# --------------------------------------------------------------------------------------------------

def soak(args: argparse.Namespace) -> dict:
    defaults = {"smoke": (120, 20, 0), "extended": (3_000, 200, 0)}[args.profile]
    dictations, cycles, duration = (
        given if given is not None else default
        for given, default in zip((args.dictations, args.window_cycles, args.duration_secs), defaults)
    )
    with_ui = (PUBLISHED_UI / "YapUI.exe").is_file()
    exe = stage(args.binary, with_ui)
    result = report("soak", profile=args.profile, complete=False, dictations=0, window_cycles=0, crashes=0,
                    failed_dictations=0, failed_window_cycles=0, samples=[], failures=[],
                    window_ui="winui3" if with_ui else "win32",
                    planned={"dictations": dictations, "window_cycles": cycles, "duration_secs": duration})
    config = {"has_completed_onboarding": True, "mute_media_while_dictating": False}
    cloud = Cloud(args.cloud_url)
    started, latencies = time.monotonic(), []
    clips = {
        name: text
        for name, text in json.loads((FIXTURES / "scenarios.json").read_text(encoding="utf-8"))["fixtures"].items()
        if text and name != "bench_10s.wav"
    }

    def failure(kind: str, number: int, problem: object) -> None:
        result[kind] += 1
        if len(result["failures"]) < 50:
            result["failures"].append(f"{kind} {number}: {problem}")

    def sample(process: Process) -> None:
        rss, private = process.memory_mb()
        threads, handles, _ = process.threads()
        recent = latencies[-10:]
        result["samples"].append({
            "dictations": result["dictations"], "window_cycles": result["window_cycles"],
            "elapsed_s": round(time.monotonic() - started, 1), "rss_mb": round(rss, 2),
            "private_mb": round(private, 2), "handles": handles, "threads": threads,
            "release_to_paste_ms": round(statistics.median(recent), 3) if recent else None,
        })
        write_json(args.output, result)

    def window_cycle(app: App, number: int) -> None:
        mark = app.events.mark()
        tab = ("history", "models", "settings", "about")[number % 4]
        app.command("open_window", tab=tab)
        app.events.wait(mark, "window_opened", timeout=30)
        # The event only says that YapUI.exe connected, so look for a window as well.
        pids = [app.process.pid] if not with_ui else None
        wait_until(lambda: any(top_windows(pid) for pid in pids or children(app.process.pid)), 30, "a visible window")
        time.sleep(0.2)
        app.command("close_window")
        app.events.wait(mark, "window_closed", timeout=30)

    try:
        cloud.prepare()
        with Target() as target, App(exe, cloud.url, config) as app:
            session, process = Session(app, target, cloud), Process(app.process.pid)
            names = list(clips)
            opened = 0
            for number in range(1, dictations + 1):
                # A long run spreads the work over its duration, so idling is tested too.
                pause = started + duration * number / dictations - time.monotonic()
                if pause > 0:
                    time.sleep(pause)
                clip = names[number % len(names)]
                try:
                    session.fresh(clipboard=f"clipboard {number}")
                    event = session.dictate(clip, hold=0.05)
                    text = target.text()
                    if event["event"] != "paste_done" or text != clips[clip]:
                        failure("failed_dictations", number, f"{event['event']}, document {text!r}")
                    elif clipboard_text() != f"clipboard {number}":
                        failure("failed_dictations", number, f"clipboard {clipboard_text()!r}")
                    else:
                        latencies.append(event["data"]["release_to_paste_ms"])
                except (TimeoutError, RuntimeError, OSError) as error:
                    if not app.alive():
                        raise
                    failure("failed_dictations", number, error)
                    app.command("cancel")
                result["dictations"] = number
                while opened < cycles * number // dictations:
                    opened += 1
                    try:
                        window_cycle(app, opened)
                    except TimeoutError as error:
                        failure("failed_window_cycles", opened, error)
                    result["window_cycles"] = opened
                if number % 10 == 0 or number == dictations:
                    sample(process)
            history = len(app.history())
            if history != dictations - result["failed_dictations"]:
                result["failures"].append(f"{history} history entries after {dictations} dictations")
                result["error"] = "dictations are missing from the history"
            process.close()
            if app.quit() != 0:
                failure("crashes", dictations, "the app didn't quit cleanly")
        result["complete"] = True
    except Exception as error:
        failure("crashes", result["dictations"], f"{type(error).__name__}: {error}")
        result["error"] = f"stopped after {result['dictations']} dictations: {error}"
    finally:
        remove(exe.parent)
    if result["failed_window_cycles"]:
        result["error"] = f"{result['failed_window_cycles']} windows didn't open or close"
    if latencies:
        result["release_to_paste_ms"] = percentiles(latencies)
        half = len(latencies) // 2
        if half:
            result["latency_drift_ms"] = round(
                statistics.median(latencies[half:]) - statistics.median(latencies[:half]), 3)
    warm = [(s["dictations"], s["rss_mb"]) for s in result["samples"] if s["dictations"] >= dictations * 0.2]
    if len(warm) > 1:
        result["rss_growth_mb_per_1000_dictations"] = round(slope(warm) * 1000, 3)
    return result


# --------------------------------------------------------------------------------------------------
# ui
# --------------------------------------------------------------------------------------------------

def ui(args: argparse.Namespace) -> dict:
    """Builds and runs the UI Automation harness, which writes the report."""
    folder = scratch("harness")
    exe = None
    try:
        built = subprocess.run(["dotnet", "build", str(HARNESS), "-c", "Release", "-o", str(folder), "--nologo"],
                               capture_output=True, text=True, errors="replace")
        if built.returncode:
            raise RuntimeError(f"the harness didn't build:\n{built.stdout[-3000:]}")
        exe = stage(args.binary, with_ui=True)
        output = folder / "ui.json"
        code = subprocess.run([
            str(folder / "WinUiaHarness.exe"), "--yap", str(exe), "--cloud-url", args.cloud_url,
            "--control-url", args.control_url, "--audio", str(FIXTURES / "audio"), "--output", str(output),
        ], timeout=600).returncode
        if not output.is_file():
            raise RuntimeError(f"the harness exited with code {code} and wrote no report")
        written = json.loads(output.read_text(encoding="utf-8"))
    finally:
        if exe:
            remove(exe.parent)
        remove(folder)
    return {**report("ui"), **written, "mode": base_mode()}


# --------------------------------------------------------------------------------------------------

def main() -> int:
    if sys.argv[1:] == ["_target"]:
        return run_target()
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    suites = parser.add_subparsers(dest="suite", required=True)
    for name in ("replay", "bench", "soak", "faults", "ui"):
        suite = suites.add_parser(name)
        suite.add_argument("--output", type=Path, required=True)
        suite.add_argument("--binary", type=lambda p: Path(p).resolve(),
                           default=Path(os.environ.get("YAP_TEST_BINARY", DEFAULT_EXE)).resolve())
        suite.add_argument("--cloud-url", required=name != "bench")
        if name in ("replay", "faults", "ui"):
            suite.add_argument("--control-url", required=True)
        if name == "replay":
            suite.add_argument("--scenarios", type=Path, default=FIXTURES / "scenarios.json")
        if name == "bench":
            suite.add_argument("--iterations", type=int, default=20, help="dictations timed at a real pace")
            suite.add_argument("--startups", type=int, default=10)
            suite.add_argument("--idle-seconds", type=float, default=15)
            suite.add_argument("--leak-cycles", type=int, default=100)
            suite.add_argument("--label", default="head")
        if name == "soak":
            suite.add_argument("--profile", choices=("smoke", "extended"), default="smoke")
            suite.add_argument("--dictations", type=int)
            suite.add_argument("--window-cycles", type=int)
            suite.add_argument("--duration-secs", type=float)
    args = parser.parse_args()
    if os.name != "nt":
        parser.error("this runner drives the real Windows app, so it only runs on Windows")
    args.output = args.output.resolve()
    # A console with a legacy code page can't print every transcript.
    sys.stdout.reconfigure(errors="backslashreplace")

    try:
        result = {"replay": replay, "bench": bench, "soak": soak, "faults": faults, "ui": ui}[args.suite](args)
    except Exception as error:
        traceback.print_exc()
        result = report(args.suite, error=f"{type(error).__name__}: {error}", results=[])
    write_json(args.output, result)
    failed = result.get("error") or result.get("crashes") or result.get("failed_dictations") or any(
        entry["status"] != "passed" for entry in result.get("results", []))
    # The report says what went wrong. The exit code is only for people and shells.
    print(f"{args.suite}: {'FAILED' if failed else 'ok'}  {args.output}", flush=True)
    return 1 if failed and args.suite not in ("replay", "faults", "ui") else 0


if __name__ == "__main__":
    sys.exit(main())
