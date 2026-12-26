#!/usr/bin/env python3
"""Runs Yap's test suites against the real macOS app.

    macos_runner.py replay --scenarios <path> --cloud-url <url> --control-url <url> --output <json>
    macos_runner.py bench  --output <json> [--iterations N] [--binary <path>] [--label <label>] [--cloud-url <url>]
    macos_runner.py soak   --profile smoke|extended [--dictations N] [--window-cycles N]
                           [--duration-secs S] --cloud-url <url> --output <json>
    macos_runner.py faults --cloud-url <url> --control-url <url> --output <json>
    macos_runner.py ui     --cloud-url <url> --control-url <url> --output <json> [--require-live-ax]

Every suite takes --binary (default: .build/release/yap, built if missing). The exit code says whether
the run finished; pass or fail is in the report (testing/gate/report.py describes the format).

Safe on a Mac in use. One Yap runs at a time, even across several of these scripts, and none outlives
its script. It shows no menu bar or Dock icon and no visible window, never takes focus, and has its own
data directory, home, pasteboard and scripted audio. macOS denies it the real ones.

YAP_TEST_ACTIVATE_UI=1 lifts that, for a Mac set aside for tests such as a CI runner. Only then do these
run: `ui` through live Accessibility and XCUITest, and launches of Yap builds too old to be invisible.

What is real here: the app, its windows, recorder buffer, speech protocol, cleanup, pasteboard
exchange, History and AAC files. What isn't: the microphone (a WAV file) and, outside `ui` with the
Accessibility permission, the Cmd+V keystroke and the cursor context.
"""
from __future__ import annotations

import argparse
import atexit
import contextlib
import ctypes
import fcntl
import hashlib
import json
import os
import platform
import plistlib
import shutil
import signal
import socket
import statistics
import struct
import subprocess
import sys
import tempfile
import time
import traceback
import urllib.request
import wave
from pathlib import Path
from typing import Callable, Iterator

ROOT = Path(__file__).resolve().parent.parent.parent
TESTING = ROOT / "testing"
AUDIO = TESTING / "fixtures" / "audio"
DRIVER_SOURCE = TESTING / "ui" / "macos" / "MacUIDriver.swift"
TOOLS = ROOT / "build" / "test-tools"
REAL_HOME = Path.home()
SPEECH_PATH = "/s3web/prod/streaming/channel"

# Set only on a Mac nobody is using: lets tests show windows and take focus.
ACTIVATE_UI = os.environ.get("YAP_TEST_ACTIVATE_UI") == "1"

HEADLESS = "headless_ci_native"
SIMULATED = "simulated"

# Keys no Mac keyboard has, so nothing typed at this Mac reaches the test instance.
KEYS = {"hold": 105, "hands_free": 107, "changed_hands_free": 106, "paste_last": 113, "escape": 53}

# scenarios.json uses crates/yap-core's names.
CONFIG_NAMES = {
    "transcription_model": "transcriptionModel",
    "cleanup_enabled": "cleanupEnabled",
    "smart_context_formatting": "smartContextFormatting",
    "offline_fallback_enabled": "offlineFallbackEnabled",
    "fallback_model": "fallbackModel",
    "sound_effects_enabled": "soundEffectsEnabled",
    "mute_media_while_dictating": "muteMediaWhileDictating",
    "confirm_delete": "confirmDelete",
}
LOCAL_MODEL = "cohere-transcribe-2-nano"
LOCAL_MODEL_FILES = (
    "cohere-transcribe-2.0-nano/q8/cohere_encoder_v3.mlmodelc",
    "cohere-transcribe-2.0-nano/q8/cohere_decoder_cache_external_v5_int8.mlmodelc",
    "cohere-transcribe-2.0-nano/q8/cohere_cross_kv.mlmodelc",
    "cohere-transcribe-2.0-nano/q8/vocab.json",
)


class RunError(Exception):
    """The suite can't run at all, as opposed to a check that failed."""


# Processes. Everything a suite starts goes through here, so that nothing can be left running.

CHILDREN: list[subprocess.Popen] = []
YAP: list[subprocess.Popen] = []


def spawn(command: list[str], **options: object) -> subprocess.Popen:
    process = subprocess.Popen(command, **options)
    CHILDREN.append(process)
    return process


def spawn_yap(command: list[str], **options: object) -> subprocess.Popen:
    """Starts Yap, refusing if one is already running."""
    if any(process.poll() is None for process in YAP):
        raise RunError("a test instance of Yap is already running")
    YAP[:] = [spawn(command, **options)]
    return YAP[0]


def end(process: subprocess.Popen) -> None:
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    if process in CHILDREN:
        CHILDREN.remove(process)


@atexit.register
def end_all() -> None:
    for process in list(CHILDREN):
        end(process)


