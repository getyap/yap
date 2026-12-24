# Changelog

All notable changes to Yap across macOS, Windows, and Linux are documented here.

## v0.9.0

### macOS, Windows and Linux

- **Full cross-platform feature parity:** Brought Windows and Linux up to parity with macOS, including the **Models** tab with on-device transcription models and automatic offline fallback, cursor-context smart spacing & capitalization, rich clipboard preservation, onboarding, and History search/playback/export polish.
- **Performance, memory, and storage optimizations:** Reduced idle CPU/wakeups/threads, shrunk recording storage by ~75% (AAC `.m4a` on macOS, IMA ADPCM on Windows and Linux with standard PCM WAV export), and sped up startup, history listing, fuzzy search, and release-to-paste latency across all three platforms.
- **Reliability fixes caught by cross-platform automation:**
  - **macOS:** Guarded against another app modifying the clipboard right before paste (showing the Copy Offer card instead of pasting foreign text), and normalized dotted clock times (`10.30` → `10:30`) to match Rust cleanup.
  - **Linux:** Fixed `Esc` cancellation while holding `Ctrl+Space`, and decoded stored IMA ADPCM recordings to standard PCM WAV on **Save Recording As…**.
- **3-OS testing & enforceable release gates:** Added repeatable whole-app benchmarks, deterministic cross-platform E2E replay, native UI automation (macOS AX/XCUITest, Linux KWin/PipeWire/AT-SPI2, Windows WinUI 3 UIA), soak tests, fault injection, and a 3-platform release gate that blocks publication unless every suite passes on macOS, Linux, and Windows.

Written by Gemini 4 Neon (High) in Antigravity, running inside T3 Code.

## v0.8.0

### macOS

- **Tiered on-device transcription models:** Choose from a full lineup of local Core ML models in **Models** so you can balance download size, speed, language coverage, and accuracy—with audio that never leaves your Mac:
  - **Cohere Transcribe 2.0 Nano** (~530 MB · Recommended · 14 languages · Q8 Core ML)
  - **Underdog Bark 3.0** (~435 MB · Compact English · Neural Engine)
  - **Parakeet Unified** (~610 MB · Fastest English · INT8 Core ML)
  - **Parakeet Ultra** (~632 MB · 25 European languages)
  - **Cohere Transcribe 2.0** (~4.3 GB · Highest accuracy · 14 languages)
  - **Apple Speech** (Built-in · 0 MB)
- Each downloaded model manages its own download, cancel, and delete lifecycle, keeps only one model loaded in memory at a time, and unloads after 10 minutes idle.

### macOS, Windows and Linux

- **Reliable spoken self-corrections (Hex schema-3 runtime):** Replaced the simplified cleanup decoder with a full port of Hex's MIT-licensed schema-3 runtime across macOS, Windows, and Linux—using all 5 model outputs (15-state action CRF, 11-state BIO span CRF, seam punctuation repair, casing, and closed-grammar ITN) plus Hex's contextual safety rules.
- Spoken corrections involving numbers, clock times, days, and filler `"like"` (such as *"at 5? No, 6 p.m."*, *"at like 5 pm, I mean uh sorry 6 pm"*, and *"in five no like ten minutes"*) now resolve cleanly without breaking protected speech.

Written by Gemini 4 Neon (High) in Antigravity, running inside T3 Code.

## v0.7.0

### macOS, Windows and Linux

- **Keep the correction you meant.** Say “Let's meet on Tuesday, sorry, Wednesday” and Yap can paste “Let's meet on Wednesday.” Cleanup also removes fillers like “um” and “uh” before saving to History. It's optional, designed for English and runs locally using [Hex CleanupTagger](https://github.com/anomalyco/hex/releases/tag/model-cleanup-tagger-3).
- Turn on **Clean up dictation** in **Models** on macOS (30 MB) or **Settings** on Windows and Linux (27 MB). Windows and Linux still use Yap Cloud for speech recognition. On macOS, cleanup works with cloud and on-device speech recognition.

### macOS

- Yap stays responsive when a microphone takes too long to open.

Written by GPT-6.3 Astra (medium) in Codex, running inside T3 Code.

## v0.6.0

### macOS
- **Models tab with on-device transcription:** Pick Yap Cloud (free, the default) or download Parakeet Ultra (632 MB, 25 European languages) and dictate with audio that never leaves your Mac. It runs on the Neural Engine, transcribes a minute of speech in under 0.2 s, and frees its memory after 10 minutes idle. Downloaded models get the same "…" menu as History rows (Show in Finder, About, Delete).
- **Choose your offline fallback:** When Yap Cloud can't be reached, Yap uses the model you pick under Models → Offline (Apple Speech by default, or Parakeet Ultra once downloaded). This replaces the old Settings toggle.
- **Settings… and Check for Updates… open on the right tab** the first time the window opens, instead of always showing History.

## v0.5.4

