import type { Platform } from "@/lib/release"

export type Reading = {
  name: string
  value: number
  /** What was measured, for the tooltip. */
  detail: string
  /** Against Yap. Left out where Yap isn't the smallest. */
  ratio?: string
}

export type Chart = {
  title: string
  /** How it was measured, in a few words. */
  note: string
  /** From the closest app to the furthest, e.g. "13–116×" + "smaller". */
  lead: string
  leadNote: string
  /** True where another app beats Yap. */
  behind?: boolean
  format: (value: number) => string
  /** Linear, always from zero. The axis ends at the longest bar. */
  ticks: number[]
  rows: Reading[]
}

export type Vitals = { name: string; processes: number; threads: number }

export type Bench = {
  machine: string
  charts: Chart[]
  vitals: Vitals[]
  notes: string[]
}

const number = (value: number, digits: number) =>
  value.toLocaleString("en-US", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })
/* Bars keep one decimal so 335.0 reads as measured, not rounded. */
const mb = (value: number) => `${number(value, 1)} MB`
const percent = (value: number) => `${number(value, 2)}%`
const count = (value: number) => number(value, 0)

export const formatTick = (chart: Chart, tick: number) => {
  if (tick === 0) return "0"
  if (chart.format === mb) return `${number(tick, 0)} MB`
  if (chart.format === percent) return `${tick}%`
  return chart.format(tick)
}

/* Every number is a live reading taken on 2026-12-25. Don't estimate a missing one:
   leave the app out of that chart instead. MB is 10^6 bytes. */
