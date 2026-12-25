# Yap platform parity

Use the same acceptance examples on every supported platform. Native controls,
shortcuts, model runtimes and permission prompts can differ. Document gaps and
platform limits where people get a different outcome. Add a column here when
adding a client.

| User journey | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Hold to dictate, lock hands-free, cancel, retry, paste last | Yes | Yes | KDE Plasma 6 (full). Other desktops bind `yap --toggle` |
| Select a microphone, hot-plug switch notice, mute output and optional cues | Yes (CoreAudio) | Yes (COM `IMMNotificationClient`) | Yes (PipeWire/PulseAudio event stream) |
| Choose a local recognizer and dictate offline | Cohere Transcribe 2.0 Nano, Underdog Bark 3.0, Parakeet Unified, Parakeet Ultra, Cohere Transcribe 2.0, or built-in Apple Speech (Core ML / FluidAudio) | Cohere Transcribe 2.0 Nano, Parakeet Ultra, Parakeet TDT v3, or Parakeet TDT v2 (ONNX Runtime) | Cohere Transcribe 2.0 Nano, Parakeet Ultra, Parakeet TDT v3, or Parakeet TDT v2 (ONNX Runtime) |
| Fall back automatically if the network fails | Configurable (built-in Apple Speech or downloaded model) | Configurable (any downloaded local model, or off) | Configurable (any downloaded local model, or off) |
| Local transcript cleanup (opt-in, cancellable download, removable) | Yes (Hex CleanupTagger v3 Core ML) | Yes (Hex CleanupTagger v3 ONNX) | Yes (Hex CleanupTagger v3 ONNX) |
| Adjust spacing and case using surrounding text | Accessibility | UI Automation | AT-SPI2 (when desktop accessibility is enabled) |
| Find a transcript with a partial query | Fuzzy search with highlights | Fuzzy search with highlights | Fuzzy search with highlights |
| History playback, export audio, keyboard nav & delete confirmation | Yes | Yes | Yes |
| Set shortcuts (capture, disable/reset) | In Yap | In Yap | In Yap on KDE Plasma 6 (`KGlobalAccel`). Other desktops use desktop bindings |
| Guided first run (checks + live test box) | Yes | Yes | Yes |
| Update from About & silent startup update notice | In-app installer (`.dmg`/`.zip`) + startup notice | In-app installer (Inno Setup) + startup notice | In-app self-update for user installs (`~/.local/bin`), `pkexec` helper for `/usr/local/bin`, package-manager notice for `/usr/bin` + startup notice |

## Platform limitations & remaining gaps

- **Built-in OS offline recognizer:** macOS ships Apple Speech built in so offline fallback works out of the box with zero downloads. Windows and Linux have no equivalent built-in recognizer, so offline transcription and automatic offline fallback require opting in to download one of the ONNX models in **Models** (local models never silently fall back to Yap Cloud).
- **Linux non-KDE desktops (GNOME Wayland, wlroots/Hyprland/Sway, X11):** Global shortcuts via `KGlobalAccel` and floating HUD overlays via `wlr-layer-shell` depend on compositor support. On GNOME Wayland and X11, users bind `yap --toggle` in desktop shortcuts (guided in Onboarding and Settings) and notifications + clipboard replace the layer-shell HUD.
- **Linux context-aware paste (AT-SPI2):** Reading surrounding text requires the desktop accessibility bus (`org.a11y.Status.IsEnabled`) to be enabled. KDE Plasma ships with accessibility off by default; Settings displays a clear notice when it is disabled and Yap fails open to raw paste without polling.
- **Linux distro-managed installs:** When Yap is installed under `/usr/bin` by a system package manager (e.g. Arch `PKGBUILD`), About directs the user to update through their package manager instead of self-overwriting system files.
- **Windows legacy Win32 controls & fallback UI:** UI Automation reads surrounding text from `TextPattern` controls; older Win32 Edit controls without `TextPattern` fail open to raw paste. The minimal Win32 fallback window (used only if `YapUI.exe` is missing) supports switching between Cloud and downloaded local models, while full model downloads and fuzzy highlights live in the native Direct2D companion (`YapUI.exe`).
- **macOS vs ONNX model lineup:** macOS uses Core ML models via FluidAudio (`Cohere Transcribe 2.0 Nano`, `Underdog Bark 3.0`, `Parakeet Unified`, `Parakeet Ultra`, `Cohere Transcribe 2.0`, `Apple Speech`). Windows and Linux use INT8 ONNX models via ONNX Runtime (`Cohere Transcribe 2.0 Nano`, `Parakeet Ultra`, `Parakeet TDT v3`, `Parakeet TDT v2`) with the shared `nemo128.onnx` preprocessor.

## Release checks

- Start with an existing configuration and a clean profile. Confirm that new
  downloads are opt-in, existing installs skip first-run onboarding, and
  unavailable features explain how to recover.
- Dictate “Let's meet on Tuesday, sorry, Wednesday.” With cleanup on, expect
  “Let's meet on Wednesday.” With it off, keep the recognizer's text. Compare
  the paste payload, Paste Last and History. Check that negations, flags and
  quantities survive. Repeat after restarting the app.
- Check on-device transcription (confirming zero network upload and that a
  missing local model never silently falls back to cloud) and automatic offline
  fallback when Yap Cloud is unreachable.
- Check cancellation, silence, retry, loss of network and an unavailable
  destination. Confirm that the clipboard and audio state are restored.
- Check context-aware spacing/capitalization (confirming History keeps the
  unmodified transcript), fuzzy search with highlights, first-run path,
  keyboard navigation, recording playback and export, updates, and small-window
  layout in each native client. Record what ran on device, what ran in CI and
  what remains unverified in the release PR.
