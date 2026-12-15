# Yap platform parity

Use the same acceptance examples on every supported platform. Native controls,
shortcuts and permission prompts can differ. Document gaps where people get a
different outcome. Add a column here when adding a client.

| User journey | macOS | Windows | Linux |
| --- | --- | --- | --- |
| Hold to dictate, lock hands-free, cancel, retry, paste last | Yes | Yes | KDE Plasma 6. Other desktops can bind the toggle command |
| Select a microphone, mute output and play optional cues | Yes | Yes | Yes |
| Choose a local recognizer and dictate offline | Cohere Transcribe 2.0 Nano, Underdog Bark 3.0, Parakeet Unified, Parakeet Ultra, Cohere Transcribe 2.0, or Apple Speech | Cloud only | Cloud only |
| Fall back automatically if the network fails | Configurable | No | No |
| Adjust spacing and case using surrounding text | Accessibility | UI Automation | No |
| Find a transcript with a partial query | Fuzzy search with highlights | Substring | Substring |
| Set shortcuts | In Yap | In Yap | KDE System Settings or desktop bindings |
| Guided first run | Yes | Yes | Setup instructions in the README |
| Update from About | In-app installer | In-app installer | Opens the release page |

## Release checks

- Start with an existing configuration and a clean profile. Confirm that new
  downloads are opt-in and unavailable features explain how to recover.
- Dictate “Let's meet on Tuesday, sorry, Wednesday.” With cleanup on, expect
  “Let's meet on Wednesday.” With it off, keep the recognizer's text. Compare
  the paste payload, Paste Last and History. Check that negations, flags and
  quantities survive. Repeat after restarting the app.
- Check cancellation, silence, retry, loss of network and an unavailable
  destination. Confirm that the clipboard and audio state are restored.
- Check the first-run path, keyboard navigation, search, recording playback,
  updates and small-window layout in each native client. Record what ran on
  device, what ran in CI and what remains unverified in the release PR.
