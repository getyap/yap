"""An isolated Linux desktop session for testing the real Yap binary.

`reenter()` runs the calling script again inside its own D-Bus session, with its own home, config,
data and runtime folders. Where bubblewrap works, /dev/uinput, /dev/snd, the real runtime folder and
the X11 sockets are hidden as well. This matters: Yap prefers to paste through /dev/uinput, which
would press Ctrl+V in whatever window the *real* desktop has in front. Without bubblewrap, a writable
/dev/uinput is therefore an error.

Inside, `Desktop` starts one of two display stacks:
    live_kwin_pipewire_atspi    kwin_wayland --virtual, PipeWire with a virtual microphone, and the
                                real KDE RemoteDesktop portal. Nothing between Yap and the desktop
                                is replaced.
    xvfb_atspi_injected_audio   Xvfb and AT-SPI2. Audio comes from YAP_TEST_AUDIO_WAV, and a small
                                RemoteDesktop portal (portal_double.py) presses keys through AT-SPI2.
"""
from __future__ import annotations

import faulthandler
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[2]
APP_ID = "io.github.mohiwalla.yap"
KEYS_APP_ID = "io.github.mohiwalla.yap.TestKeys"
KWIN_MODE = "live_kwin_pipewire_atspi"
XVFB_MODE = "xvfb_atspi_injected_audio"
#: What Yap records from. It carries whatever plays on MOUTH.
MIC = "yap_virtual_mic"
MOUTH = "yap_test_speech"
#: The default output, which Yap mutes while dictating.
SPEAKERS = "yap_test_speakers"
INSIDE = "YAP_TEST_SESSION"


class SetupError(RuntimeError):
    """The session can't run here. Never a pass."""


def has(*commands: str) -> bool:
    return all(shutil.which(command, path="/usr/bin:/bin:/usr/local/bin") for command in commands)


def pick_ui_mode() -> str:
    """YAP_TEST_DISPLAY can be kwin or xvfb. Otherwise the most realistic one that is installed."""
    wanted = os.environ.get("YAP_TEST_DISPLAY", "auto")
    if wanted not in ("auto", "kwin", "xvfb"):
        raise SetupError(f"YAP_TEST_DISPLAY is {wanted!r}, expected auto, kwin or xvfb")
    if wanted == "kwin" or wanted == "auto" and has(
        "kwin_wayland", "pipewire", "wireplumber", "pipewire-pulse", "pactl", "pw-play", "wl-copy"
    ):
        return KWIN_MODE
    if has("Xvfb"):
        return XVFB_MODE
    raise SetupError("needs kwin_wayland with PipeWire, or Xvfb")