def only_run() -> object:
    """Waits for any other run of this script on this Mac. The lock goes when the returned file closes."""
    lock = open("/tmp/yap-macos-runner.lock", "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print("waiting for another test run on this Mac to finish", file=sys.stderr, flush=True)
        fcntl.flock(lock, fcntl.LOCK_EX)
    return lock


# Process measurements, from libproc. No root needed for one's own processes.


class RUsage(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [
        (name, ctypes.c_uint64)
        for name in (
            "user_time", "system_time", "pkg_idle_wkups", "interrupt_wkups", "pageins", "wired_size",
            "resident_size", "phys_footprint", "start_abstime", "exit_abstime",
        )
    ]  # fmt: skip


class TaskInfo(ctypes.Structure):
    _fields_ = [
        (name, ctypes.c_uint64)
        for name in ("virtual", "resident", "user", "system", "threads_user", "threads_system")
    ] + [
        (name, ctypes.c_int32)
        for name in (
            "policy", "faults", "pageins", "cow_faults", "messages_sent", "messages_received",
            "syscalls_mach", "syscalls_unix", "csw", "threadnum", "numrunning", "priority",
        )
    ]  # fmt: skip


class Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


def libproc() -> ctypes.CDLL:
    return ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True)


def usage(pid: int) -> dict:
    lib, rusage, task = libproc(), RUsage(), TaskInfo()
    if lib.proc_pid_rusage(pid, 0, ctypes.byref(rusage)) != 0:
        raise RunError(f"Yap (pid {pid}) is gone")
    if lib.proc_pidinfo(pid, 4, ctypes.c_uint64(0), ctypes.byref(task), ctypes.sizeof(task)) <= 0:
        raise RunError(f"Yap (pid {pid}) is gone")
    descriptors = (ctypes.c_uint8 * (8 * 4096))()
    listed = lib.proc_pidinfo(pid, 1, ctypes.c_uint64(0), descriptors, ctypes.sizeof(descriptors))
    # CPU time is in Mach ticks, which are not nanoseconds on Apple silicon.
    timebase = Timebase()
    ctypes.CDLL("/usr/lib/libSystem.dylib").mach_timebase_info(ctypes.byref(timebase))
    ticks = rusage.user_time + rusage.system_time
    return {
        "at": time.monotonic(),
        "cpu_s": ticks * timebase.numer / timebase.denom / 1e9,
        "wakeups": rusage.pkg_idle_wkups + rusage.interrupt_wkups,
        "context_switches": task.csw,
        "rss_mb": rusage.resident_size / 1048576,
        "footprint_mb": rusage.phys_footprint / 1048576,
        "threads": task.threadnum,
        "fds": max(0, listed) // 8,
    }


def summary(samples: list[float]) -> dict | None:
    if not samples:
        return None
    ordered = sorted(samples)

    def percentile(p: float) -> float:
        rank = max(1, -(-len(ordered) * p // 100))
        return round(ordered[int(rank) - 1], 2)

    return {
        "median": round(statistics.median(ordered), 2),
        "p95": percentile(95),
        "p99": percentile(99),
        "min": round(ordered[0], 2),
        "max": round(ordered[-1], 2),
        "samples": len(ordered),
    }


def slope(xs: list[float], ys: list[float]) -> float:
    """Least squares, so that one odd sample at either end matters less than in first-to-last."""
    mx, my = statistics.fmean(xs), statistics.fmean(ys)
    spread = sum((x - mx) ** 2 for x in xs)
    return sum((x - mx) * (y - my) for x, y in zip(xs, ys)) / spread if spread else 0.0


# Tools


def built_binary(given: Path | None) -> Path:
    if given:
        if not given.exists():
            raise RunError(f"{given} does not exist")
        return given.absolute()
    binary = ROOT / ".build" / "release" / "yap"
    sources = [ROOT / "Package.swift", *(ROOT / "Sources").rglob("*.swift"), *(ROOT / "Tests").rglob("*.swift")]
    if not binary.exists() or binary.stat().st_mtime < max(path.stat().st_mtime for path in sources):
        subprocess.run(["swift", "build", "-c", "release"], cwd=ROOT, check=True, stdout=sys.stderr)
        os.utime(binary)  # An unchanged product keeps its old date.
    return binary


def staged(binary: Path) -> Path:
    """A copy to run outside any app bundle, deleted when this script exits.

    Inside a bundle, a Yap from before YAP_DATA_DIR finds the user's own Yap by bundle identifier, opens
    its window and quits instead of starting.
    """
    folder = Path(tempfile.mkdtemp(prefix="yapbin-", dir="/tmp")).resolve()
    copy = folder / "yap"

    @atexit.register
    def remove() -> None:
        # Only this run's own copy can match. Nothing should, after end_all.
        subprocess.run(["pkill", "-KILL", "-f", f"^{copy}"], capture_output=True)
        shutil.rmtree(folder, ignore_errors=True)

    shutil.copy2(binary, copy)
    for resources in (binary.parent, binary.parent.parent / "Resources"):
        if (resources / "yap_Yap.bundle").exists():
            shutil.copytree(resources / "yap_Yap.bundle", folder / "yap_Yap.bundle")
            break
    # The original signature covers the bundle it was in.
    subprocess.run(["codesign", "--force", "--sign", "-", str(copy)], check=True, capture_output=True)
    return copy


def driver() -> Path:
    """MacUIDriver, compiled when its source changes."""
    digest = hashlib.sha256(DRIVER_SOURCE.read_bytes()).hexdigest()[:16]
    binary = TOOLS / f"MacUIDriver-{digest}"
    if not binary.exists():
        TOOLS.mkdir(parents=True, exist_ok=True)
        partial = TOOLS / f"MacUIDriver-{os.getpid()}.part"
        compiler = ["swiftc", "-O", "-swift-version", "5", "-parse-as-library", str(DRIVER_SOURCE)]
        done = subprocess.run([*compiler, "-o", str(partial)], capture_output=True, text=True)
        if done.returncode:
            raise RunError(f"MacUIDriver didn't compile:\n{done.stderr[-3000:]}")
        partial.replace(binary)
    return binary


def host() -> dict:
    return json.loads(subprocess.run([str(driver()), "probe"], capture_output=True, text=True, check=True).stdout)


def environment(info: dict) -> dict:
    def sysctl(name: str) -> str:
        return subprocess.run(["sysctl", "-n", name], capture_output=True, text=True).stdout.strip()

    return {
        "os": f"macOS {platform.mac_ver()[0]}",
        "cpu": sysctl("machdep.cpu.brand_string"),
        "memory_gb": round(int(sysctl("hw.memsize") or 0) / 2**30),
        "arch": platform.machine(),
        "display": f"{info['screens']} screens" if info["window_server"] else "no window server",
        "audio": "injected WAV fixture",
        "session": "ssh" if os.environ.get("SSH_CONNECTION") else "ci" if os.environ.get("CI") else "local",
        "ax_trusted": info["ax_trusted"],
        "microphone_authorized": info["microphone_authorized"],
    }


def work_dir() -> Path:
    # Under /tmp because a Unix socket path can't exceed 103 bytes.
    return Path(tempfile.mkdtemp(prefix="yaptest-", dir="/tmp")).resolve()


def sandboxed(command: list[str], offline: bool = False) -> list[str]:
    """Has macOS itself refuse access to the real Yap's data, whatever the binary tries.

    `offline` also blocks every connection that isn't to this Mac.
    """
    tool = shutil.which("sandbox-exec")
    if not tool:
        return command
    real = [
        f'(subpath "{REAL_HOME}/Library/Application Support/Yap")',
        f'(literal "{REAL_HOME}/Library/Preferences/io.github.mohiwalla.yap.plist")',
    ]
    rules = ["(version 1)", "(allow default)", f"(deny file-read* file-write* {' '.join(real)})"]
    if offline:
        rules += ["(deny network-outbound (remote ip))", '(allow network-outbound (remote ip "localhost:*"))']
    return [tool, "-p", "".join(rules), *command]


def isolated_environment(work: Path) -> dict:
    """Moves everything Foundation calls home. Builds without YAP_DATA_DIR depend on this."""
    home = work / "home"
    (home / "Library" / "Preferences").mkdir(parents=True, exist_ok=True)
    keep = {key: value for key, value in os.environ.items() if not key.startswith("YAP_")}
    return {
        **keep,
        "HOME": str(home),
        "CFFIXED_USER_HOME": str(home),
        "YAP_DATA_DIR": str(work / "data"),
        "YAP_TEST_HEADLESS": "1",
        "YAP_TEST_ACTIVATE_UI": "1" if ACTIVATE_UI else "0",
        # Discards the startup update check unless a mock server is given.
        "YAP_UPDATE_API_URL": "http://127.0.0.1:9/releases/latest",
    }


def app_config(changes: dict | None = None) -> dict:
    """config.json for macOS from scenarios.json's names."""
    config = {
        "pushToTalk": {"keyCode": KEYS["hold"], "modifiers": 0, "isModifierOnly": False},
        "handsFree": {"keyCode": KEYS["hands_free"], "modifiers": 0, "isModifierOnly": False},
        "pasteLast": {"keyCode": KEYS["paste_last"], "modifiers": 3, "isModifierOnly": False},
        "muteMediaWhileDictating": False,
        "offlineFallbackEnabled": False,
        "smartContextFormatting": False,
    }
    for name, value in (changes or {}).items():
        if name == "has_completed_onboarding":
            continue
        if name == "transcription_model" and value != "cloud":
            value = LOCAL_MODEL
        if name == "fallback_model":
            value = value or "apple-speech"
        config[CONFIG_NAMES[name]] = value
    return config


def prepare_data(work: Path, config: dict, onboarded: bool = True) -> Path:
    data = work / "data"
    data.mkdir(parents=True, exist_ok=True)
    (data / "config.json").write_text(json.dumps(config))
    if onboarded:
        (data / "defaults.plist").write_bytes(plistlib.dumps({"yap.hasCompletedOnboarding": True}))
    return data


class Cloud:
    """The mock server's control API."""

    def __init__(self, cloud_url: str, control_url: str | None = None) -> None:
        def base(url: str) -> str:
            return url.replace(SPEECH_PATH, "").replace("/__control", "").rstrip("/")

        self.url = base(cloud_url)
        self.control = base(control_url or cloud_url) + "/__control/"

    def _send(self, action: str, body: dict | None = None) -> dict:
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.control + action, data=data)
        with urllib.request.urlopen(request, timeout=10) as response:
            return json.loads(response.read())

    def configure(self, **settings: object) -> None:
        self._send("configure", settings)

    def reset(self) -> None:
        self._send("reset", {})

    def stats(self) -> dict:
        return self._send("stats")


class Target:
    """Another process with an NSTextView on Yap's private pasteboard. See MacUIDriver.swift."""

    def __init__(self, control_dir: Path) -> None:
        self.pasteboard = f"yap.test.{control_dir.parent.name}"
        self.path = control_dir / "paste-target.sock"
        self.process = spawn(
            [str(driver()), "target", "--socket", str(self.path), "--pasteboard", self.pasteboard],
            stdout=subprocess.PIPE, text=True,
        )  # fmt: skip
        if self.process.stdout.readline().strip() != "ready":
            raise RunError("the paste target didn't start")

    def _ask(self, op: str, **request: object) -> dict:
        with socket.socket(socket.AF_UNIX) as connection:
            connection.settimeout(10)
            connection.connect(str(self.path))
            connection.sendall(json.dumps({"op": op, **request}).encode() + b"\n")
            reply = json.loads(connection.makefile().readline())
        if "error" in reply:
            raise RunError(f"paste target: {op}: {reply['error']}")
        return reply

    def reset(self, before: str = "", after: str = "") -> None:
        self._ask("reset", before=before, after=after)

    @property
    def pastes(self) -> list[str]:
        return self._ask("get")["pastes"]

    @property
    def document(self) -> str:
        return self._ask("get")["document"]

    def set_clipboard(self, text: str, rich: bool = False) -> None:
        self._ask("set_clipboard", text=text, rich=rich)

    def clipboard(self) -> dict:
        return self._ask("clipboard")

    def contend(self, mode: str) -> None:
        self._ask("contend", mode=mode)

    def close(self) -> None:
        end(self.process)


class Yap:
    """One running instance, with a paste target."""

    def __init__(self, binary: Path, work: Path, cloud: Cloud, offline: bool = False) -> None:
        self.work, self.data = work, work / "data"
        self.events_path = work / "events.jsonl"
        self.log = work / "yap.log"
        control = work / "ctl"
        control.mkdir(exist_ok=True)
        self.control_path = control / "control.sock"
        self.target = Target(control)
        variables = {
            **isolated_environment(work),
            "YAP_TEST_CONTROL_DIR": str(control),
            "YAP_TEST_EVENT_LOG": str(self.events_path),
            "YAP_TEST_PASTEBOARD": self.target.pasteboard,
            "YAP_TEST_AUDIO_WAV": str(AUDIO / "context_continuation.wav"),
            "YAP_SPEECH_ENDPOINT": cloud.url + SPEECH_PATH,
            "YAP_UPDATE_API_URL": cloud.url + "/releases/latest",
        }
        self._read_to = self.events_path.stat().st_size if self.events_path.exists() else 0
        self._pending: list[dict] = []
        try:
            with self.log.open("a") as log:
                self.process = spawn_yap(sandboxed([str(binary)], offline), env=variables, stdout=log, stderr=log)
        except RunError:
            self.target.close()
            raise
        try:
            self.ready = self.wait("app_ready", timeout=20)
        except RunError:
            self.close()
            raise

    @property
    def pid(self) -> int:
        return self.process.pid  # sandbox-exec replaces itself with Yap.

    def alive(self) -> bool:
        return self.process.poll() is None

    def send(self, cmd: str, **arguments: object) -> dict:
        reply = self.try_send(cmd, **arguments)
        if not reply.get("ok"):
            raise RunError(f"{cmd}: {reply.get('error')} (state: {reply.get('state')})")
        return reply

    def try_send(self, cmd: str, **arguments: object) -> dict:
        try:
            with socket.socket(socket.AF_UNIX) as connection:
                connection.settimeout(60)
                connection.connect(str(self.control_path))
                connection.sendall(json.dumps({"cmd": cmd, **arguments}).encode() + b"\n")
                return json.loads(connection.makefile().readline())
        except (OSError, ValueError) as error:
            raise RunError(f"{cmd}: {self.why_gone() or error}") from error

    def why_gone(self) -> str | None:
        code = self.process.poll()
        return None if code is None else f"Yap exited with {code}: {self.log.read_text()[-400:]}"

    def _poll_events(self) -> None:
        if not self.events_path.exists():
            return
        with self.events_path.open("rb") as file:
            file.seek(self._read_to)
            data = file.read()
        whole = data.rfind(b"\n") + 1
        self._read_to += whole
        self._pending += [json.loads(line) for line in data[:whole].splitlines()]

    def drain(self) -> list[dict]:
        """Events nobody waited for, oldest first."""
        self._poll_events()
        events, self._pending = self._pending, []
        return events

    def wait(self, *names: str, timeout: float = 15) -> dict:
        """The next of these events, as its data plus `event`. Earlier events are dropped."""
        end = time.monotonic() + timeout
        while True:
            self._poll_events()
            while self._pending:
                event = self._pending.pop(0)
                if event["event"] in names:
                    return {**event["data"], "event": event["event"], "mono_ms": event["mono_ms"]}
            if self.why_gone():
                raise RunError(self.why_gone())
            if time.monotonic() > end:
                raise RunError(f"no {' or '.join(names)} within {timeout:.0f} s")
            time.sleep(0.003)

    def shown(self, *names: str, timeout: float = 5) -> str:
        """The first of these controls to appear in the open window.

        SwiftUI names a button through its accessibility label and leaves the title empty. AppKit does both.
        """
        end = time.monotonic() + timeout
        while True:
            nodes = self.send("inspect_window")["nodes"]
            present = {node.get(key) for node in nodes for key in ("title", "label")}
            for name in names:
                if name in present:
                    return name
            if time.monotonic() > end:
                raise RunError(f"no {' or '.join(names)} in the window within {timeout:.0f} s")
            time.sleep(0.02)

    def record(self, clip: str, mode: str = "hold") -> None:
        self.drain()
        self.send("start_recording", mode=mode, wav=str(AUDIO / clip))
        self.send("stop_recording")

    def outcome(self, timeout: float = 30) -> dict:
        """How the dictation ended: `paste_done`, `transcribe_failed` or `record_failed`."""
        return self.wait("paste_done", "transcribe_failed", "record_failed", timeout=timeout)

    def dictate(self, clip: str, timeout: float = 30) -> dict:
        self.record(clip)
        return self.outcome(timeout)

    def history(self) -> list[dict]:
        return self.send("history")["entries"]

    def history_after(self, count: int) -> list[dict]:
        """History once it has `count` entries. Saving finishes in the background."""
        end = time.monotonic() + 5
        while True:
            entries = self.history()
            if len(entries) >= count or time.monotonic() > end:
                return entries
            time.sleep(0.02)

    def quit(self) -> int:
        self.send("quit")
        code = self.process.wait(10)
        self.target.close()
        return code

    def close(self) -> None:
        end(self.process)
        self.target.close()


# Results


class Checks:
    """The checks of one result."""

    def __init__(self) -> None:
        self.items: list[dict] = []
        self.notes: list[str] = []
        self.mode = HEADLESS

    def ok(self, name: str, passed: object, detail: object = "") -> None:
        self.items.append({"name": name, "status": "passed" if passed else "failed", "detail": str(detail)})

    def equal(self, name: str, actual: object, expected: object) -> None:
        same = actual == expected
        self.ok(name, same, repr(actual) if same else f"got {actual!r}, expected {expected!r}")

    def note(self, text: str) -> None:
        self.notes.append(text)


def result(name: str, body: Callable[[Checks], None]) -> dict:
    checks = Checks()
    started = time.monotonic()
    try:
        body(checks)
    except Exception as error:  # One broken scenario mustn't hide the others.
        if not isinstance(error, RunError):
            traceback.print_exc()
        checks.ok("ran to the end", False, f"{type(error).__name__}: {error}")
    failed = [check for check in checks.items if check["status"] != "passed"]
    if not checks.items:
        checks.ok("checked something", False, "no checks ran")
        failed = checks.items
    detail = "; ".join(checks.notes) or f"{len(checks.items)} checks"
    entry = {
        "id": name,
        "status": "failed" if failed else "passed",
        "mode": checks.mode,
        "detail": detail,
        "checks": checks.items,
        "elapsed_s": round(time.monotonic() - started, 2),
    }
    print(f"  {entry['status']:7} {name} ({entry['elapsed_s']} s)", flush=True)
    for check in failed:
        print(f"          - {check['name']}: {check['detail']}", flush=True)
    return entry


class Suite:
    def __init__(self, args: argparse.Namespace) -> None:
        self.built = built_binary(args.binary)
        self.binary = staged(self.built)
        if b"YAP_TEST_CONTROL_DIR" not in self.binary.read_bytes():
            raise RunError(f"{self.built} has no test seams, so only `bench` can use it")
        self.cloud = Cloud(args.cloud_url, getattr(args, "control_url", None))
        self.info = host()
        self.report = {
            "platform": "macos",
            "suite": args.suite,
            "mode": HEADLESS,
            "audio_mode": "injected_wav_fixture",
            "paste_mode": "simulated_cmd_v",
            "pasteboard": "private named pasteboard, read by an NSTextView in another process",
            "environment": environment(self.info),
        }

    @contextlib.contextmanager
    def app(
        self, config: dict | None = None, *, offline: bool = False, onboarded: bool = True,
        setup: Callable[[Path], None] | None = None,
    ) -> Iterator[Yap]:  # fmt: skip
        """A new instance with new data, gone afterwards."""
        self.cloud.reset()
        work = work_dir()
        yap = None
        try:
            data = prepare_data(work, app_config(config), onboarded)
            if setup:
                setup(data)
            yap = Yap(self.binary, work, self.cloud, offline)
            yield yap
            if not yap.alive() and yap.process.returncode != 0:
                raise RunError(yap.why_gone())
        finally:
            if yap:
                yap.close()
            shutil.rmtree(work, ignore_errors=True)


def pcm_digest(clip: str) -> str:
    with wave.open(str(AUDIO / clip)) as wav:
        return hashlib.sha256(wav.readframes(wav.getnframes())).hexdigest()


def install_cleanup_model(suite: Suite) -> Path | None:
    """The cleanup model, downloaded once through Yap's own installer and kept in build/."""
    if os.environ.get("YAP_TEST_CLEANUP_DIR"):
        return Path(os.environ["YAP_TEST_CLEANUP_DIR"])
    cached = TOOLS / "cleanup-v3"
    if not cached.exists():
        with suite.app() as yap:
            reply = yap.try_send("install_cleanup")
            if not reply.get("ok"):
                print(f"  cleanup model unavailable: {reply.get('error')}", flush=True)
                return None
            partial = TOOLS / f"cleanup-{os.getpid()}.part"
            shutil.copytree(yap.data / "models" / "cleanup-v3", partial)
            partial.rename(cached)
    return cached


def corrupt_local_model(data: Path) -> None:
    """Every file Yap looks for, none of them a model."""
    for name in LOCAL_MODEL_FILES:
        path = data / "models" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if path.suffix == ".mlmodelc":
            path.mkdir()
            path = path / "coremldata.bin"
        path.write_bytes(b"not a model")


# Replay


class Replay(Suite):
    def __init__(self, args: argparse.Namespace) -> None:
        super().__init__(args)
        self.spec = json.loads(args.scenarios.read_text(encoding="utf-8"))
        self.texts = self.spec["fixtures"]

    def run(self) -> dict:
        self.report["results"] = []
        for scenario in self.spec["scenarios"]:
            body = getattr(self, scenario["id"], None)

            def run(checks: Checks, scenario: dict = scenario, body: object = body) -> None:
                if body is None:
                    raise RunError("macos_runner.py doesn't implement this scenario")
                body(checks, scenario, {**self.spec["defaults"]["config"], **scenario.get("config", {})})

            self.report["results"].append(result(scenario["id"], run))
        return self.report

    def dictate_cloud_cleanup_off(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect, clip = scenario["expect"], scenario["audio"]
        with self.app(config) as yap:
            yap.target.set_clipboard(scenario["setup"]["clipboard"])
            done = yap.dictate(clip)
            checks.equal("event", done["event"], "paste_done")
            checks.equal("pasted", yap.target.pastes, [expect["pasted"]])
            entries = yap.history_after(1)
            checks.equal("history_added", len(entries), expect["history_added"])
            checks.equal("history_latest", entries[0]["text"], expect["history_latest"])
            checks.equal("clipboard_after", yap.target.clipboard()["text"], expect["clipboard_after"])
            stats = self.cloud.stats()
            checks.ok("min_speech_requests", stats["speech_requests"] >= expect["min_speech_requests"], stats["speech_requests"])
            checks.equal("uploaded_audio_intact", stats["last_session"]["sha256"], pcm_digest(clip))
            checks.equal("protocol_errors", stats["protocol_errors"], [])

    def dictate_cloud_cleanup_on(self, checks: Checks, scenario: dict, config: dict) -> None:
        model = install_cleanup_model(self)
        cases = json.loads((TESTING / "fixtures" / "cleanup_cases.json").read_text(encoding="utf-8"))["cases"]

        def install(data: Path) -> None:
            if model:
                shutil.copytree(model, data / "models" / "cleanup-v3")

        with self.app(config, setup=install) as yap:
            if not model:
                self.without_cleanup_model(checks, scenario, yap)
                return
            for count, dictation in enumerate(scenario["dictations"], 1):
                clip, expect = dictation["audio"], dictation["expect"]
                yap.target.reset()
                yap.dictate(clip)
                pasted = (yap.target.pastes or [None])[-1]
                if "pasted" in expect:
                    checks.equal(f"{clip}: pasted", pasted, expect["pasted"])
                for kept in expect.get("pasted_keeps", []):
                    checks.ok(f"{clip}: keeps {kept!r}", kept in (pasted or ""), pasted)
                latest = yap.history_after(count)[0]["text"]
                checks.equal(f"{clip}: history_matches_cleaned_text", latest, pasted)
            for case in cases:
                self.cloud.configure(transcript=case["input"])
                yap.target.reset()
                yap.dictate("context_continuation.wav")
                pasted = (yap.target.pastes or [""])[-1]
                if "expected" in case:
                    checks.equal(f"cleanup_cases.{case['id']}", pasted, case["expected"])
                for kept in case.get("keeps", []):
                    checks.ok(f"cleanup_cases.{case['id']} keeps {kept!r}", kept in pasted, pasted)
            checks.note(f"live Core ML cleanup, {len(cases)} shared cases through the app")

    def without_cleanup_model(self, checks: Checks, scenario: dict, yap: Yap) -> None:
        checks.mode = SIMULATED
        checks.note("no cleanup model could be downloaded: raw paste is live, corrections ran in YapTests only")
        for dictation in scenario["dictations"]:
            yap.target.reset()
            yap.dictate(dictation["audio"])
            checks.equal(f"{dictation['audio']}: raw", yap.target.pastes, [self.texts[dictation["audio"]]])
        done = subprocess.run([str(self.built.with_name("YapTests"))], capture_output=True, text=True)
        checks.ok("core cleanup tests", done.returncode == 0, done.stdout.strip().splitlines()[-1:])

    def smart_context_paste(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect, before = scenario["expect"], scenario["setup"]["text_before_cursor"]
        with self.app(config) as yap:
            yap.target.reset(before=before)
            yap.send("set_context", before=before, after="")
            done = yap.dictate(scenario["audio"])
            checks.equal("pasted", yap.target.pastes, [expect["pasted"]])
            checks.equal("document", yap.target.document, expect["document"])
            checks.equal("history_latest", yap.history_after(1)[0]["text"], expect["history_latest"])
            checks.equal("context source is labeled", done["smart_context"], "simulated_context")
            checks.note("cursor context supplied by the runner; the ui suite reads it live on a Mac set aside for tests")

    def clipboard_preservation(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect = scenario["expect"]
        with self.app(config) as yap:
            yap.target.set_clipboard(scenario["setup"]["clipboard"], rich=True)
            before = yap.target.clipboard()
            yap.dictate(scenario["audio"])
            checks.equal("pasted", yap.target.pastes, [expect["pasted"]])
            after = yap.target.clipboard()
            checks.equal("clipboard_after", after["text"], expect["clipboard_after"])
            kinds = sorted(kind for item in before["items"] for kind in item)
            checks.ok("every type is byte for byte the same", after["items"] == before["items"] and len(kinds) >= 3, kinds)

    def paste_last_and_copy_last(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect = scenario["expect"]
        with self.app(config) as yap:
            yap.target.set_clipboard(scenario["setup"]["clipboard"])
            yap.dictate(scenario["audio"])
            yap.history_after(1)
            yap.target.reset()
            yap.drain()
            yap.send("paste_last")
            yap.wait("paste_done")
            checks.equal("pasted_again", yap.target.pastes, [expect["pasted_again"]])
            checks.equal("clipboard_after_paste_last", yap.target.clipboard()["text"], expect["clipboard_after_paste_last"])
            yap.send("copy_last")
            checks.equal("clipboard_after_copy_last", yap.target.clipboard()["text"], expect["clipboard_after_copy_last"])
            checks.equal("history_added", len(yap.history()), expect["history_added"])

    def cancel_and_retry(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect = scenario["expect"]
        with self.app(config) as yap:
            self.cloud.configure(**scenario["cloud"])
            yap.record(scenario["audio"])
            yap.wait("transcribe_start")
            time.sleep(0.3)  # Let the request reach the server.
            reply = yap.send("cancel")
            checks.equal("state", reply["state"], "failed_cancelled")
            checks.equal("cancelled while transcribing", yap.wait("cancelled")["stage"], "transcribing")
            checks.equal("pasted_before_retry", yap.target.pastes, [])
            checks.equal("history_added_before_retry", len(yap.history()), expect["history_added_before_retry"])
            checks.equal("audio_retained", yap.send("status")["retry_available"], expect["audio_retained"])
            self.cloud.configure(mode="ok")
            yap.send("retry")
            checks.equal("retry", yap.outcome()["event"], "paste_done")
            entries = yap.history_after(1)
            checks.equal("history_latest", entries[0]["text"], expect["history_latest"])
            checks.equal("retried audio intact", self.cloud.stats()["last_session"]["sha256"], pcm_digest(scenario["audio"]))

            yap.drain()
            yap.send("start_recording", mode="hold", wav=str(AUDIO / scenario["audio"]))
            yap.send("cancel")
            checks.equal("cancelled while recording", yap.wait("cancelled")["stage"], "recording")
            time.sleep(0.7)  # Longer than a paste takes, to catch a late one.
            checks.equal("pasted once in all", yap.target.pastes, [expect["history_latest"]])
            checks.equal("history_added", len(yap.history()), expect["history_added"])

    def silence_handling(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect = scenario["expect"]
        volume = system_volume()
        # Muting would silence whoever is using this Mac, so only CI machines try it.
        mutes = bool(os.environ.get("CI")) and "output muted:false" in volume
        with self.app({**config, "mute_media_while_dictating": mutes}) as yap:
            yap.target.set_clipboard(scenario["setup"]["clipboard"])
            yap.drain()
            yap.send("start_recording", mode="hold", wav=str(AUDIO / scenario["audio"]))
            if mutes:
                time.sleep(0.2)
                checks.ok("media muted while recording", system_volume() != volume, system_volume())
            yap.send("stop_recording")
            ended = yap.outcome()
            checks.equal("outcome", (ended["event"], ended.get("reason")), ("transcribe_failed", "no_speech"))
            checks.equal("pasted", yap.target.pastes, [])
            checks.equal("history_added", len(yap.history()), expect["history_added"])
            checks.equal("clipboard_after", yap.target.clipboard()["text"], expect["clipboard_after"])
            checks.equal("media_restored", system_volume(), volume)
            if not mutes:
                checks.note("muting stays off outside CI, so media_restored only shows that Yap left the volume alone")
            checks.equal("ready_for_next_dictation", yap.dictate("context_continuation.wav")["event"], "paste_done")

    def shortcuts_hold_handsfree_lockin(self, checks: Checks, scenario: dict, config: dict) -> None:
        checks.mode = SIMULATED
        checks.note("key events fed to the running app's shortcut engine; the ui suite uses real ones on a Mac set aside for tests")

        with self.app(config) as yap:

            def key(kind: str, name: str) -> dict:
                return yap.send("key", kind=kind, key_code=KEYS[name])

            def tap(name: str) -> dict:
                key("down", name)
                return key("up", name)

            actions = {
                "press_hold": lambda: key("down", "hold"),
                "release_hold": lambda: key("up", "hold"),
                "tap_hands_free": lambda: tap("hands_free"),
                "escape": lambda: tap("escape"),
                "still_recording": lambda: yap.send("status"),
            }
            saved = 0
            for case in scenario["cases"]:
                name, expect = case["id"], case["expect"]
                yap.target.reset()
                yap.drain()
                for step in case["steps"]:
                    state = actions[step]()["state"]
                    if step == "still_recording":
                        checks.equal(f"{name}: still recording", state, "recording_hands_free")
                if expect["pasted"] is None:
                    time.sleep(0.7)
                    checks.equal(f"{name}: pasted", yap.target.pastes, [])
                    checks.equal(f"{name}: history_added", len(yap.history()) - saved, expect["history_added"])
                    continue
                events = []
                while not events or events[-1]["event"] != "paste_done":
                    events.append(yap.wait("record_start", "paste_done", "transcribe_failed", "record_failed"))
                    if events[-1]["event"].endswith("failed"):
                        break
                checks.equal(f"{name}: pasted", yap.target.pastes, [expect["pasted"]])
                recordings = sum(event["event"] == "record_start" for event in events)
                checks.equal(f"{name}: recordings", recordings, expect.get("recordings", 1))
                saved = len(yap.history_after(saved + 1))

    def cloud_offline_fallback(self, checks: Checks, scenario: dict, config: dict) -> None:
        off, on = (next(c for c in scenario["cases"] if c["id"] == name) for name in ("fallback_off", "fallback_on"))
        with self.app({**config, **off["config"]}) as yap:
            self.cloud.configure(**scenario["cloud"])
            ended = yap.dictate(scenario["audio"])
            status = yap.send("status")
            checks.equal("fallback_off: failure_shown", (ended["event"], status["state"], status["hud_visible"]),
                         ("transcribe_failed", "failed_error", True))  # fmt: skip
            checks.equal("fallback_off: pasted_before_retry", yap.target.pastes, [])
            checks.equal("fallback_off: audio_retained", status["retry_available"], True)
            self.cloud.configure(mode="ok")
            yap.send("retry")
            checks.equal("fallback_off: retry", yap.outcome()["event"], "paste_done")
            checks.equal("fallback_off: history_latest", yap.history_after(1)[0]["text"], off["expect"]["history_latest"])

        with self.app({**config, **on["config"]}) as yap:
            self.cloud.configure(**scenario["cloud"])
            yap.record(scenario["audio"])
            fallback = yap.wait("transcribe_fallback", "transcribe_failed", "paste_done")
            checks.equal("fallback_on: engine", (fallback["event"], fallback.get("to")), ("transcribe_fallback", "apple-speech"))
            ended = yap.outcome()
            status = yap.send("status")
            if status["speech_authorized"]:
                checks.note(f"Apple Speech ran on this Mac and ended with {ended['event']}")
            else:
                checks.equal("fallback_on: failure_shown", (ended["event"], status["state"]), ("transcribe_failed", "failed_error"))
                checks.equal("fallback_on: audio_retained", status["retry_available"], True)
                checks.note("Yap handed over to Apple Speech, which has no permission here, so its recognition didn't run")

    def local_privacy_no_cloud_leak(self, checks: Checks, scenario: dict, config: dict) -> None:
        for case in scenario["cases"]:
            name = case["id"]
            corrupt = case["setup"]["model_files"] == "corrupt"
            with self.app(
                {**config, **case["config"]}, offline=True, setup=corrupt_local_model if corrupt else None
            ) as yap:
                self.cloud.configure(**scenario["cloud"])
                yap.target.set_clipboard("before")
                yap.record(scenario["audio"])
                started = yap.wait("transcribe_start")
                # A corrupt model must really be tried, or this would repeat the missing case.
                checks.equal(f"{name}: engine", started["model"], LOCAL_MODEL if corrupt else "apple-speech")
                ended = yap.outcome(60)
                authorized = yap.send("status")["speech_authorized"]
                for attempt in ("dictate", "retry"):
                    if attempt == "retry":
                        if not yap.send("status")["retry_available"]:
                            break
                        yap.drain()
                        yap.send("retry")
                        ended = yap.outcome(60)
                    if authorized:
                        checks.note(f"{name}: Apple Speech took over on this Mac ({ended['event']})")
                    else:
                        state = yap.send("status")["state"]
                        checks.equal(f"{name}: {attempt}: failure_shown", (ended["event"], state), ("transcribe_failed", "failed_error"))
                        checks.equal(f"{name}: {attempt}: pasted", yap.target.pastes, [])
                time.sleep(0.5)
                stats = self.cloud.stats()
                checks.equal(f"{name}: speech_requests", stats["speech_requests"], case["expect"]["speech_requests"])
                checks.equal(f"{name}: other requests", stats["model_requests"] + stats["other_requests"], 0)
                yap.quit()
            self.cloud.configure(tripwire=False)
        checks.note("macOS also blocked every connection leaving this Mac")

    def fuzzy_search_and_history_export(self, checks: Checks, scenario: dict, config: dict) -> None:
        cases = {case["id"]: case for case in scenario["cases"]}
        texts = scenario["setup"]["history"]

        def seed(data: Path) -> None:
            (data / "history").mkdir()
            for index, text in enumerate(texts):
                (data / "history" / f"2026-01-05_09-0{index}-00.txt").write_text(text, encoding="utf-8")
                (data / "history" / f"2026-01-05_09-0{index}-00.m4a").write_bytes(b"audio")

        with self.app({**config, "confirm_delete": True}, setup=seed) as yap:
            yap.send("open_window", tab="history")
            end = time.monotonic() + 5
            while True:
                found = yap.send("search", query=cases["search"]["query"])
                if found["loaded"] == len(texts) or time.monotonic() > end:
                    break
                time.sleep(0.02)
            expect = cases["search"]["expect"]
            first = (found["results"] or [{"text": None, "highlights": []}])[0]
            checks.equal("search: first", first["text"], expect["first"])
            highlighted = "".join((first["text"] or "")[start:end] for start, end in first["highlights"])
            checks.equal("search: highlighted", highlighted, expect["highlighted"])
            yap.send("close_window")

            yap.dictate(cases["export"]["audio"])
            entry = yap.history_after(len(texts) + 1)[0]
            exported, pcm = yap.work / "export.m4a", yap.work / "export.wav"
            yap.send("export_audio", id=entry["id"], path=str(exported))
            subprocess.run(
                ["afconvert", "-f", "WAVE", "-d", "LEI16@16000", "-c", "1", str(exported), str(pcm)], check=True
            )
            shape, duration = wav_shape(pcm)
            expect = cases["export"]["expect"]
            checks.equal("export: decodes to 16 kHz mono 16-bit PCM", shape, (16_000, 1, 2))
            checks.ok("export: duration_ms", abs(duration - expect["duration_ms"]) <= expect["tolerance_ms"], round(duration))
            checks.note("macOS exports the stored AAC .m4a, not PCM WAV; the export was decoded to check it")

            def files(identifier: str) -> list[str]:
                return sorted(path.name for path in (yap.data / "history").glob(f"{identifier}.*"))

            entries = yap.history()
            asked = yap.send("request_delete", id=entries[1]["id"])["awaiting_confirmation"]
            checks.equal("delete: asks_when_confirm_delete_on", (asked, len(files(entries[1]["id"]))), (True, 2))
            yap.send("confirm_delete")
            checks.equal("delete: files_removed", files(entries[1]["id"]), [])
            yap.send("set_config", patch={"confirmDelete": False})
            asked = yap.send("request_delete", id=entries[2]["id"])["awaiting_confirmation"]
            checks.equal("delete: deletes_directly_when_off", (asked, files(entries[2]["id"])), (False, []))
            checks.equal("delete: others kept", len(yap.history()), len(entries) - 2)

    def restart_persistence(self, checks: Checks, scenario: dict, config: dict) -> None:
        expect = scenario["expect"]
        with self.app(onboarded=False) as yap:
            checks.equal("onboarding shown on first launch", yap.send("status")["window"], "Welcome to Yap")
            # Which button there is depends on whether this Mac has granted both permissions.
            yap.send("press", label=yap.shown("Start Using Yap", "Skip for Now"))
            changed = {"keyCode": KEYS["changed_hands_free"], "modifiers": 0, "isModifierOnly": False}
            patch = {name: value for name, value in app_config(config).items() if name not in ("pushToTalk", "pasteLast")}
            yap.send("set_config", patch={**patch, "handsFree": changed})
            yap.dictate(scenario["audio"])
            yap.history_after(1)
            before = json.loads((yap.data / "config.json").read_text())
            checks.equal("clean exit", yap.quit(), 0)

            again = Yap(self.binary, yap.work, self.cloud)
            try:
                status = again.send("status")
                end = time.monotonic() + 3  # Read in the background after launch.
                while status["last_transcript"] is None and time.monotonic() < end:
                    time.sleep(0.02)
                    status = again.send("status")
                again.send("set_config", patch={})  # Writes back what this instance loaded.
                after = json.loads((again.data / "config.json").read_text())
                checks.equal("config_unchanged", after, before)
                checks.equal("shortcuts_unchanged", after["handsFree"], changed)
                checks.equal("changed settings", (after["confirmDelete"], after["cleanupEnabled"]), (False, True))
                checks.equal("history_latest", again.history()[0]["text"], expect["history_latest"])
                checks.equal("last transcript is back", status["last_transcript"], expect["history_latest"])
                shown = status["window"] == "Welcome to Yap"
                checks.equal("onboarding_shown", (shown, status["onboarding_completed"]), (expect["onboarding_shown"], True))
                for kind in ("down", "up"):
                    state = again.send("key", kind=kind, key_code=KEYS["changed_hands_free"])["state"]
                checks.equal("changed shortcut works", state, "recording_hands_free")
            finally:
                again.close()


def wav_shape(path: Path) -> tuple[tuple[int, int, int], float]:
    """(rate, channels, bytes per sample) and milliseconds. Before Python 3.12, `wave` can't open the
    WAVE_FORMAT_EXTENSIBLE files that afconvert writes."""
    data, at, shape = path.read_bytes(), 12, (0, 0, 0)
    while at + 8 <= len(data):
        size = int.from_bytes(data[at + 4 : at + 8], "little")
        if data[at : at + 4] == b"fmt ":
            channels, rate = struct.unpack_from("<HI", data, at + 10)
            shape = (rate, channels, struct.unpack_from("<H", data, at + 22)[0] // 8)
        elif data[at : at + 4] == b"data":
            return shape, size * 1000 / (shape[0] * shape[1] * shape[2])
        at += 8 + size + size % 2
    raise RunError(f"{path.name} has no audio")


def system_volume() -> str:
    script = ["osascript", "-e", "get volume settings"]
    return subprocess.run(script, capture_output=True, text=True).stdout.strip()


# Faults


class Faults(Suite):
    CLIP = "context_continuation.wav"
    TEXT = "And then deploy it."

    def run(self) -> dict:
        cases: list[tuple[str, Callable[[Checks], None]]] = [
            *(
                (f"network_outage.{mode}", lambda checks, mode=mode: self.outage(checks, mode))
                for mode in ("http_500", "http_503", "connection_reset", "mid_stream_drop", "timeout")
            ),
            ("mic_disconnect.while_recording", self.mic_disconnect),
            ("mic_disconnect.driver_hangs", self.mic_stall),
            ("permission_change.microphone", self.microphone_permission),
            ("permission_change.accessibility", self.accessibility_permission),
            ("model_failure.missing", lambda checks: self.speech_model(checks, corrupt=False)),
            ("model_failure.corrupt", lambda checks: self.speech_model(checks, corrupt=True)),
            ("model_failure.corrupt_cleanup", self.cleanup_model),
            ("clipboard_contention.after_paste", self.contention_after),
            ("clipboard_contention.before_paste", self.contention_before),
        ]
        self.report["results"] = [result(name, body) for name, body in cases]
        return self.report

    def recovers(self, checks: Checks, yap: Yap) -> None:
        """An ordinary dictation right after the fault, in the same process."""
        yap.target.reset()
        yap.target.set_clipboard("after the fault")
        checks.equal("next dictation", (yap.dictate(self.CLIP)["event"], yap.target.pastes), ("paste_done", [self.TEXT]))
        checks.equal("clipboard restored", yap.target.clipboard()["text"], "after the fault")
        checks.ok("still running", yap.alive(), f"pid {yap.pid}")

    def outage(self, checks: Checks, mode: str) -> None:
        with self.app() as yap:
            yap.target.set_clipboard("before")
            self.cloud.configure(mode=mode)
            ended = yap.dictate(self.CLIP, timeout=60)  # Yap's own request timeout is 20 s.
            status = yap.send("status")
            checks.equal("failure shown", (ended["event"], status["state"]), ("transcribe_failed", "failed_error"))
            checks.equal("nothing pasted", yap.target.pastes, [])
            checks.equal("clipboard untouched", yap.target.clipboard()["text"], "before")
            checks.equal("recording kept", status["retry_available"], True)
            self.cloud.configure(mode="ok")
            yap.send("retry")
            checks.equal("retry", (yap.outcome()["event"], yap.target.pastes), ("paste_done", [self.TEXT]))
            self.recovers(checks, yap)

    def mic_disconnect(self, checks: Checks) -> None:
        checks.mode = SIMULATED
        checks.note("the injected audio stops halfway, as when a device disappears")
        with self.app() as yap:
            self.cloud.configure(transcript="And then")
            yap.send("set_fault", fault="mic_disconnect")
            done = yap.dictate(self.CLIP)
            checks.equal("what was heard is kept", (done["event"], yap.target.pastes), ("paste_done", ["And then"]))
            checks.equal("audio sent", self.cloud.stats()["last_session"]["audio_ms"], 1000)
            yap.send("set_fault", fault="none")
            self.cloud.configure(transcript=None)
            self.recovers(checks, yap)

    def mic_stall(self, checks: Checks) -> None:
        checks.mode = SIMULATED
        checks.note("opening the input never returns, as Core Audio sometimes doesn't")
        with self.app() as yap:
            yap.send("set_fault", fault="mic_stall")
            started = time.monotonic()
            reply = yap.try_send("start_recording", mode="hold", wav=str(AUDIO / self.CLIP))
            waited = time.monotonic() - started
            checks.equal("fails", (reply["ok"], reply["state"]), (False, "failed_error"))
            checks.ok("gives up after about 5 s", 4 < waited < 8, f"{waited:.1f} s")
            yap.send("set_fault", fault="none")
            self.recovers(checks, yap)

    def microphone_permission(self, checks: Checks) -> None:
        checks.mode = SIMULATED
        checks.note("Yap is told that the microphone permission is gone; macOS lets only a person change it")
        with self.app() as yap:
            yap.send("close_window")
            yap.send("set_fault", fault="permission_denied")
            reply = yap.try_send("start_recording", mode="hold", wav=str(AUDIO / self.CLIP))
            checks.equal("doesn't record", (reply["ok"], reply["state"]), (False, "idle"))
            checks.ok("opens a window to fix it", yap.send("status")["window"], yap.send("status")["window"])
            yap.send("set_fault", fault="none")
            self.recovers(checks, yap)

    def accessibility_permission(self, checks: Checks) -> None:
        checks.mode = SIMULATED
        checks.note("Yap is told that nothing accepts the paste, as without the Accessibility permission")
        with self.app() as yap:
            yap.target.set_clipboard("before")
            yap.send("set_fault", fault="paste_unavailable")
            done = yap.dictate(self.CLIP)
            checks.equal("not pasted", (done["pasted"], yap.target.pastes), (False, []))
            checks.equal("offered on the copy card", yap.send("status")["hud_visible"], True)
            checks.equal("clipboard untouched", yap.target.clipboard()["text"], "before")
            checks.equal("saved to History", yap.history_after(1)[0]["text"], self.TEXT)
            yap.send("copy_last")
            checks.equal("Copy works", yap.target.clipboard()["text"], self.TEXT)
            yap.send("set_fault", fault="none")
            self.recovers(checks, yap)

    def speech_model(self, checks: Checks, corrupt: bool) -> None:
        config = {"transcription_model": "local"}
        with self.app(config, setup=corrupt_local_model if corrupt else None) as yap:
            yap.record(self.CLIP)
            engine = yap.wait("transcribe_start")["model"]
            checks.equal("engine", engine, LOCAL_MODEL if corrupt else "apple-speech")
            ended = yap.outcome(60)
            status = yap.send("status")
            if status["speech_authorized"]:
                checks.note(f"Apple Speech took over ({ended['event']})")
            else:
                checks.equal("failure shown", (ended["event"], status["state"]), ("transcribe_failed", "failed_error"))
                checks.equal("recording kept", status["retry_available"], True)
            checks.equal("no cloud requests", self.cloud.stats()["speech_requests"], 0)
            yap.send("set_config", patch={"transcriptionModel": "cloud"})
            self.recovers(checks, yap)

    def cleanup_model(self, checks: Checks) -> None:
        def corrupt(data: Path) -> None:
            folder = data / "models" / "cleanup-v3"
            (folder / "tagger.mlmodelc").mkdir(parents=True)
            for name in ("runtime.json", "tokenizer.json"):
                (folder / name).write_text("{}")

        with self.app({"cleanup_enabled": True}, setup=corrupt) as yap:
            yap.dictate(self.CLIP)
            checks.equal("the raw transcript is pasted", yap.target.pastes, [self.TEXT])
            self.recovers(checks, yap)

    def contention_after(self, checks: Checks) -> None:
        checks.note("another process copies something right after the paste")
        with self.app() as yap:
            yap.target.set_clipboard("before")
            yap.target.contend("after_paste")
            done = yap.dictate(self.CLIP)
            checks.equal("pasted", (done["pasted"], yap.target.pastes), (True, [self.TEXT]))
            checks.equal("the newer copy is kept", yap.target.clipboard()["text"], "copied by another app")
            yap.target.contend("none")
            self.recovers(checks, yap)

    def contention_before(self, checks: Checks) -> None:
        checks.note("another process takes the clipboard between Yap's write and the paste")
        with self.app() as yap:
            yap.target.set_clipboard("before")
            yap.target.contend("before_paste")
            yap.dictate(self.CLIP)
            checks.ok("never pastes the other app's text", "copied by another app" not in yap.target.pastes, yap.target.pastes)
            checks.equal("the newer copy is kept", yap.target.clipboard()["text"], "copied by another app")
            checks.equal("saved to History", yap.history_after(1)[0]["text"], self.TEXT)
            yap.target.contend("none")
            self.recovers(checks, yap)


# Soak


class Soak(Suite):
    PROFILES = {"smoke": (120, 20, 0), "extended": (3000, 200, 0)}

    def __init__(self, args: argparse.Namespace) -> None:
        super().__init__(args)
        dictations, windows, duration = self.PROFILES[args.profile]
        self.dictations = args.dictations if args.dictations is not None else dictations
        self.windows = args.window_cycles if args.window_cycles is not None else windows
        self.duration = args.duration_secs if args.duration_secs is not None else duration
        self.output = args.output
        self.report.update(profile=args.profile, complete=False)

    def run(self) -> dict:
        report = self.report
        report.update(dictations=0, window_cycles=0, crashes=0, failed_dictations=0, samples=[], failures=[])
        latencies: list[float] = []
        warmup = min(20, self.dictations // 5)
        with self.app() as yap:
            yap.send("close_window")
            for index in range(warmup):
                yap.dictate("context_continuation.wav")
            started = time.monotonic()
            recent: list[float] = []
            for index in range(1, self.dictations + 1):
                try:
                    ended = yap.dictate("context_continuation.wav")
                    if ended["event"] != "paste_done" or not ended["pasted"]:
                        raise RunError(f"ended with {ended}")
                    recent.append(ended["release_to_paste_ms"])
                    if index * self.windows // self.dictations > report["window_cycles"]:
                        self.window_cycle(yap, report["window_cycles"])
                        report["window_cycles"] += 1
                except RunError as error:
                    report["failures"] = [*report["failures"], f"{index}: {error}"][-20:]
                    report["failed_dictations"] += 1
                    if not yap.alive():
                        report["crashes"] += 1
                        break
                report["dictations"] = index
                if index % 10 == 0 or index == self.dictations:
                    latencies += recent
                    now = usage(yap.pid)
                    report["samples"].append({
                        "dictations": index,
                        "window_cycles": report["window_cycles"],
                        "elapsed_s": round(time.monotonic() - started, 1),
                        "rss_mb": round(now["rss_mb"], 2),
                        "footprint_mb": round(now["footprint_mb"], 2),
                        "fds": now["fds"],
                        "threads": now["threads"],
                        "release_to_paste_ms": round(statistics.median(recent), 1) if recent else None,
                    })  # fmt: skip
                    recent = []
                    write_report(self.output, report)
                # With a duration, spread the dictations over it: most of a day is idle time.
                time.sleep(max(0, started + self.duration * index / self.dictations - time.monotonic()))
            if yap.alive():
                self.finish(yap, latencies)
        report["complete"] = True
        return report

    def window_cycle(self, yap: Yap, count: int) -> None:
        yap.send("open_window", tab=("history", "models", "settings", "about")[count % 4])
        time.sleep(0.15)  # Let it draw.
        yap.send("close_window")

    def finish(self, yap: Yap, latencies: list[float]) -> None:
        # The orchestrator and the gate use this calculation too, so the numbers can't disagree.
        sys.path.insert(0, str(TESTING / "gate"))
        from report import soak_metrics

        samples = self.report["samples"]
        self.report.update(soak_metrics(samples))
        settled = [sample for sample in samples if sample["dictations"] >= self.report["dictations"] / 5]
        xs = [sample["dictations"] for sample in settled]
        for name in ("footprint_mb", "fds", "threads"):
            growth = slope(xs, [sample[name] for sample in settled]) * 1000
            self.report[f"{name}_growth_per_1000_dictations"] = round(growth, 2)
        self.report["release_to_paste_ms"] = summary(latencies)
        self.report["history_entries"] = yap.send("status")["history_count"]


# Bench


class Bench:
    IDLE_SETTLE = 9  # The startup update check runs 6 to 7 s after launch.
    IDLE_SLICES, SLICE_SECONDS = 6, 2
    WARMUP, CYCLES = 20, 100

    def __init__(self, args: argparse.Namespace) -> None:
        self.args = args
        self.built = built_binary(args.binary)
        self.binary = staged(self.built)
        self.contents = self.binary.read_bytes()
        self.controllable = b"YAP_TEST_CONTROL_DIR" in self.contents
        if b"YAP_DATA_DIR" not in self.contents and not shutil.which("sandbox-exec"):
            raise RunError("this build has no YAP_DATA_DIR, and without sandbox-exec it could reach your real Yap data")
        self.info = host()

    def run(self) -> dict:
        whole_app: dict = {}
        notes: list[str] = []
        # A build without the seams would put a window, a Dock icon and a menu bar icon on screen.
        launches = self.controllable or ACTIVATE_UI
        if launches:
            whole_app["cold_startup_ms"] = summary(self.startup())
        else:
            names = ("cold_startup_ms", "idle_rss_mb", "idle_cpu_pct", "idle_wakeups_per_sec", "idle_threads")
            whole_app.update(dict.fromkeys(names))
            notes.append(
                "This build can't run invisibly, so it wasn't started: startup and idle use weren't measured. "
                "Set YAP_TEST_ACTIVATE_UI=1 on a Mac nobody is using to measure them."
            )
        with contextlib.ExitStack() as stack:
            url = self.args.cloud_url
            if self.controllable and not url:
                sys.path[:0] = [str(TESTING / "cloud_mock"), str(TESTING / "fixtures")]
                from server import MockServer

                url = stack.enter_context(MockServer()).base_url
            if launches:
                whole_app.update(self.idle())
            hud = None
            if self.controllable:
                measured, hud = self.dictations(Cloud(url))
                whole_app.update(measured)
        components, how = self.components()
        components["hud_render_us"] = hud
        if not self.controllable:
            whole_app.update(release_to_paste_ms=None, leak_growth_mb_per_100_cycles=None)
            whole_app["recording_storage_bytes_per_10s"] = components.get("recording_storage_bytes_per_10s")
            notes += [
                "This build has no test seams, so nothing can dictate into it: release-to-paste, leak growth "
                "and HUD drawing weren't measured.",
                "Recording storage comes from this build's own HistoryStore, not from a dictation.",
            ]
        permitted = self.info["ax_trusted"] and self.info["microphone_authorized"]
        return {
            "platform": "macos",
            "suite": "bench",
            "mode": HEADLESS,
            "label": self.args.label,
            "binary": str(self.built),
            "has_test_seams": self.controllable,
            "audio_mode": "injected_wav_fixture",
            "paste_mode": "simulated_cmd_v",
            "environment": environment(self.info),
            "ui_visible": ACTIVATE_UI,
            "idle_state": "no window" if permitted else
            "Settings window open and checking for permissions every second, because this host grants Yap none",
            "definitions": {
                "cold_startup_ms": "process start until the first-launch window is on screen; new process, warm disk cache",
                "idle_*": f"median of {self.IDLE_SLICES} slices of {self.SLICE_SECONDS} s, from {self.IDLE_SETTLE} s after launch, with no test socket or event log",
                "idle_wakeups_per_sec": "interrupt and package idle wakeups from proc_pid_rusage",
                "release_to_paste_ms": "stop command until another process reads the text, with an instant mock server; "
                "includes 40 ms that Yap waits for clipboard managers",
                "leak_growth_mb_per_100_cycles": "slope of the physical footprint over dictations with a window cycle every 5",
            },
            "whole_app": whole_app,
            "components": components,
            "components_measured_by": how,
            "notes": notes,
        }  # fmt: skip

    def prepare(self, work: Path, onboarded: bool) -> None:
        prepare_data(work, app_config(), onboarded)
        # The same settings where builds without YAP_DATA_DIR look for them, in the replaced home.
        library = work / "home" / "Library"
        support = library / "Application Support" / "Yap"
        support.mkdir(parents=True)
        shutil.copy(work / "data" / "config.json", support)
        if onboarded:
            (library / "Preferences").mkdir(exist_ok=True)
            shutil.copy(work / "data" / "defaults.plist", library / "Preferences" / f"{self.binary.name}.plist")

    def startup(self) -> list[float]:
        """First launches, because their welcome window appears on every host and in every build."""
        times = []
        for _ in range(self.args.iterations + 1):
            work = work_dir()
            try:
                self.prepare(work, onboarded=False)
                watcher = spawn([str(driver()), "first-window"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
                process = None
                try:
                    watcher.stdout.readline()  # "ready"
                    # The watcher's clock. time.monotonic() counts from a different moment before Python 3.13.
                    started = time.clock_gettime(time.CLOCK_UPTIME_RAW) * 1000
                    process = spawn_yap(
                        sandboxed([str(self.binary)]), env=isolated_environment(work),
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                    )  # fmt: skip
                    watcher.stdin.write(f"{process.pid}\n")
                    watcher.stdin.flush()
                    seen = watcher.stdout.readline()
                    if not seen:
                        raise RunError("Yap showed no window within 20 s of starting")
                    elapsed = float(seen) - started
                    if not 0 < elapsed < 21_000:
                        raise RunError(f"measured an impossible startup of {elapsed:.0f} ms")
                    times.append(elapsed)
                finally:
                    if process:
                        end(process)
                    end(watcher)
            finally:
                shutil.rmtree(work, ignore_errors=True)
        return times[1:]  # The first one also loads the binary from disk.

    def idle(self) -> dict:
        work = work_dir()
        self.prepare(work, onboarded=True)
        process = spawn_yap(
            sandboxed([str(self.binary)]), env=isolated_environment(work),
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )  # fmt: skip
        try:
            time.sleep(self.IDLE_SETTLE)
            return self.idle_metrics(process.pid)
        finally:
            end(process)
            shutil.rmtree(work, ignore_errors=True)

    def idle_metrics(self, pid: int) -> dict:
        """Medians over short slices. Someone using this Mac makes every app's windows do a little work
        now and then; the mean and the busiest slice are reported too, so that isn't hidden."""
        readings = [usage(pid)]
        for _ in range(self.IDLE_SLICES):
            time.sleep(self.SLICE_SECONDS)
            readings.append(usage(pid))
        after = readings[-1]

        def rates(name: str) -> list[float]:
            return [(b[name] - a[name]) / (b["at"] - a["at"]) for a, b in zip(readings, readings[1:])]

        def rate(name: str) -> float:
            return statistics.median(rates(name))

        cpu = rates("cpu_s")
        return {
            "idle_rss_mb": round(after["rss_mb"], 2),
            "idle_footprint_mb": round(after["footprint_mb"], 2),
            "idle_cpu_pct": round(rate("cpu_s") * 100, 3),
            "idle_cpu_pct_mean": round(statistics.fmean(cpu) * 100, 3),
            "idle_cpu_pct_max": round(max(cpu) * 100, 3),
            "idle_wakeups_per_sec": round(rate("wakeups"), 2),
            "idle_context_switches_per_sec": round(rate("context_switches"), 2),
            "idle_threads": after["threads"],
            "idle_fds": after["fds"],
        }

    def dictations(self, cloud: Cloud) -> tuple[dict, dict | None]:
        cloud.reset()
        work = work_dir()
        prepare_data(work, app_config())
        yap = Yap(self.binary, work, cloud)
        try:
            measured: dict = {"app_ready_ms": round(yap.ready["startup_ms"], 1)}
            yap.dictate("bench_10s.wav")
            stored = Path(yap.history_after(1)[0]["audio"])
            measured["recording_storage_bytes_per_10s"] = stored.stat().st_size
            yap.send("close_window")
            for _ in range(self.WARMUP):
                yap.dictate("context_continuation.wav")
            latencies, footprints = [], []
            for index in range(self.CYCLES):
                ended = yap.dictate("context_continuation.wav")
                if ended["event"] != "paste_done" or not ended["pasted"]:
                    raise RunError(f"dictation {index} ended with {ended}")
                latencies.append(ended["release_to_paste_ms"])
                if index % 5 == 0:
                    yap.send("open_window", tab="history")
                    time.sleep(0.1)
                    yap.send("close_window")
                footprints.append(usage(yap.pid)["footprint_mb"])
            measured["release_to_paste_ms"] = summary(latencies)
            growth = slope(list(range(self.CYCLES)), footprints) * 100
            measured["leak_growth_mb_per_100_cycles"] = round(growth, 2)

            # The menu bar alone, which hosts without permissions don't start with.
            time.sleep(4)  # The HUD fades and the last connection closes.
            measured["menu_bar_only_after_120_dictations"] = self.idle_metrics(yap.pid)
            return measured, summary(yap.send("time_hud_frames", count=300)["frame_us"])
        finally:
            yap.close()
            shutil.rmtree(work, ignore_errors=True)

    def components(self) -> tuple[dict, str]:
        work = work_dir()
        try:
            # build-app.sh doesn't build YapTests, and one left from an earlier build could be out of date.
            tests, output = self.built.with_name("YapTests"), work / "components.json"
            if tests.exists() and b"--bench-json" in tests.read_bytes():
                command, how = [str(tests)], "YapTests --bench-json"
            else:
                command, how = [str(self.compile_components(work))], "ComponentBench.swift compiled against this build's YapCore"
            subprocess.run([*command, "--bench-json", str(output)], check=True, stdout=subprocess.DEVNULL)
            measured = json.loads(output.read_text())
            return {name: value for name, value in measured.items() if name not in ("schema", "kind", "execution_mode")}, how
        finally:
            shutil.rmtree(work, ignore_errors=True)

    def checkout(self) -> Path | None:
        return next((folder for folder in self.built.parents if (folder / "Package.swift").exists()), None)

    def compile_components(self, work: Path) -> Path:
        """This checkout's benchmark with the older checkout's YapCore, so both run the same workload."""
        checkout = self.checkout()
        if checkout is None:
            raise RunError(f"{self.built} isn't inside a checkout, so its YapCore can't be measured")
        core = sorted((checkout / "Sources" / "YapCore").glob("*.swift"))
        legacy = [] if any("static func latest(" in path.read_text() for path in core) else ["-D", "YAP_BENCH_LEGACY_CORE"]
        subprocess.run(
            ["swiftc", "-O", "-wmo", "-swift-version", "6", "-parse-as-library", "-module-name", "YapCore",
             "-emit-library", "-static", "-emit-module", "-emit-module-path", str(work / "YapCore.swiftmodule"),
             "-o", str(work / "libYapCore.a"), *map(str, core)],
            check=True, cwd=work, stderr=subprocess.DEVNULL,
        )  # fmt: skip
        main = work / "main.swift"
        main.write_text("import Foundation\ntry ComponentBench.run(writingTo: URL(fileURLWithPath: CommandLine.arguments[2]))\n")
        binary = work / "components"
        subprocess.run(
            ["swiftc", "-O", "-swift-version", "6", "-I", str(work), "-L", str(work), "-lYapCore", *legacy,
             str(ROOT / "Tests" / "YapTests" / "ComponentBench.swift"), str(main), "-o", str(binary)],
            check=True, cwd=work, stderr=subprocess.DEVNULL,
        )  # fmt: skip
        return binary


# UI


class UI(Suite):
    def __init__(self, args: argparse.Namespace) -> None:
        super().__init__(args)
        self.strict = args.require_live_ax

    def run(self) -> dict:
        self.cloud.reset()
        work = work_dir()
        output = work / "ui.json"
        try:
            command = [
                str(driver()), "ui", "--binary", str(self.binary), "--work-dir", str(work),
                "--wav", str(AUDIO / "context_continuation.wav"), "--cloud-url", self.cloud.url, "--output", str(output),
            ]  # fmt: skip
            # The driver starts Yap itself. Yap exits when the driver does, however that ends.
            process = spawn(command)
            try:
                process.wait(300)
            finally:
                end(process)
            if not output.exists():
                raise RunError(f"MacUIDriver exited with {process.returncode} and no report")
            report = {**self.report, **json.loads(output.read_text())}
        finally:
            shutil.rmtree(work, ignore_errors=True)
        if report["ui_mode"] == "live_ax":
            report["pasteboard"] = "the general pasteboard, restored afterwards"
        self.xcuitest(report)
        if self.strict:
            # What didn't run counts as skipped, and the gate rejects those.
            report["results"] += [
                {"id": item["id"], "status": "skipped", "detail": item["reason"]} for item in report["not_run"]
            ]
        return report

    def xcuitest(self, report: dict) -> None:
        script = TESTING / "ui" / "macos" / "YapXCUITest" / "run_xcuitest.sh"
        variables = {**os.environ, "YAP_BINARY": str(self.binary), "YAP_CLOUD_URL": self.cloud.url}
        done = subprocess.run(["bash", str(script)], env=variables, stdout=subprocess.PIPE, text=True, timeout=900)
        try:
            outcome = json.loads(done.stdout.strip().splitlines()[-1])
        except (IndexError, ValueError):
            outcome = {"status": "failed", "detail": f"run_xcuitest.sh exited with {done.returncode} and no result"}
        report["xcuitest"] = outcome
        if outcome["status"].startswith("skipped"):
            report["not_run"].append({"id": "xcuitest", "reason": outcome["detail"]})
            return
        report["results"].append({
            "id": "xcuitest", "status": "passed" if outcome["status"] == "passed" else "failed",
            "mode": "live_native", "detail": outcome["detail"],
        })  # fmt: skip


# Command line


def write_report(path: Path, report: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_name(path.name + ".tmp")
    partial.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    partial.replace(path)


def ensure_fixtures() -> None:
    if not (AUDIO / "bench_10s.wav").exists():
        subprocess.run([sys.executable, str(TESTING / "fixtures" / "generate_fixtures.py")], check=True)


def arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    suites = parser.add_subparsers(dest="suite", required=True)
    for name in ("replay", "bench", "soak", "faults", "ui"):
        suite = suites.add_parser(name)
        suite.add_argument("--output", type=lambda path: Path(path).absolute(), required=True)
        suite.add_argument("--binary", type=Path, help="default: .build/release/yap")
        suite.add_argument("--cloud-url", required=name != "bench")
        if name in ("replay", "faults", "ui"):
            suite.add_argument("--control-url", required=True)
        if name == "replay":
            suite.add_argument("--scenarios", type=Path, required=True)
        if name == "bench":
            suite.add_argument("--iterations", type=int, default=10, help="launches timed for startup")
            suite.add_argument("--label", default="head")
        if name == "soak":
            suite.add_argument("--profile", choices=("smoke", "extended"), default="smoke")
            suite.add_argument("--dictations", type=int)
            suite.add_argument("--window-cycles", type=int)
            suite.add_argument("--duration-secs", type=float)
        if name == "ui":
            suite.add_argument("--require-live-ax", action="store_true", help="count what needs the Accessibility permission or Xcode as skipped")
    return parser.parse_args()


def main() -> int:
    args = arguments()
    if platform.system() != "Darwin":
        sys.exit("macos_runner.py needs a Mac")
    # So that being stopped still closes Yap and deletes its data.
    for number in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(number, lambda number, _: sys.exit(128 + number))
    lock = only_run()
    suites = {"replay": Replay, "bench": Bench, "soak": Soak, "faults": Faults, "ui": UI}
    try:
        ensure_fixtures()
        report = suites[args.suite](args).run()
    except (RunError, OSError, subprocess.SubprocessError) as error:
        print(f"macos_runner.py: {error}", file=sys.stderr)
        write_report(args.output, {
            "platform": "macos", "suite": args.suite, "mode": HEADLESS, "error": str(error), "results": [],
        })  # fmt: skip
        return 1
    finally:
        end_all()
        lock.close()
    write_report(args.output, report)
    return 0


if __name__ == "__main__":
    sys.exit(main())
