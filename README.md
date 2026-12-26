# Yap

Lightweight native macOS, Windows & Linux dictation app written in pure Swift/AppKit (macOS), Rust/Win32 + WinUI 3 (Windows), and Rust/Wayland + Qt6/Kirigami (Linux / KDE Plasma 6) — built as a fast, zero-Electron replacement for Wispr Flow.

Hold <kbd>Fn</kbd> on macOS, <kbd>Right Ctrl</kbd> on Windows, or <kbd>Ctrl+Space</kbd> on Linux (or any combo you bind) to dictate, release to paste at your cursor—or tap your hands-free shortcut (`Fn+Space` / `Ctrl+Space` / `Ctrl+Shift+Space`) to lock in without dropping a word.

## Features

Yap does the same job on macOS, Windows and Linux. [Platform parity](PLATFORM-PARITY.md) lists where they differ, including what works outside KDE Plasma 6 on Linux.

- **Push-to-talk and hands-free shortcuts.** Bind one shortcut to hold and one to toggle. The defaults are `Fn` and `Fn+Space` on macOS, `Right Ctrl` and `Ctrl+Space` on Windows, and `Ctrl+Space` and `Ctrl+Shift+Space` on Linux. Combos and solo modifier keys both work, and ordinary shortcuts still pass through.
- **Lock in mid-hold.** Press the hands-free shortcut while you're holding push-to-talk, and recording carries on without a gap. Press either shortcut or the HUD's stop button to finish and paste.
- **Minimal floating HUD.** A pill at the bottom of the screen shows a live waveform while you record and a spinner while Yap transcribes. It offers Retry after an error or silence, a copy card when there's no text field to paste into, and a `"Using <Mic>"` notice when the microphone changes.
- **Microphone picker.** Pin any input device in **Settings**, so Bluetooth headphones stay in stereo instead of dropping to call quality. Yap uses CoreAudio on macOS, WASAPI on Windows and PipeWire on Linux.
- **Smart spacing and capitalization.** Yap reads the text around your cursor to add missing spaces and lowercase mid-sentence continuations, while keeping `I`, acronyms and `PascalCase`. It uses Accessibility on macOS, UI Automation on Windows and AT-SPI2 on Linux.
- **Clipboard-safe pasting.** Yap restores what you had copied and asks clipboard managers, including Windows Clipboard History and Klipper, to skip the dictation.
- **Media muting and optional chimes.** System sound is muted while you dictate, then put back as it was. Start and stop chimes are off by default.
- **Cloud or on-device models.** Yap Cloud is the default: free, multilingual, and about 0.7–1.0 s from release to text. Or download a model in **Models**, and your audio never leaves your computer. A local model never falls back to the cloud. Yap keeps one model loaded at a time and frees it after 10 minutes idle.

  | Model | macOS (Core ML) | Windows & Linux (ONNX Runtime) | Languages |
  | --- | ---: | ---: | --- |
  | **Underdog Bark 3.0** (recommended on macOS) | 435 MB | – | English |
  | **Parakeet Ultra** (recommended on Windows & Linux) | 632 MB | 668 MB | 25 European |
  | **Parakeet Unified** (fastest) | 610 MB | – | English |
  | **Cohere Transcribe 2.0 Nano** (best for longer clips) | 454 MB | 489 MB | 14 |
  | **Cohere Transcribe 2.0** (highest accuracy, 16 GB+ RAM) | 4.3 GB | – | 14 |
  | **Apple Speech** (lower accuracy) | Built in | – | Varies |
  | **Parakeet TDT v3** | – | 660 MB | 25 European |
  | **Parakeet TDT v2** | – | 646 MB | English |