export const BENCHES: Record<Platform, Bench> = {
  macos: {
    machine: "Apple M4, 16 GB of RAM",
    charts: [
      {
        title: "Download size",
        note: "The file you download",
        lead: "13–116×",
        leadNote: "smaller",
        format: mb,
        ticks: [0, 100, 200, 300],
        rows: [
          { name: "Yap", value: 2.9, detail: "v0.9.0 .dmg" },
          {
            name: "Superwhisper",
            value: 37.7,
            detail: "v3.9.1 .zip",
            ratio: "13×",
          },
          {
            name: "Hex",
            value: 49.8,
            detail: "v3.9.1 Rust .dmg",
            ratio: "17×",
          },
          {
            name: "MacWhisper",
            value: 177.8,
            detail: "16.4 .zip",
            ratio: "61×",
          },
          {
            name: "Wispr Flow",
            value: 335.0,
            detail: "v1.6.1959 .dmg",
            ratio: "116×",
          },
        ],
      },
      {
        title: "Installed size",
        note: "The .app bundle on disk",
        lead: "14.5–105×",
        leadNote: "smaller",
        format: mb,
        ticks: [0, 200, 400, 600],
        rows: [
          { name: "Yap", value: 6.2, detail: "v0.9.0 Yap.app" },
          {
            name: "Superwhisper",
            value: 89.8,
            detail: "v3.9.1",
            ratio: "14.5×",
          },
          { name: "Hex", value: 123.1, detail: "v3.9.1 Rust", ratio: "20×" },
          { name: "MacWhisper", value: 300.3, detail: "16.4", ratio: "48×" },
          {
            name: "Wispr Flow",
            value: 653.1,
            detail: "v1.6.1959",
            ratio: "105×",
          },
        ],
      },
      {
        title: "Idle memory",
        note: "Physical footprint, as in Activity Monitor",
        lead: "1.1–25×",
        leadNote: "less",
        format: mb,
        ticks: [0, 200, 400, 600, 800],
        rows: [
          { name: "Yap", value: 34.6, detail: "1 process, 5 threads" },
          {
            name: "Superwhisper",
            value: 36.7,
            detail: "1 process, 7 threads",
            ratio: "1.1×",
          },
          {
            name: "MacWhisper",
            value: 55.6,
            detail: "1 process, 8 threads",
            ratio: "1.6×",
          },
          {
            name: "Hex",
            value: 68.2,
            detail: "1 process, 28 threads",
            ratio: "2.0×",
          },
          {
            name: "Wispr Flow",
            value: 855.2,
            detail: "13 processes, 218 threads",
            ratio: "25×",
          },
        ],
      },
      {
        title: "Idle CPU",
        note: "Settled, averaged over 15 to 20 seconds",
        lead: "3.6–64×",
        leadNote: "less",
        format: percent,
        ticks: [0, 2, 4, 6, 8],
        rows: [
          { name: "Yap", value: 0.13, detail: "15 s idle" },
          { name: "Hex", value: 0.47, detail: "15 s idle", ratio: "3.6×" },
          {
            name: "Superwhisper",
            value: 1.86,
            detail: "15 s idle",
            ratio: "14×",
          },
          {
            name: "MacWhisper",
            value: 2.13,
            detail: "15 s idle",
            ratio: "16×",
          },
          {
            name: "Wispr Flow",
            value: 8.37,
            detail: "Settled 60 s, 20 s idle",
            ratio: "64×",
          },
        ],
      },
    ],
    vitals: [
      { name: "Yap", processes: 1, threads: 5 },
      { name: "Superwhisper", processes: 1, threads: 7 },
      { name: "MacWhisper", processes: 1, threads: 8 },
      { name: "Hex", processes: 1, threads: 28 },
      { name: "Wispr Flow", processes: 13, threads: 218 },
    ],
    notes: [
      "Each app settled for 25 to 60 seconds before the reading. Wispr Flow was signed in.",
    ],
  },
  windows: {
    machine: "Windows 11, x64",
    charts: [
      {
        title: "Idle memory",
        note: "Private working set, as in Task Manager",
        lead: "32–55×",
        leadNote: "less",
        format: mb,
        ticks: [0, 25, 50, 75, 100, 125],
        rows: [
          { name: "Yap", value: 2.3, detail: "1 process, 13 threads" },
          {
            name: "Handy",
            value: 74.4,
            detail: "8 processes incl. WebView2",
            ratio: "32×",
          },
          {
            name: "Hex",
            value: 125.8,
            detail: "1 process, 58 threads",
            ratio: "55×",
          },
        ],
      },
      {
        title: "Idle working set",
        note: "Shared memory included",
        lead: "12–20×",
        leadNote: "less",
        format: mb,
        ticks: [0, 100, 200, 300],
        rows: [
          { name: "Yap", value: 18.4, detail: "1 process, 13 threads" },
          {
            name: "Hex",
            value: 216.5,
            detail: "1 process, 58 threads",
            ratio: "12×",
          },
          {
            name: "Handy",
            value: 366.3,
            detail: "8 processes incl. WebView2",
            ratio: "20×",
          },
        ],
      },
      {
        title: "Background threads",
        note: "Across every process the app starts",
        lead: "4.5–13×",
        leadNote: "fewer",
        format: count,
        ticks: [0, 50, 100, 150],
        rows: [
          { name: "Yap", value: 13, detail: "1 process" },
          { name: "Hex", value: 58, detail: "1 process", ratio: "4.5×" },
          {
            name: "Handy",
            value: 172,
            detail: "8 processes incl. WebView2",
            ratio: "13×",
          },
        ],
      },
      {
        title: "Installer download",
        note: "Yap brings its whole settings app along",
        lead: "Handy",
        leadNote: "wins this one",
        behind: true,
        format: mb,
        ticks: [0, 10, 20, 30, 40, 50],
        rows: [
          { name: "Handy", value: 17.2, detail: "v0.10.3, 93.3 MB installed" },
          { name: "Hex", value: 35.0, detail: "v3.9.1, 141.3 MB installed" },
          { name: "Yap", value: 57.7, detail: "v0.9.0, 243.5 MB installed" },
        ],
      },
    ],
    vitals: [
      { name: "Yap", processes: 1, threads: 13 },
      { name: "Hex", processes: 1, threads: 58 },
      { name: "Handy", processes: 8, threads: 172 },
    ],
    notes: [
      "Settled at idle with no window open. Yap is the biggest install here: 243.5 MB, against 93.3 MB for Handy and 141.3 MB for Hex. It carries a self-contained WinUI 3 settings app, while the part that runs all day stays at 18.4 MB and 0% CPU.",
      "Wispr Flow's 6.2 MB web installer needs an interactive sign-in, so it isn't in these charts.",
    ],
  },
  linux: {
    machine: "Arch Linux x86_64, KDE on Wayland",
    charts: [
      {
        title: "Download size",
        note: "The file you download",
        lead: "7.5–21×",
        leadNote: "smaller",
        format: mb,
        ticks: [0, 100, 200, 300],
        rows: [
          { name: "Yap", value: 15.0, detail: "v0.9.0 .tar.gz" },
          {
            name: "Handy",
            value: 113.2,
            detail: "v0.10.3 .AppImage",
            ratio: "7.5×",
          },
          {
            name: "Hex",
            value: 151.3,
            detail: "v3.9.1 binary, 58.4 MB .deb",
            ratio: "10×",
          },
          {
            name: "Wispr Flow",
            value: 316.6,
            detail: "v1.6.1959 .AppImage",
            ratio: "21×",
          },
        ],
      },
      {
        title: "Installed size",
        note: "Unpacked on disk",
        lead: "3.9–16.5×",
        leadNote: "smaller",
        format: mb,
        ticks: [0, 200, 400, 600],
        rows: [
          { name: "Yap", value: 38.9, detail: "v0.9.0 unpacked" },
          { name: "Hex", value: 151.3, detail: "v3.9.1 binary", ratio: "3.9×" },
          {
            name: "Handy",
            value: 353.6,
            detail: "v0.10.3 AppImage unpacked",
            ratio: "9.1×",
          },
          {
            name: "Wispr Flow",
            value: 642.2,
            detail: "v1.6.1959 AppImage unpacked",
            ratio: "16.5×",
          },
        ],
      },
      {
        title: "Idle memory",
        note: "PSS across the whole process tree",
        lead: "6.6–46×",
        leadNote: "less",
        format: mb,
        ticks: [0, 250, 500, 750, 1000],
        rows: [
          { name: "Yap", value: 24.5, detail: "2 processes, 48.7 MB RSS" },
          {
            name: "Hex",
            value: 162.4,
            detail: "1 process, 182.5 MB RSS",
            ratio: "6.6×",
          },
          {
            name: "Handy",
            value: 349.4,
            detail: "4 processes, 554.0 MB RSS",
            ratio: "14×",
          },
          {
            name: "Wispr Flow",
            value: 1125.5,
            detail: "19 processes, 2,002.4 MB RSS",
            ratio: "46×",
          },
        ],
      },
      {
        title: "Background threads",
        note: "Across every process the app starts",
        lead: "9.8–45×",
        leadNote: "fewer",
        format: count,
        ticks: [0, 50, 100, 150, 200],
        rows: [
          { name: "Yap", value: 5, detail: "2 processes" },
          { name: "Hex", value: 49, detail: "1 process", ratio: "9.8×" },
          { name: "Handy", value: 67, detail: "4 processes", ratio: "13×" },
          {
            name: "Wispr Flow",
            value: 223,
            detail: "19 processes",
            ratio: "45×",
          },
        ],
      },
    ],
    vitals: [
      { name: "Yap", processes: 2, threads: 5 },
      { name: "Hex", processes: 1, threads: 49 },
      { name: "Handy", processes: 4, threads: 67 },
      { name: "Wispr Flow", processes: 19, threads: 223 },
    ],
    notes: [
      "Memory is PSS from smaps_rollup, added up over every process an app starts, once each had settled.",
    ],
  },
}

