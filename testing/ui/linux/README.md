# Linux test session

`testing/runners/linux_runner.py` runs every Linux suite inside the session that `session.py` starts.
Build Yap first: `QMAKE=/usr/bin/qmake6 cargo build --manifest-path linux/Cargo.toml --release`.

```sh
python3 testing/replay/run_replay.py      # or run_ui.py, run_faults.py, run_bench.py, run_soak.py
YAP_TEST_DISPLAY=xvfb python3 testing/replay/run_ui.py    # choose the display stack: kwin or xvfb
YAP_TEST_KEEP=1 ...                       # keep the session's folder with all logs
YAP_TEST_WATCHDOG_SECS=60 ...             # print where the runner is stuck after 60 s, and stop
```

To debug one scenario, start `testing/cloud_mock/server.py` and pass its address:

```sh
python3 testing/runners/linux_runner.py replay --only smart_context_paste \
    --cloud-url URL --control-url URL --output /tmp/replay.json
```

## What is real

| | `live_kwin_pipewire_atspi` | `xvfb_atspi_injected_audio` |
| --- | --- | --- |
| Report mode | `live_native` | `headless_ci_native` |
| Yap, its window, D-Bus, AT-SPI2, the editor | real | real |
| Display | `kwin_wayland --virtual` | Xvfb, no window manager |
| Microphone | PipeWire virtual source, played into with `pw-play` | WAV file, `YAP_TEST_AUDIO_WAV` |
| Shortcuts | key presses through KWin and KGlobalAccel | D-Bus test hook, labeled `simulated` |
| Pasting | KDE's RemoteDesktop portal, permission granted beforehand | `portal_double.py`, which presses keys with XTest |
| Clipboard restore | `ext-data-control` | **not supported by Yap on X11**, so reported as skipped |
| Muting other sound | PipeWire | no sound server, so reported as skipped |

The gate fails on skipped checks, so only the KWin stack can pass a release. Neither covers
`/dev/uinput` pasting, a physical microphone or GPU rendering. The HUD's buttons aren't in the
accessibility tree, so Retry and Copy are pressed through a test hook in both.

The soak and most faults use WAV files with KWin too, as playing thousands of clips takes hours. Their
`audio_mode` says so.

## CI

Yap's window needs Kirigami for Qt 6, which **Ubuntu 24.04 doesn't package**. On that runner, only
`faults`, `soak` without window cycles, and the scenarios without a window or clipboard check can pass. All
suites run live in an unprivileged Arch container (`container: archlinux:latest`) with these packages:

    qt6-base qt6-declarative kirigami qqc2-desktop-style pipewire pipewire-pulse pipewire-audio wireplumber
    wl-clipboard libnotify kwin xdg-desktop-portal xdg-desktop-portal-kde libpulse mesa at-spi2-core
    python-gobject gtk3 ttf-dejavu dbus git

- Run `setcap -r /usr/bin/kwin_wayland`, as containers lack the capability it asks for.
- Run the suites as a normal user, not as root.
- Pass a render device with `--device /dev/dri`. Hosted runners have no GPU; `sudo modprobe vgem` on the
  Ubuntu 24.04 Azure host provides a working `/dev/dri` render node for KWin OpenGL/llvmpipe compositing.

Under Xvfb, the packages are `xvfb dbus at-spi2-core python3-gi gir1.2-gtk-3.0 gir1.2-atspi-2.0 xclip
libglib2.0-bin fonts-dejavu-core`.

## Things that break if changed

- **`/dev/uinput` must stay hidden.** Yap prefers it for pasting, and it types into whatever the *real*
  desktop has in front. `session.py` masks it with bubblewrap, and refuses to run if it can't.
- **`ATSPI_DBUS_IMPLEMENTATION=dbus-daemon`**: dbus-broker can't start the AT-SPI2 registry without systemd.
  Apps then run but never appear in the tree.
- **KWin needs a render device in `/dev/dri`**, even though the CPU draws everything. Without one it falls
  back to its QPainter compositor, where a window gets no frames after the first: lists stay incomplete
  and controls report old positions. The report's `compositor` says which one ran.
- **The microphone is a remapped source.** WirePlumber doesn't link players to a null sink with
  `media.class=Audio/Source/Virtual`, which stays silent. The remap itself records all the time, so look
  for `pw-record` to tell whether Yap does.
- **Ctrl+F5 as the spare shortcut.** KWin's effects use Ctrl+F7 to F10.

## Benchmarks

With KWin, whole-app numbers come from outside Yap and without test hooks, except for the leak cycles.
That makes them comparable with releases that have no hooks: `bench --binary old/yap`. Such a binary is
copied, and the speech and release addresses in the copy are replaced with the mock server's.
`components` comes from `yap --bench-components` and is empty for old versions.
