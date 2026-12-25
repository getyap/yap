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
  stack: string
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
    requirements: "macOS 14+ · Liquid Glass on macOS 26",
    stack: "Swift · AppKit · Core ML",
    memory: "24 MB physical · 68 MB RSS",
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
      "Open the disk image, drag Yap.app into Applications, and allow Microphone and Accessibility access. Updates install from inside the app.",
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
    requirements: "Windows 10/11 · x64",
    stack: "Rust · Win32 + WinUI 3 · ONNX",
    memory: "17 MB idle daemon",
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
      "Run the installer. It's per user, so it doesn't need admin rights. Yap waits in the system tray, and you can change any shortcut in Settings.",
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
    size: "15 MB",
    requirements: "KDE Plasma 6 Wayland · x86_64",
    stack: "Rust · Wayland + Qt6 / Kirigami · ONNX",
    memory: "43 MB idle · 4 threads",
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
      "KDE Plasma 6 gets shortcuts, the floating pill and pasting. On GNOME, Sway or X11, bind yap --toggle in your desktop's shortcut settings. Audio needs PipeWire.",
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
