export const VERSION = "v0.9.0"
export const REPO_URL = "https://github.com/getyap/yap"
export const RELEASE_URL = `${REPO_URL}/releases/tag/${VERSION}`
const DOWNLOAD_BASE = `${REPO_URL}/releases/download/${VERSION}`

export type Platform = "macos" | "windows" | "linux"

export type PlatformWorkflow = {
  hold: string[]
  lockPrefix: string
  lockKeys: string[]
  finish: string[]
}

export type PlatformInfo = {
  id: Platform
  label: string
  downloadUrl: string
  downloadLabel: string
  size: string
  requirements: string
  memory: string
  shortcuts: { keys: string[]; label: string }[]
  workflow: PlatformWorkflow
  steps: string
  commands: { label: string; command: string }[]
}

export const PLATFORMS: Record<Platform, PlatformInfo> = {
  macos: {
    id: "macos",
    label: "macOS",
    downloadUrl: `${DOWNLOAD_BASE}/yap-${VERSION}.dmg`,
    downloadLabel: "Download .dmg",
    size: "2.9 MB",
    requirements: "macOS 14 or newer",
    memory: "34.6 MB of memory at idle",
    shortcuts: [
      { keys: ["Fn"], label: "Hold to talk" },
      { keys: ["Fn", "Space"], label: "Hands-free" },
      { keys: ["⌃", "⌥", "V"], label: "Paste last" },
    ],
    workflow: {
      hold: ["Fn"],
      lockPrefix: "Add",
      lockKeys: ["Space"],
      finish: ["Fn", "Space"],
    },
    steps:
      "Open the disk image, drag Yap into Applications, and say yes to Microphone and Accessibility. One lets it hear you, the other lets it type.",
    commands: [
      {
        label: "Build from source",
        command:
          "git clone https://github.com/getyap/yap.git && cd yap && ./scripts/build-app.sh --install",
      },
    ],
  },
  windows: {
    id: "windows",
    label: "Windows",
    downloadUrl: `${DOWNLOAD_BASE}/yap-${VERSION}-windows-x64-setup.exe`,
    downloadLabel: "Download installer",
    size: "57.7 MB",
    requirements: "Windows 10 or 11, 64-bit",
    memory: "18.4 MB of memory at idle",
    shortcuts: [
      { keys: ["Right Ctrl"], label: "Hold to talk" },
      { keys: ["Ctrl", "Space"], label: "Hands-free" },
      { keys: ["Ctrl", "Alt", "V"], label: "Paste last" },
    ],
    workflow: {
      hold: ["Right Ctrl"],
      lockPrefix: "Tap",
      lockKeys: ["Ctrl", "Space"],
      finish: ["Ctrl", "Space"],
    },
    steps:
      "Run the installer. It doesn't need an admin, so nobody has to email IT. Yap waits in the system tray, and every shortcut is yours to change.",
    commands: [
      {
        label: "Build from source",
        command:
          "git clone https://github.com/getyap/yap.git && cd yap && cargo build --manifest-path windows/Cargo.toml --release",
      },
    ],
  },
  linux: {
    id: "linux",
    label: "Linux",
    downloadUrl: `${DOWNLOAD_BASE}/yap-${VERSION}-linux-x86_64.tar.gz`,
    downloadLabel: "Download .tar.gz",
    size: "15.0 MB",
    requirements: "KDE Plasma 6 on Wayland, 64-bit",
    memory: "24.5 MB of memory at idle",
    shortcuts: [
      { keys: ["Ctrl", "Space"], label: "Hold to talk" },
      { keys: ["Ctrl", "Shift", "Space"], label: "Hands-free" },
      { keys: ["Ctrl", "Alt", "V"], label: "Paste last" },
    ],
    workflow: {
      hold: ["Ctrl", "Space"],
      lockPrefix: "Tap",
      lockKeys: ["Ctrl", "Shift", "Space"],
      finish: ["Ctrl", "Shift", "Space"],
    },
    steps:
      "On KDE Plasma 6 everything works out of the box. On GNOME, Sway or X11, bind yap\u00a0--toggle to a key in your desktop's shortcut settings. Sound needs PipeWire.",
    commands: [
      {
        label: "One-line install",
        command:
          "curl -fsSL https://raw.githubusercontent.com/getyap/yap/main/linux/install.sh | bash",
      },
    ],
  },
}

export const PLATFORM_ORDER: Platform[] = ["macos", "windows", "linux"]

export function detectPlatform(): Platform | null {
  if (typeof navigator === "undefined") return null
  const ua = navigator.userAgent
  if (/Windows/i.test(ua)) return "windows"
  if (/Android|iPhone|iPad|CrOS/i.test(ua)) return null
  if (/Mac OS X|Macintosh/i.test(ua)) return "macos"
  if (/Linux|X11/i.test(ua)) return "linux"
  return null
}
