# Yap

Lightweight native macOS & Windows dictation app written in pure Swift/AppKit (macOS) and Rust/Win32 + WinUI 3 (Windows) — built as a fast, zero-Electron replacement for Wispr Flow.

Hold <kbd>Fn</kbd> on macOS or <kbd>Right Ctrl</kbd> on Windows (or any combo you bind) to dictate, release to paste at your cursor—or tap your hands-free shortcut mid-hold to lock in without dropping a word.

## Features

- **Dual Push-to-Talk & Hands-Free shortcuts.** Bind independent **Push to talk (hold)** (`Fn` default) and **Hands-free (toggle)** (`Fn+Space` default) shortcuts—supporting combos or solo modifier keys (`Fn`, `Right ⌥`, etc.) with chord protection so normal shortcuts (`⌥+Tab`, `Fn+Delete`) never misfire.
- **Seamless mid-hold lock-in.** When Hands-free extends Push to talk (e.g. `Fn` → `Fn+Space`, or `Fn+Space` → `+⌃`), pressing the extra key mid-hold locks into hands-free without interrupting audio. Press either shortcut (or click the HUD stop button) to finish and paste.
- **Minimal floating HUD.** Bottom-center pill with live waveform bars while recording, cancel/stop buttons in hands-free mode, conic spinner while transcribing, retry pill on error/silence/cancel, copy card when no text field accepts the paste, and a `"Using <Mic>"` mini pill whenever the active microphone changes.
- **Microphone picker (no AirPods HFP drops).** Pin any input device from **Settings → Audio & Dictation** or the menu bar; binds directly via CoreAudio so Bluetooth headphones stay in high-quality output mode.
- **Cursor-context smart spacing & capitalization.** Reads surrounding text via Accessibility to insert missing leading/trailing spaces and lowercase mid-sentence continuations (while preserving `I`, `I'm`, acronyms, and `PascalCase`).
- **Clipboard-safe pasting.** Synthesizes `⌘V` using a lazy transient/concealed pasteboard lease so clipboard managers ignore dictation text and your prior clipboard is restored afterward.
- **Media auto-muting & optional audio cues.** Mutes system output while dictating and restores prior mute/volume state afterward (never unmuting if you were already muted). Subtle synthesized start/stop chimes are available in Settings (off by default).
- **Automatic offline fallback.** Streams 16 kHz mono PCM over Google's multilingual WebChannel speech service (~0.7–1.0 s post-release latency), falling back automatically to macOS's built-in on-device Apple Speech recognizer when offline.
- **Searchable history.** Every transcription and 16 kHz WAV clip is saved in `~/Library/Application Support/Yap/history/`, with instant search, playback (`Space`), copy (`⌘C`), save (`⌘S`), Reveal in Finder (`Return`), and delete (`Delete`).
- **Native GitHub Releases updater.** Check for updates from **Settings** or the menu bar to download, swap, and relaunch `Yap.app` with zero third-party frameworks.

## Benchmarks vs Wispr Flow

Measured live on the same Apple M4 MacBook (16 GB unified memory, macOS 27.3) using `du -sk`, macOS `footprint` (Activity Monitor physical memory metric), and `ps -M` after 15 s steady-state idle:

| Metric | Wispr Flow | Yap | Delta |
| --- | ---: | ---: | ---: |
| **Stack** | Electron + Chromium + Swift | Native Swift / AppKit | No Chromium |
| **App bundle (`/Applications`)** | 616.3 MB (1,145 files) | **3.5 MB** (7 files) | **177× smaller** |
| **Total disk (App + Support + Cache)** | 872.5 MB (1,729 files) | **6.7 MB** (33 files) | **130× smaller** |
| **Physical RAM (steady state)** | 871 MB | **24 MB** | **36× less RAM** |
| **Resident RAM (RSS, all processes)** | 1,391 MB | **83 MB** | **16.8× less RSS** |
| **Cold launch to ready** | 1,782 ms | **158 ms** | **11.3× faster** |
| **Running processes** | 12 (5 renderers, 4 helpers) | **1** | **12× fewer** |
| **OS threads** | 221 | **6** | **37× fewer** |
| **Idle CPU (5 s avg, 15 s settled)** | 15.7% | **0.2%** | **79× lower** |

## Install

### From GitHub Releases

- **macOS:** Download `yap-vX.Y.Z.dmg` from [Releases](https://github.com/mohiwalla/yap/releases), drag `Yap.app` to **Applications**, and launch it.
- **Windows (10/11 x64):** Download `yap-vX.Y.Z-windows-x64-setup.exe` (per-user installer, no admin required) or standalone `yap-windows-x64.exe` from [Releases](https://github.com/mohiwalla/yap/releases). Default shortcuts are **Right Ctrl** (push-to-talk), **Ctrl+Space** (hands-free / mid-hold lock-in), and **Ctrl+Alt+V** (paste last).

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
iscc /DAppVersion=0.4.0 scripts\yap-installer.iss
```

## Releases & Notarization

```sh
# Build dist/yap-macos.zip (auto-updater) and dist/yap-v0.4.0.dmg
./scripts/release.sh 0.4.0

# Optional: notarize with Developer ID + publish to GitHub Releases
YAP_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" \
YAP_NOTARY_PROFILE="yap-notary" \
  ./scripts/release.sh 0.4.0 --notarize --publish
```

Pushing a `v*` tag also triggers [.github/workflows/release.yml](.github/workflows/release.yml) to test, package, optionally notarize (if Apple signing secrets are configured), and publish a GitHub Release automatically.

## Tests

```sh
# macOS
swift run YapTests

# Windows / cross-platform Rust core
cargo test --manifest-path windows/Cargo.toml
```

## License

[MIT](LICENSE)
