export const VERSION = "v0.5.1"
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
    size: "1.2 MB",
    requirements: "macOS 14+ · Liquid Glass on Tahoe",
    stack: "Swift · AppKit",
    memory: "24 MB memory",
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
      "Open the disk image, drag Yap.app into Applications, and allow Microphone and Accessibility access. Built-in updates keep it current.",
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
    size: "53 MB",
    requirements: "Windows 10/11 · x64",
    stack: "Rust · Win32 + WinUI 3",
    memory: "~36 MB idle memory",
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
      "Run the per-user installer—no admin rights needed. The companion window is pre-warmed to open in ~33 ms, and you can bind multi-modifier chords like Ctrl+Shift.",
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
    size: "5.7 MB",
    requirements: "KDE Plasma 6 Wayland · x86_64",
    stack: "Rust · Wayland + Qt6 / Kirigami",
    memory: "~22 MB daemon memory",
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
      "KGlobalAccel shortcuts, PipeWire audio with a mic picker, a wlr-layer-shell HUD, and clipboard-safe paste via /dev/uinput and ext-data-control. Rebind keys in System Settings → Shortcuts → Yap.",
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
