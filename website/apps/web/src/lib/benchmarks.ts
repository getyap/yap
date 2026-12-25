import type { Platform } from "@/lib/release"

export type Measurement = {
  name: string
  value: number
  /** What was measured, for the tooltip. */
  detail?: string
  /** Against Yap, taken from the unrounded readings. */
  ratio?: string
}

export type Chart = {
  title: string
  /** The headline difference, e.g. "36×" + "less memory". */
  lead: string
  leadNote: string
  format: (value: number) => string
  /** Linear, always from zero. The axis ends at the longest bar. */
  ticks: number[]
  rows: Measurement[]
}

const mb = (value: number) =>
  value === 0 ? "0" : `${value.toFixed(value % 1 ? 1 : 0)} MB`
/* Bars keep one decimal so 335.0 reads as measured, not rounded. */
const mbExact = (value: number) => `${value.toFixed(1)} MB`

export const formatTick = (chart: Chart, tick: number) =>
  tick === 0 ? "0" : chart.format === mbExact ? mb(tick) : chart.format(tick)

/* Every number is a real reading taken on 2026-12-25. Don't estimate a missing
   one: leave the app out of that chart instead. MB is 10^6 bytes. */
export const FOOTPRINT: Chart[] = [
  {
    title: "Download size",
    lead: "13×",
    leadNote: "smaller than Superwhisper",
    format: mbExact,
    ticks: [0, 100, 200, 300],
    rows: [
      { name: "Yap", value: 2.9, detail: "v0.9.0 .dmg" },
      {
        name: "Superwhisper",
        value: 37.7,
        detail: "v3.9.1 .zip",
        ratio: "13×",
      },
      { name: "Hex", value: 49.8, detail: "v3.9.1 .dmg", ratio: "17×" },
      { name: "MacWhisper", value: 177.8, detail: "16.4 .zip", ratio: "60×" },
      {
        name: "Wispr Flow",
        value: 335.0,
        detail: "v1.6.1959 .dmg",
        ratio: "114×",
      },
    ],
  },
  {
    title: "Installed size",
    lead: "16×",
    leadNote: "smaller than Superwhisper",
    format: mbExact,
    ticks: [0, 200, 400, 600],
    rows: [
      { name: "Yap", value: 5.5, detail: "v0.6.0 Yap.app" },
      {
        name: "Superwhisper",
        value: 88.9,
        detail: "v3.9.1, 1,406 files",
        ratio: "16×",
      },
      { name: "Hex", value: 123.0, detail: "v3.9.1, 22 files", ratio: "22×" },
      {
        name: "MacWhisper",
        value: 298.7,
        detail: "16.4, 1,409 files",
        ratio: "54×",
      },
      {
        name: "Wispr Flow",
        value: 616.3,
        detail: "Wispr Flow.app",
        ratio: "112×",
      },
    ],
  },
]

export const RUNTIME: Chart[] = [
  {
    title: "Idle memory",
    lead: "36×",
    leadNote: "less",
    format: mb,
    ticks: [0, 250, 500, 750],
    rows: [
      { name: "Yap", value: 24, detail: "1 process" },
      { name: "Wispr Flow", value: 871, detail: "12 processes", ratio: "36×" },
    ],
  },
  {
    title: "Idle CPU",
    lead: "78.5×",
    leadNote: "lower",
    format: (value) => `${value}%`,
    ticks: [0, 5, 10, 15],
    rows: [
      { name: "Yap", value: 0.2, detail: "15 s at idle" },
      {
        name: "Wispr Flow",
        value: 15.7,
        detail: "15 s at idle",
        ratio: "78.5×",
      },
    ],
  },
  {
    title: "Cold launch",
    lead: "11.3×",
    leadNote: "faster",
    format: (value) => `${value} s`,
    ticks: [0, 0.5, 1, 1.5],
    rows: [
      { name: "Yap", value: 0.16 },
      { name: "Wispr Flow", value: 1.78, ratio: "11.3×" },
    ],
  },
  {
    title: "Total disk",
    lead: "100×",
    leadNote: "smaller",
    format: mb,
    ticks: [0, 250, 500, 750],
    rows: [
      { name: "Yap", value: 8.7, detail: "App, cache and support, estimated" },
      {
        name: "Wispr Flow",
        value: 872.5,
        detail: "App, cache and support",
        ratio: "100×",
      },
    ],
  },
]

/* From the bench.json files CI saved for commit bb7a339 (v0.9.0's test gate).
   Release to paste runs against a mock speech server that answers instantly. */
export const PLATFORM_CHARTS: (Pick<Chart, "title" | "format" | "ticks"> & {
  note: string
  values: Record<Platform, number>
})[] = [
  {
    title: "Idle memory",
    note: "Resident set size, no window open",
    format: (value) => `${value} MB`,
    ticks: [0, 20, 40, 60, 80],
    values: { macos: 68, windows: 17, linux: 43 },
  },
  {
    title: "Release to paste",
    note: "Yap's share, against a local test server",
    format: (value) => `${value} ms`,
    ticks: [0, 30, 60, 90, 120],
    values: { macos: 101, windows: 38, linux: 105 },
  },
]

export const PLATFORM_ROWS: {
  label: string
  values: Record<Platform, string>
}[] = [
  {
    label: "Idle CPU",
    values: { macos: "0%", windows: "0%", linux: "0%" },
  },
  {
    label: "Idle wakeups",
    values: { macos: "0/s", windows: "0/s", linux: "0/s" },
  },
  {
    label: "Threads",
    values: { macos: "5", windows: "10", linux: "4" },
  },
  {
    label: "10 s of saved audio",
    values: { macos: "35 KB", windows: "81 KB", linux: "81 KB" },
  },
]