/** True of every reading above, whichever platform is showing. */
export const METHOD =
  "Measured live on 25 December 2026. Hex is anomalyco/hex v3.9.1, the Rust version. Optional local speech models aren't counted."

export type PlatformChart = Pick<Chart, "title" | "format" | "ticks"> & {
  note: string
  values: Record<Platform, number>
}

/* From the bench.json files CI saved for commit bb7a339 (v0.9.0's test gate).
   Release to paste runs against a mock speech server that answers instantly. */
export const PLATFORM_CHARTS: PlatformChart[] = [
  {
    title: "Release to paste",
    note: "Yap's share of the wait, against a local test server",
    format: (value) => `${value} ms`,
    ticks: [0, 30, 60, 90, 120],
    values: { macos: 101, windows: 38, linux: 105 },
  },
  {
    title: "10 seconds of saved audio",
    note: "What one recording takes up in your history",
    format: (value) => `${value} KB`,
    ticks: [0, 25, 50, 75, 100],
    values: { macos: 35, windows: 81, linux: 81 },
  },
]

export const PLATFORM_ROWS: {
  label: string
  values: Record<Platform, string>
}[] = [
  {
    label: "Idle wakeups",
    values: { macos: "0/s", windows: "0/s", linux: "0/s" },
  },
  {
    label: "Audio saved as",
    values: { macos: "AAC", windows: "ADPCM", linux: "ADPCM" },
  },
]
