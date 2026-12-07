# fishpr-mac

Native macOS push-to-talk dictation — the macOS counterpart to [srafis/fishpr](https://github.com/srafis/fishpr).

Hold <kbd>⌃</kbd>+<kbd>Space</kbd> (or any shortcut you record, including single modifier keys like Right <kbd>⌥</kbd> or <kbd>Fn</kbd>), speak, release, and the text is pasted right where your cursor is.

## What it does

- **Hold to talk or press to toggle.** Switch anytime from the menu bar (**Shortcut Mode**) or the **Shortcuts** pane.
- **Record your own shortcuts.** Rebind **Push to talk** (supports key combos or single modifier keys like Right <kbd>⌥</kbd> / <kbd>Fn</kbd>) and **Paste last transcription** (`⌃⌥V` default) in **Open fishpr → Shortcuts**.
- **Floating HUD.** Bottom-center pill with live mic level bars while recording, spinner while transcribing, retry countdown on error / silence / cancel, and a copy card when no text field accepts the paste.
- **Pastes without touching your clipboard.** Uses `⌘V` with a transient/concealed pasteboard lease so clipboard managers (Raycast, Maccy, etc.) ignore it and your previous clipboard is restored afterward.
- **Esc to cancel.** Captured only while the HUD is on screen. Cancelling keeps the recording and offers a 3-second retry.
- **History.** Every transcription and its 16 kHz WAV recording are saved in `~/Library/Application Support/fishpr/history/` and browsable by day in **Open fishpr → History** (`Space` play/stop, `⌘C` copy, `⌘S` save recording, `Return` show in Finder, `Delete` delete).

## How it works

While you speak, 16 kHz mono PCM streams live over Google's WebChannel speech service (the same backend as `srafis/fishpr`), so the transcript lands in ~0.7 s after you release regardless of clip length. A local voice-activity check drops silent accidental presses.

## Build & Install

Requires macOS 14+ and Xcode Command Line Tools (`swift`).

```sh
./scripts/build-app.sh --install
open /Applications/fishpr.app
```

On first launch, grant **Microphone** and **Accessibility** (required for global shortcuts and pasting) in **Open fishpr → Shortcuts** (or **System Settings → Privacy & Security**).

## Tests

```sh
swift run FishprTests
```

## License

[MIT](LICENSE)
