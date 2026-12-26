export type Reading = {
  name: string
  value: number
  /** What was measured, for the tooltip. */
  detail: string
  /** Against Yap. Left out for CPU, where Yap rounds to nothing. */
  ratio?: string
}

export type Chart = {
  title: string
  /** How it was measured, in a few words. */
  note: string
  /** From the closest app to the furthest, e.g. "13–120×" + "smaller". */
  lead: string
  leadNote: string
  format: (value: number) => string
  /** Linear, always from zero. The axis ends at the longest bar. */
  ticks: number[]
  rows: Reading[]
}

const number = (value: number, digits: number) =>
  value.toLocaleString("en-US", {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  })
/* Bars keep one decimal so 335.0 reads as measured, not rounded. */
const mb = (value: number) => `${number(value, 1)} MB`
const percent = (value: number) =>
  value < 0.005 ? "0.0%" : `${number(value, 2)}%`

export const formatTick = (chart: Chart, tick: number) => {
  if (tick === 0) return "0"
  return chart.format === mb ? `${number(tick, 0)} MB` : `${tick}%`
}

export const MACHINE = "Apple M4, 16 GB of RAM"

/* Live readings on one Mac: the other apps on 2026-12-25, Yap's download, memory and CPU
   on 2026-12-26 from the build that follows v0.9.0 (perf/39-macos). Don't estimate a missing number: leave the app out of that chart instead. MB is
   10^6 bytes for files. */
export const CHARTS: Chart[] = [
  {
    title: "Download size",
    note: "The file you download",
    lead: "13–120×",
    leadNote: "smaller",
    format: mb,
    ticks: [0, 100, 200, 300],
    rows: [
      { name: "Yap", value: 2.8, detail: "Next release, .dmg" },
      {
        name: "Superwhisper",
        value: 37.7,
        detail: "v3.9.1 .zip",
        ratio: "13×",
      },
      { name: "Hex (Rust)", value: 49.8, detail: "v3.9.1 .dmg", ratio: "18×" },
      { name: "MacWhisper", value: 177.8, detail: "16.4 .zip", ratio: "64×" },
      {
        name: "Wispr Flow",
        value: 335.0,
        detail: "v1.6.1959 .dmg",
        ratio: "120×",
      },
    ],
  },
  {
    title: "Installed size",
    note: "The app on disk",
    lead: "14.5–105×",
    leadNote: "smaller",
    format: mb,
    ticks: [0, 200, 400, 600],
    rows: [
      { name: "Yap", value: 6.2, detail: "v0.9.0 Yap.app" },
      { name: "Superwhisper", value: 89.8, detail: "v3.9.1", ratio: "14.5×" },
      { name: "Hex (Rust)", value: 123.1, detail: "v3.9.1", ratio: "20×" },
      { name: "MacWhisper", value: 300.3, detail: "16.4", ratio: "48×" },
      { name: "Wispr Flow", value: 653.1, detail: "v1.6.1959", ratio: "105×" },
    ],
  },
  {
    title: "Idle memory",
    note: "Physical footprint, as in Activity Monitor",
    lead: "5.5–128×",
    leadNote: "less",
    format: mb,
    ticks: [0, 200, 400, 600, 800],
    rows: [
      { name: "Yap", value: 6.7, detail: "1 process, no window opened" },
      {
        name: "Superwhisper",
        value: 36.7,
        detail: "1 process",
        ratio: "5.5×",
      },
      { name: "MacWhisper", value: 55.6, detail: "1 process", ratio: "8.3×" },
      { name: "Hex (Rust)", value: 68.2, detail: "1 process", ratio: "10×" },
      {
        name: "Wispr Flow",
        value: 855.2,
        detail: "13 processes",
        ratio: "128×",
      },
    ],
  },
  {
    title: "Idle CPU",
    note: "Settled, averaged over at least 15 seconds",
    lead: "0.0%",
    leadNote: "while it waits",
    format: percent,
    ticks: [0, 2, 4, 6, 8],
    rows: [
      { name: "Yap", value: 0.002, detail: "Rounded from 0.002%" },
      { name: "Hex (Rust)", value: 0.47, detail: "15 s idle" },
      { name: "Superwhisper", value: 1.86, detail: "15 s idle" },
      { name: "MacWhisper", value: 2.13, detail: "15 s idle" },
      { name: "Wispr Flow", value: 8.37, detail: "Settled 60 s, 20 s idle" },
    ],
  },
]

export const NOTES = [
  "Every app settled for 25 to 60 seconds first, and Wispr Flow was signed in. Yap's download, memory and CPU are from the build after v0.9.0, launched with no window opened. It uses more once you open its window. Its installed size is v0.9.0's.",
  "Measured live on 25 and 26 December 2026. Hex (Rust) is anomalyco/hex v3.9.1. Optional local speech models aren't counted.",
]