- **Automatic offline fallback.** When Yap Cloud is unreachable, Yap can switch to the on-device model you choose in **Models**. macOS uses Apple Speech by default. Windows and Linux need a downloaded model first.
- **Spoken corrections.** Turn on **Models → Clean up dictation** to remove fillers and keep the correction you meant: “Let's meet on Tuesday, sorry, Wednesday” becomes “Let's meet on Wednesday.” It downloads [Hex CleanupTagger v3.1](https://github.com/anomalyco/hex/releases/tag/model-cleanup-tagger-3) (Apache-2.0; 30 MB on macOS, 27 MB on Windows and Linux) and runs locally with any speech model. It's designed for English and can miss corrections. If cleanup fails, Yap keeps the original transcript.
- **Searchable history.** Every transcript is saved with its recording. Search tolerates typos and highlights matches, and you can play, copy, export or delete any entry from the keyboard. Recordings are stored as AAC on macOS and IMA ADPCM on Windows and Linux, then exported as M4A or PCM WAV. Files stay on your computer:
  - macOS: `~/Library/Application Support/Yap/history/`
  - Windows: `%APPDATA%\Yap\history\`
  - Linux: `~/.config/yap/history/`
- **Built-in updates.** Yap checks GitHub Releases at startup and from **About**, then installs the update from inside the app. Linux packages installed under `/usr/bin` update through your package manager.

## Benchmarks vs Wispr Flow

Yap v0.6.0 and Wispr Flow, measured live on the same Apple M4 MacBook (16 GB unified memory, macOS 27.3) using `du -sk`, macOS `footprint` (Activity Monitor physical memory metric), and `ps -M` after 15 s steady-state idle, using Yap Cloud (an on-device model adds its download, 632 MB for Parakeet Ultra):

| Metric | Wispr Flow | Yap | Delta |
| --- | ---: | ---: | ---: |
| **Stack** | Electron + Chromium + Swift | Native Swift / AppKit | No Chromium |
| **App bundle (`/Applications`)** | 616.3 MB (1,145 files) | **5.5 MB** (9 files) | **112× smaller** |
| **Total disk (App + Support + Cache)** | 872.5 MB (1,729 files) | **8.7 MB** (35 files) | **100× smaller** |
| **Physical RAM (steady state)** | 871 MB | **24 MB** | **36× less RAM** |
| **Resident RAM (RSS, all processes)** | 1,391 MB | **83 MB** | **16.8× less RSS** |
| **Cold launch to ready** | 1,782 ms | **158 ms** | **11.3× faster** |
| **Running processes** | 12 (5 renderers, 4 helpers) | **1** | **12× fewer** |
| **OS threads** | 221 | **6** | **37× fewer** |
| **Idle CPU (5 s avg, 15 s settled)** | 15.7% | **0.2%** | **78.5× lower** |

Yap's total disk is an earlier reading plus the later growth in app size, not a fresh measurement.

### Yap v0.9.0 on each platform

CI measurements from the [v0.9.0 test gate](https://github.com/getyap/yap/pull/32), idle with no window open:

| Metric | macOS | Windows | Linux |
| --- | ---: | ---: | ---: |
| **Idle memory (RSS)** | 68 MB | 17 MB | 43 MB |
| **Idle CPU** | 0% | 0% | 0% |
| **Idle wakeups** | 0/s | 0/s | 0/s |
| **Threads** | 5 | 10 | 4 |
| **Release to paste, median\*** | 101 ms | 38 ms | 105 ms |
| **10 s of saved audio** | 35 KB | 81 KB | 81 KB |

\* Yap's own share, timed against a local test server. It leaves out network and speech recognition.

A release is published only after 120 automated checks pass across the three platforms. [Testing Yap](testing/README.md) explains what they cover.

## Install

### From GitHub Releases

- **macOS:** Download `yap-vX.Y.Z.dmg` from [Releases](https://github.com/getyap/yap/releases), drag `Yap.app` to **Applications**, and launch it.
- **Windows (10/11 x64):** Download `yap-vX.Y.Z-windows-x64-setup.exe` (per-user installer, no admin required) from [Releases](https://github.com/getyap/yap/releases). Default shortcuts are **Right Ctrl** (push-to-talk), **Ctrl+Space** (hands-free / mid-hold lock-in), and **Ctrl+Alt+V** (paste last).
- **Linux (KDE Plasma 6 Wayland & compatible desktops, x86_64):**
  ```sh
  curl -fsSL https://raw.githubusercontent.com/getyap/yap/main/linux/install.sh | bash
  ```
  Or download `yap-vX.Y.Z-linux-x86_64.tar.gz` from [Releases](https://github.com/getyap/yap/releases) (Arch users can also build with `linux/packaging/arch/PKGBUILD`). Default KDE shortcuts are **Ctrl+Space** (push-to-talk), **Ctrl+Shift+Space** (hands-free / mid-hold lock-in), **Ctrl+Alt+V** (paste last), and **Esc** (cancel/dismiss while HUD is visible), all customizable in **System Settings → Shortcuts → Yap**. On non-KDE desktops, bind `yap --toggle` in your desktop's shortcut settings.

### Build from source

#### macOS

Requires macOS 14+ and Xcode Command Line Tools (`swift`).

```sh
./scripts/build-app.sh --install
open /Applications/Yap.app
```

On first launch, grant **Microphone** and **Accessibility** (required for global shortcuts, smart cursor context, and pasting) in **Open Yap → Settings**.

#### Windows

Requires Windows 10/11 (x64), Rust (`rustup` / `cargo`, MSVC toolchain), and .NET 8 SDK (for the WinUI 3 Settings/History/Onboarding UI).

```powershell
cargo build --manifest-path windows/Cargo.toml --release
dotnet publish windows/YapUI/YapUI.csproj -c Release -r win-x64 -o windows/target/release/ui
.\windows\target\release\yap.exe
```

Optional installer (requires Inno Setup 6):

```powershell
dotnet publish windows/YapUI/YapUI.csproj -c Release -r win-x64 -o windows/YapUI/publish
./scripts/stage-windows-runtime.ps1
iscc /DAppVersion=0.9.0 scripts\yap-installer.iss
```

#### Linux (KDE Plasma 6 Wayland)

Requires PipeWire (`pw-record`, `pw-play`, `pactl`), `wl-clipboard`, Qt6 + Kirigami (`qt6-base`, `qt6-declarative`, `kirigami`, `qqc2-desktop-style`), and Rust (`cargo`).

```sh
cargo build --manifest-path linux/Cargo.toml --release
./linux/install.sh --local ./linux/target/release/yap
```

## Releases & Notarization

```sh
# Build dist/yap-macos.zip (auto-updater) and dist/yap-v0.9.0.dmg
./scripts/release.sh 0.9.0

# Optional: notarize with Developer ID + publish to GitHub Releases
YAP_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
YAP_NOTARY_PROFILE="yap-notary" \
  ./scripts/release.sh 0.9.0 --notarize --publish
```

Pushing a `v*` tag also triggers [.github/workflows/release.yml](.github/workflows/release.yml) to test, package, optionally notarize (if Apple signing secrets are configured), and publish a GitHub Release automatically.

## Tests

```sh
# macOS
swift run YapTests

# Shared Rust core
cargo test --manifest-path crates/yap-core/Cargo.toml

# Windows
cargo test --manifest-path windows/Cargo.toml

# Linux
cargo test --manifest-path linux/Cargo.toml
```

## License

[MIT](LICENSE)
