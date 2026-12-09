# Changelog

All notable changes to Yap across macOS, Windows, and Linux are documented here.

## v0.5.1

### macOS
- **Crisp unclipped app icon in About & Onboarding:** Removed the redundant SwiftUI `RoundedRectangle` clip mask that sliced across the Tahoe Liquid Glass squircle rim, and replaced legacy `NSImage.lockFocus()` cropping with a full-resolution `CGImage` crop preserving the soft anti-aliased edge.
- **DMG-only macOS releases & self-updater:** Updated `UpdateChecker` to mount and install directly from `yap-vX.Y.Z.dmg` (`hdiutil` + `ditto`), eliminating the duplicate `yap-macos.zip` asset from GitHub Releases so each release ships exactly one clean artifact per platform (`.dmg`, `.exe`, `.tar.gz`).

## v0.5.0

### Linux (KDE Plasma 6 Wayland & compatible desktops)
- **First native Linux release (`yap-v0.5.0-linux-x86_64.tar.gz`)** — Rust/Wayland daemon + native Qt6/Kirigami UI, sharing the cross-platform `crates/yap-core` engine with Windows.
- **KDE Plasma global shortcuts (`KGlobalAccel`)** — `Ctrl+Space` (push-to-talk or toggle), `Ctrl+Shift+Space` (hands-free / mid-hold lock-in), `Ctrl+Alt+V` (paste last), and dynamic `Esc` (cancel/dismiss only while the HUD is visible), customizable in **System Settings → Shortcuts → Yap**. Non-KDE desktops fall back cleanly to `yap --toggle`.
- **Floating Wayland HUD (`wlr-layer-shell`)** — shares `yap-core`'s Wispr-Flow-style vector HUD (waveform pill, hands-free Cancel/Stop buttons, spinner, Retry/Cancelled pills, Copy Offer card, and `"Using <Mic>"` notice pill) with crisp `ab_glyph` text rendering.
- **Clipboard-safe pasting & PipeWire audio** — Wayland `ext-data-control` clipboard lease (with Klipper secret hint so clipboard history stays clean), silent `/dev/uinput` virtual keyboard paste with XDG RemoteDesktop portal fallback, PipeWire microphone picker, automatic media muting while dictating, and optional start/stop chimes.
- **Native 3-page Kirigami window** — **History** (live search, playback, copy, save audio, delete confirmation), **Settings** (live D-Bus sync with the daemon, autostart toggle), and **About** (live GitHub Releases update checker).
- **Installer & packaging** — one-line `linux/install.sh`, `.desktop` entry, `/dev/uinput` udev rule, and Arch Linux `PKGBUILD`.

### Architecture & CI
- Promoted shared Rust core (`GoogleSpeechSession`, HUD vector renderer, history store, audio VAD/level utils, synthesized chimes) to `crates/yap-core/`.
- Added Linux CI (`.github/workflows/linux-ci.yml`) and 3-platform atomic GitHub Releases (`build-macos` + `build-windows` + `build-linux` → `publish-release`).

## v0.4.5
- **Windows:** Added multi-modifier chord shortcuts (`Ctrl+Shift`, `Ctrl+Alt`, `Alt+Shift`, etc.) for Push-to-Talk and Hands-Free with chord collision protection and mid-hold lock-in.
- **CI:** Switched GitHub Releases to an atomic multi-job publish step so releases only appear once every platform build succeeds.

## v0.4.4
- **macOS:** Switched release builds to `macos-26` with an `SDK >= 26.0` build guardrail so native Tahoe Liquid Glass chrome stays enabled on every CI build.
- **macOS:** Signed CI releases with Developer certificate so 1-click in-app updates preserve Microphone and Accessibility permissions.

## v0.4.3
- **Windows:** Pre-warmed hidden WinUI 3 companion window with `PublishReadyToRun` and DWM cloaking, cutting taskbar open latency from `581 ms` to `33 ms` with zero black flash and `~36 MB` idle RAM.

## v0.4.2
- **Windows:** Fixed destructive red Delete button styling in History dialog, `SelectorBar` drag-away muted state, native Fluent About buttons, and `...` context menu closing every 2.5 s.
- **macOS & Windows:** Fixed updater to require a matching platform asset before advertising an update and bypassed HTTP cache so `Recheck` always queries GitHub live.

## v0.4.1
- **Windows:** Fixed delayed-render clipboard paste reliability (`SetClipboardData` + ownership check) and added rotating log file at `%APPDATA%\Yap\yap.log`.
- **All platforms:** Deployed native Liquid Glass Yap icon across macOS, Windows, HUD offer cards, and website.