def _bwrap() -> list[str]:
    """Hides the parts of the real session that Yap could reach, or [] if that isn't possible."""
    if not has("bwrap"):
        return []
    command = ["bwrap", "--dev-bind", "/", "/", "--die-with-parent", "--unshare-pid", "--proc", "/proc"]
    if Path("/dev/uinput").exists():
        command += ["--dev-bind", "/dev/null", "/dev/uinput"]
    home = Path.home()
    hidden = ["/dev/snd", f"/run/user/{os.getuid()}", "/tmp/.X11-unix"]
    hidden += [str(home / ".config/yap"), str(home / ".local/share/yap")]
    for folder in hidden:
        if Path(folder).is_dir():
            command += ["--tmpfs", folder]
    works = subprocess.run([*command, "true"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return command if works.returncode == 0 else []


def reenter(script: Path, args: list[str], timeout: float | None = None) -> int:
    """Runs `script` inside a new session and returns its exit code."""
    mode = pick_ui_mode()
    sandbox = _bwrap()
    if not sandbox and os.access("/dev/uinput", os.W_OK):
        raise SetupError("/dev/uinput is writable and bubblewrap can't hide it; "
                         "Yap would press keys in the real desktop")
    if not has("dbus-run-session"):
        raise SetupError("needs dbus-run-session")
    root = Path(tempfile.mkdtemp(prefix="yap-test-"))
    folders = {name: root / name for name in ("home", "config", "data", "cache", "state", "run", "tmp")}
    for folder in folders.values():
        folder.mkdir(mode=0o700)
    env = {
        "PATH": "/usr/bin:/bin:/usr/local/bin",
        "LANG": "C.UTF-8",
        "HOME": str(folders["home"]),
        "XDG_CONFIG_HOME": str(folders["config"]),
        "XDG_DATA_HOME": str(folders["data"]),
        "XDG_CACHE_HOME": str(folders["cache"]),
        "XDG_STATE_HOME": str(folders["state"]),
        "XDG_RUNTIME_DIR": str(folders["run"]),
        "TMPDIR": str(folders["tmp"]),
        INSIDE: json.dumps({"mode": mode, "sandbox": bool(sandbox), "root": str(root)}),
        # Everything is drawn by the CPU, so that results don't depend on the GPU.
        "QT_QUICK_BACKEND": "software",
        "LIBGL_ALWAYS_SOFTWARE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "NO_PROXY": "127.0.0.1,localhost",
        # dbus-broker can only start the AT-SPI2 registry with systemd, which isn't in here.
        "ATSPI_DBUS_IMPLEMENTATION": "dbus-daemon",
    }
    for name, value in os.environ.items():
        if name.startswith(("YAP_TEST_", "YAP_ASR_TEST_")) and name != INSIDE:
            env[name] = value
    # Installed launchers let the portal recognize Yap and the test's keyboard.
    launchers = folders["data"] / "applications"
    launchers.mkdir()
    # The portal ignores launchers whose program isn't installed.
    launcher = (REPO / f"linux/packaging/{APP_ID}.desktop").read_text()
    (launchers / f"{APP_ID}.desktop").write_text(launcher.replace("Exec=yap", "Exec=true"))
    (launchers / f"{KEYS_APP_ID}.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=Yap test keys\nExec=true\nNoDisplay=true\n"
    )
    # Without animations, to be faster and more predictable. Every profile has its own
    # $XDG_CONFIG_HOME, so this goes to the system-wide defaults.
    defaults = root / "xdg"
    defaults.mkdir()
    (defaults / "kdeglobals").write_text("[KDE]\nAnimationDurationFactor=0\n")
    env["XDG_CONFIG_DIRS"] = f"{defaults}:/etc/xdg"
    if mode == KWIN_MODE:
        env |= {
            "XDG_CURRENT_DESKTOP": "KDE", "KDE_FULL_SESSION": "true", "KDE_SESSION_VERSION": "6",
            # Needs /dev/dri, although the CPU does the drawing. Without it, KWin falls back to
            # QPainter, where windows get no more frames after the first and keep an old layout.
            "XDG_SESSION_TYPE": "wayland", "KWIN_COMPOSE": "O2",
            "KWIN_WAYLAND_NO_PERMISSION_CHECKS": "1",
        }
    else:
        env |= {"XDG_CURRENT_DESKTOP": "yap-test", "XDG_SESSION_TYPE": "x11"}
        if not has("xclip"):
            env["PATH"] = f"{HERE / 'shims'}:{env['PATH']}"
    log = root / "dbus.log"
    # Services started over D-Bus write to the bus's stderr, so the script gets the real one back.
    launch = 'exec 2>&9 9>&-; exec "$@"'
    command = [*sandbox, "dbus-run-session", "--", "sh", "-c", launch, "sh",
               "/usr/bin/python3", "-u", str(script), *args]
    # Whoever stops a run that takes too long only signals this process.
    previous = signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    try:
        with open(log, "wb") as errors:
            stderr = os.dup(2)
            try:
                os.dup2(stderr, 9)
                process = subprocess.Popen(command, env=env, stderr=errors, pass_fds=(9,),
                                           start_new_session=True)
            finally:
                os.close(stderr)
                os.close(9)
        try:
            return process.wait(timeout)
        finally:
            try:
                os.killpg(process.pid, signal.SIGTERM if process.poll() is None else signal.SIGKILL)
            except ProcessLookupError:
                pass
    finally:
        signal.signal(signal.SIGTERM, previous)
        if os.environ.get("YAP_TEST_KEEP"):
            print(f"kept {root}", file=sys.stderr)
        else:
            shutil.rmtree(root, ignore_errors=True)


def is_inside() -> bool:
    return INSIDE in os.environ


def wait_for(condition, timeout: float = 5.0, step: float = 0.02):
    """Returns the first true result of `condition`, or None."""
    deadline = time.monotonic() + timeout
    while True:
        result = condition()
        if result:
            return result
        if time.monotonic() >= deadline:
            return None
        time.sleep(step)


class Desktop:
    """The display, audio and accessibility services of a session. Use inside `reenter()`."""

    def __init__(self) -> None:
        # Shows where a run hangs, before whoever started it gives up.
        watchdog = float(os.environ.get("YAP_TEST_WATCHDOG_SECS", 0))
        if watchdog:
            faulthandler.dump_traceback_later(watchdog, exit=True)
        info = json.loads(os.environ[INSIDE])
        self.root = Path(info["root"])
        self.mode = info["mode"]
        self.sandboxed = info["sandbox"]
        self.is_kwin = self.mode == KWIN_MODE
        self.processes: list[subprocess.Popen] = []
        self.mic_module: str | None = None
        self.compositor = "none"
        if os.access("/dev/uinput", os.W_OK) and not Path("/dev/uinput").samefile("/dev/null") \
                and os.stat("/dev/uinput").st_rdev != os.stat("/dev/null").st_rdev:
            raise SetupError("/dev/uinput is reachable")

    def __enter__(self) -> "Desktop":
        try:
            self._start_kwin() if self.is_kwin else self._start_xvfb()
            self._start_accessibility()
        except BaseException:
            self.__exit__()
            raise
        return self

    def __exit__(self, *_) -> None:
        for process in reversed(self.processes):
            process.terminate()
        for process in self.processes:
            try:
                process.wait(3)
            except subprocess.TimeoutExpired:
                process.kill()

    @property
    def describe(self) -> dict:
        """Labels for reports. They say exactly which parts are real."""
        kwin = self.is_kwin
        return {
            "ui_mode": self.mode,
            "audio_mode": "pipewire_virtual_microphone" if kwin else "injected_wav",
            "display_backend": "kwin_wayland_virtual" if kwin else "xvfb",
            "compositor": self.compositor,
            "paste_path": "kde_remote_desktop_portal" if kwin else "portal_double_to_atspi_xtest",
            "clipboard_path": "ext_data_control" if kwin
            else ("xclip" if has("xclip") else "gtk_xclip_shim"),
            "sandbox": "bubblewrap" if self.sandboxed else "isolated_folders_only",
        }

    @property
    def report_mode(self) -> str:
        """The label that the release gate knows, see testing/README.md."""
        return "live_native" if self.is_kwin else "headless_ci_native"

    def spawn(self, name: str, *command: str, **options) -> subprocess.Popen:
        log = open(self.root / f"{name}.log", "ab")
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=log, stderr=log, **options)
        log.close()
        self.processes.append(process)
        return process

    def log_tail(self, name: str) -> str:
        path = self.root / f"{name}.log"
        return path.read_text(errors="replace")[-800:] if path.exists() else ""

    def _start_kwin(self) -> None:
        socket = Path(os.environ["XDG_RUNTIME_DIR"]) / "wayland-yap"
        self.spawn("kwin", "kwin_wayland", "--virtual", "--width", "1280", "--height", "900",
                   "--no-lockscreen", "--socket", socket.name)
        if not wait_for(socket.exists, 15):
            raise SetupError(f"kwin_wayland didn't start: {self.log_tail('kwin')}")
        os.environ |= {"WAYLAND_DISPLAY": socket.name, "QT_QPA_PLATFORM": "wayland", "GDK_BACKEND": "wayland"}
        self._share_environment()
        # Its D-Bus name comes after its socket.
        about = wait_for(self._kwin_information, 15, 0.1)
        if not about:
            raise SetupError(f"KWin isn't on D-Bus: {self.log_tail('kwin')}")
        self.compositor = "opengl" if "Compositing Type: OpenGL" in about else "qpainter"
        if self.compositor != "opengl":
            print("KWin has no GPU device (/dev/dri) and fell back to QPainter; checks of Yap's window "
                  "will fail, see testing/ui/linux/README.md", file=sys.stderr)
        self.spawn("pipewire", "pipewire")
        runtime = Path(os.environ["XDG_RUNTIME_DIR"])
        if not wait_for((runtime / "pipewire-0").exists):
            raise SetupError(f"PipeWire didn't start: {self.log_tail('pipewire')}")
        self.spawn("wireplumber", "wireplumber")
        self.spawn("pipewire-pulse", "pipewire-pulse")
        if not wait_for(lambda: self.pactl("info"), 10, 0.1):
            raise SetupError(f"no sound server: {self.log_tail('pipewire-pulse')}")
        for sink in (SPEAKERS, MOUTH):
            self.pactl("load-module", "module-null-sink", f"sink_name={sink}", "channel_map=mono")
        self.pactl("set-default-sink", SPEAKERS)
        self.plug_in_mic()

    @staticmethod
    def _kwin_information() -> str | None:
        try:
            return gdbus("org.kde.KWin", "/KWin", "org.kde.KWin.supportInformation")
        except SetupError:
            return None

    def _start_xvfb(self) -> None:
        read, write = os.pipe()
        self.spawn("xvfb", "Xvfb", "-displayfd", str(write), "-screen", "0", "1280x900x24",
                   "-nolisten", "tcp", pass_fds=(write,))
        os.close(write)
        with os.fdopen(read) as display:
            number = display.readline().strip()
        if not number:
            raise SetupError(f"Xvfb didn't start: {self.log_tail('xvfb')}")
        os.environ |= {"DISPLAY": f":{number}", "QT_QPA_PLATFORM": "xcb", "GDK_BACKEND": "x11"}
        os.environ.pop("WAYLAND_DISPLAY", None)
        self._share_environment()

    def _share_environment(self) -> None:
        os.environ |= {"QT_ACCESSIBILITY": "1", "QT_LINUX_ACCESSIBILITY_ALWAYS_ON": "1",
                       "ACCESSIBILITY_ENABLED": "1", "GTK_MODULES": "gail:atk-bridge"}
        subprocess.run(["dbus-update-activation-environment", "--all"], check=False,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def _start_accessibility(self) -> None:
        self.set_accessibility(True)
        # Apps that start before the registry never show up in it.
        address = gdbus("org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus.GetAddress").split("'")[1]
        subprocess.run(["gdbus", "call", "--address", address, "--dest", "org.a11y.atspi.Registry",
                        "--object-path", "/org/a11y/atspi/accessible/root",
                        "--method", "org.freedesktop.DBus.Peer.Ping"],
                       check=True, timeout=20, stdout=subprocess.DEVNULL)
        if self.is_kwin:
            # What the user would allow once in the portal's dialog.
            for app in (APP_ID, KEYS_APP_ID):
                self.set_portal_permission(app, True)
        else:
            ready = self.root / "portal.ready"
            self.spawn("portal", "/usr/bin/python3", str(HERE / "portal_double.py"), str(ready))
            if not wait_for(ready.exists, 10):
                raise SetupError(f"the test portal didn't start: {self.log_tail('portal')}")

    def set_accessibility(self, enabled: bool) -> None:
        gdbus("org.a11y.Bus", "/org/a11y/bus", "org.freedesktop.DBus.Properties.Set",
              "org.a11y.Status", "IsEnabled", f"<{str(enabled).lower()}>")

    def set_portal_permission(self, app: str, allowed: bool) -> None:
        store = "org.freedesktop.impl.portal.PermissionStore"
        gdbus(store, "/org/freedesktop/impl/portal/PermissionStore", f"{store}.SetPermission",
              "kde-authorized", "true", "remote-desktop", app, "['yes']" if allowed else "['no']")

    # Audio, only with KWin. Without PipeWire, Yap reads files by itself.

    @staticmethod
    def pactl(*args: str) -> str:
        done = subprocess.run(["pactl", *args], capture_output=True, text=True)
        return done.stdout.strip()

    def is_recording(self) -> bool:
        """Whether something records with pw-record, as Yap does. The virtual microphone itself also
        counts as a recording, of MOUTH."""
        return "pw-record" in self.pactl("list", "source-outputs")

    def plug_in_mic(self) -> None:
        self.mic_module = self.pactl(
            "load-module", "module-remap-source", f"master={MOUTH}.monitor",
            f"source_name={MIC}", "source_properties=device.description=Yap-Virtual-Microphone",
        )
        if not wait_for(lambda: MIC in self.pactl("list", "short", "sources")):
            raise SetupError("the virtual microphone didn't appear")
        self.pactl("set-default-source", MIC)

    def unplug_mic(self) -> None:
        self.pactl("unload-module", self.mic_module or "")
        self.mic_module = None

    def speak(self, wav: Path) -> subprocess.Popen:
        """Plays `wav` into the virtual microphone."""
        return subprocess.Popen(["pw-play", "--target", MOUTH, str(wav)],
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def gdbus(service: str, path: str, method: str, *args: str) -> str:
    done = subprocess.run(["gdbus", "call", "--session", "--dest", service, "--object-path", path,
                           "--method", method, *args], capture_output=True, text=True, timeout=30)
    if done.returncode:
        raise SetupError(f"{method}: {done.stderr.strip()}")
    return done.stdout.strip()