### macOS
- **History looks like v0.5.2 again:** Rows are the original SwiftUI design (wrapped text up to 4 lines, actions pinned right, subtle dividers) hosted inside the fast native `NSTableView` list, so scrolling keeps v0.5.3's performance. Hover follows the cursor while scrolling instead of leaving rows highlighted, and dragging a row lifts the tile from where you grabbed it.
- **Fuzzy History search:** Search tolerates typos and skipped letters (`shorcut` finds "shortcut") and highlights the matched characters, Find-style.
- **Steady About screen:** Checking for updates no longer nudges the layout below the button.

## v0.5.3

### macOS
- **Native AppKit `NSTableView` History list:** Replaced SwiftUI `List` (whose internal 24 pt height estimate caused +66% document-height drift, backward scrollbar jumps, and 76 ms p95 stalls on large histories) with a view-based `NSTableView` using precomputed cached row heights (`usesAutomaticRowHeights = false`) and pure `NSTableCellView` recycling (`0.15 ms` p95 scroll step latency, zero backward scrollbar jumps).
- **Off-main-thread History reloads & scroll anchoring:** Gated directory reloads on modification time and moved disk reads off `@MainActor`, preserving the first visible transcript and pixel offset across inserts, deletes, and window resizes; keyboard selection now starts from the visible viewport instead of jumping to row 0.
- **Reliable menu bar show/hide & Command-drag removal:** Replaced `isVisible`-only toggling + `autosaveName` with clean `NSStatusBar.system.removeStatusItem` / fresh creation on toggle (clearing stale macOS ControlCenter `VisibleCC` defaults), so Command-dragging the icon off and turning **Show in menu bar** back on in Settings always works immediately.

### Windows & Linux
- **Scroll anchor preservation:** Incremental in-place list updates on single-item prepend/delete in WinUI 3 (`MainWindow.xaml.cs`) and Qt 6 QML (`HistoryPage.qml`) keep your scroll position intact instead of resetting to the top.

## v0.5.2

### Shortcuts & Hotkeys (All Platforms)
- **macOS:** Added full multi-modifier chord support (`⌃⌥`, `⌃⇧`, etc.) in both the Settings shortcut recorder (with live modifier preview and either release order) and global event tap; tracked side-specific modifier flags (`NX_DEVICE*`) so holding both sides of a modifier never masks a release; paired consumed key-downs with their releases; required an active hold before mid-hold modifier lock-in; cancelled recording on window focus loss; normalized legacy Globe (`179`) bindings on migration.
- **Windows:** Replaced WinUI routed key capture with a focused-window `WH_KEYBOARD_LL` recorder so `Alt` system keys record reliably and AltGr's synthetic Left Ctrl (`scan 0x21D`) is filtered; fixed stale-only modifier reconciliation in the global hook; made modifier-only Hands-Free chords commit on first clean release so normal shortcuts like `Ctrl+Shift+T` pass through untouched; kept consumed key-ups paired with presses.
- **Linux (KDE Wayland):** Normalized modifier-only chord labels (`Ctrl+Alt`, `Ctrl+Shift`, `Meta`), locked Push-to-Talk to press-time mode, required paired press+release for Paste Last, ensured dynamic `Esc` grab cleans up cleanly on shutdown, and made Push-to-Talk finish active Hands-Free dictation.

### History Performance (All Platforms)
- **macOS:** Eliminated severe large-history scrolling lag by caching `DateFormatter`s and per-day headers, caching flat grouped rows on `AppViewModel`, moving row hover to local view state (0 VM invalidations during scroll), switching from `ScrollView + LazyVStack` to native `NSTableView`-backed `List` cell recycling, and suppressing no-op 1s audio device updates (`467 ms` → `2.4 ms` grouping; `9.3 s` → `0 ms` over 20 scroll hovers).
- **Windows:** Replaced non-virtualized `ScrollViewer + StackPanel` with a virtualized WinUI 3 `ListView` + `DataTemplateSelector`, precomputed `has_audio` in Rust's `read_dir` pass (eliminating per-row UI-thread `File.Exists` calls), updated Copy/Play icons in O(1) via `INotifyPropertyChanged`, and created `...` `MenuFlyout`s on demand.
- **Linux:** Enabled Qt 6 `ListView` `reuseItems: true` (`521 ms` → `20 ms` across 150 scroll jumps), cached parsed search entries with batched `ListModel.append`, replaced full-directory scans in Copy/Play/Save with O(1) `HistoryStore::get_in` (`15.4 ms` → `0.01 ms`), and gated config reloads on file mtime.

### UI Polish
- **macOS:** Enabled native Command-drag menu bar icon removal (`NSStatusItem.behavior = .removalAllowed`) and added a **Show in menu bar** toggle under Settings → System synced via KVO.
- **All platforms:** Replaced the `"Recheck"` text button next to `"You're up to date"` in About with a compact refresh icon button, and made `"MIT License"` a subtle clickable link to the repository `LICENSE`.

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
