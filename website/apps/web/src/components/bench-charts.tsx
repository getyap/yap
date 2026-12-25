/* Benchmark charts on shadcn's Recharts wrapper. Linear, from zero, in the unit
   that was measured, with the value written on every bar. Each chart is one tab
   stop: arrow keys step through the bars and open the tooltip the mouse shows. */
import type { KeyboardEvent } from "react"
import { Bar, BarChart, CartesianGrid, LabelList, XAxis, YAxis } from "recharts"
import type { LabelProps } from "recharts"

import {
  ChartContainer,
  ChartTooltip,
  ChartTooltipContent,
  type ChartConfig,
} from "@workspace/ui/components/chart"
import { cn } from "@workspace/ui/lib/utils"

import { formatTick, type Chart, type PlatformChart } from "@/lib/benchmarks"
import { PLATFORMS, PLATFORM_ORDER } from "@/lib/release"

const YAP = "var(--yap)"
/* A step darker than the token, so four long bars never outshine the short one. */
const OTHER = "color-mix(in srgb, var(--chart-1) 70%, var(--card))"

/* The longest bar ends the plot, so its label needs a gutter of its own. Geist's digits
   are 7.2px wide at 12px, which covers the narrower commas and dots too. */
const LABEL_GAP = 8
const labelRoom = (bars: BarDatum[]) =>
  LABEL_GAP + Math.ceil(Math.max(...bars.map((bar) => bar.label.length)) * 7.2)

const CONFIG = { value: { label: "Value" } } satisfies ChartConfig
const TICK = { fill: "var(--muted-foreground)" }
const CURSOR = { fill: "rgb(255 255 255 / 5%)", stroke: "none" }
const CHART_CLASS =
  "aspect-auto size-full tabular-nums [&_.recharts-surface]:rounded-md [&_.recharts-surface:focus-visible]:ring-2 [&_.recharts-surface:focus-visible]:ring-ring"

type BarDatum = {
  name: string
  value: number
  label: string
  fill: string
  detail?: string
  ratio?: string
}

/** The whole chart as one sentence, for anyone who can't see the bars. */
const describe = (title: string, bars: BarDatum[]) =>
  `${title}. ${bars.map((bar) => `${bar.name}: ${bar.label}`).join(", ")}.`

const tooltip = (
  <ChartTooltip
    cursor={CURSOR}
    isAnimationActive={false}
    content={
      <ChartTooltipContent
        hideLabel
        className="border-white/15 bg-popover px-3 py-2"
        formatter={(_value, _name, item) => {
          const bar = item.payload as BarDatum
          return (
            <div className="grid gap-1">
              <div className="flex items-center gap-2">
                <span
                  aria-hidden="true"
                  className="size-2.5 shrink-0 rounded-[2px]"
                  style={{ background: bar.fill }}
                />
                <span className="font-medium text-foreground">{bar.name}</span>
                <span className="ml-auto pl-4 font-mono font-medium text-foreground tabular-nums">
                  {bar.label}
                </span>
              </div>
              {(bar.detail || bar.ratio) && (
                <div className="flex justify-between gap-4 pl-[18px] text-muted-foreground">
                  <span>{bar.detail}</span>
                  {bar.ratio && <span>{bar.ratio} Yap</span>}
                </div>
              )}
            </div>
          )
        }}
      />
    }
  />
)

/* Recharts wraps its own labels to the bar's width. A value never wraps here,
   and it stays in the text color so it reads the same on every bar. */
function BarLabel({
  x,
  y,
  width,
  height,
  value,
  side,
}: LabelProps & { side: "right" | "top" }) {
  const [left, top, w, h] = [x, y, width, height].map(Number)
  const right = side === "right"
  return (
    <text
      data-bar-label=""
      x={right ? left + w + LABEL_GAP : left + w / 2}
      y={right ? top + h / 2 : top - 8}
      dy={right ? "0.35em" : undefined}
      textAnchor={right ? "start" : "middle"}
      className="fill-foreground font-medium tabular-nums"
    >
      {value}
    </text>
  )
}

function NameTick({
  y,
  payload,
}: {
  y?: number | string
  payload?: { value: string }
}) {
  const yap = payload?.value === "Yap"
  return (
    <text
      x={1}
      y={y}
      dy="0.35em"
      className={cn(yap && "font-medium")}
      style={{ fill: yap ? "var(--foreground)" : "var(--muted-foreground)" }}
    >
      {payload?.value}
    </text>
  )
}

/* Recharts steps a vertical layout backwards (Right goes up the list) and ignores
   Up and Down. Hand it the key that moves the way the arrow points. */
const STEP: Record<string, string> = {
  ArrowDown: "ArrowLeft",
  ArrowRight: "ArrowLeft",
  ArrowUp: "ArrowRight",
  ArrowLeft: "ArrowRight",
}

function stepBars(event: KeyboardEvent) {
  const key = STEP[event.key]
  if (!key || !event.nativeEvent.isTrusted) return
  event.preventDefault()
  event.stopPropagation()
  event.target.dispatchEvent(
    new window.KeyboardEvent("keydown", { key, bubbles: true })
  )
}

/** One horizontal bar per app. Yap is the only teal bar. */
export function AppBars({ chart }: { chart: Chart }) {
  const bars: BarDatum[] = chart.rows.map((row) => ({
    ...row,
    label: chart.format(row.value),
    fill: row.name === "Yap" ? YAP : OTHER,
  }))

  return (
    <ChartContainer
      config={CONFIG}
      className={CHART_CLASS}
      onKeyDownCapture={stepBars}
    >
      <BarChart
        data={bars}
        layout="vertical"
        aria-label={describe(chart.title, bars)}
        margin={{ top: 0, right: labelRoom(bars), bottom: 0, left: 0 }}
      >
        <CartesianGrid horizontal={false} syncWithTicks />
        <XAxis
          type="number"
          domain={[0, "dataMax"]}
          ticks={chart.ticks}
          interval="equidistantPreserveStart"
          minTickGap={10}
          tick={TICK}
          tickLine={false}
          axisLine={false}
          tickMargin={8}
          height={28}
          tickFormatter={(tick) => formatTick(chart, Number(tick))}
        />
        <YAxis
          type="category"
          dataKey="name"
          width={92}
          tick={<NameTick />}
          tickLine={false}
          axisLine={{ stroke: "var(--border)" }}
          interval={0}
        />
        {tooltip}
        <Bar
          dataKey="value"
          radius={[0, 4, 4, 0]}
          maxBarSize={22}
          isAnimationActive={false}
          className="bench-bars"
        >
          <LabelList dataKey="label" content={<BarLabel side="right" />} />
        </Bar>
      </BarChart>
    </ChartContainer>
  )
}

/** One column per operating system. They are all Yap, so they are all teal. */
export function PlatformColumns({ chart }: { chart: PlatformChart }) {
  const bars: BarDatum[] = PLATFORM_ORDER.map((id) => ({
    name: PLATFORMS[id].label,
    value: chart.values[id],
    label: chart.format(chart.values[id]),
    fill: YAP,
  }))

  return (
    <ChartContainer config={CONFIG} className={CHART_CLASS}>
      <BarChart
        data={bars}
        aria-label={describe(chart.title, bars)}
        margin={{ top: 20, right: 0, bottom: 0, left: 0 }}
      >
        <CartesianGrid vertical={false} syncWithTicks />
        <XAxis
          dataKey="name"
          tick={TICK}
          tickLine={false}
          axisLine={false}
          tickMargin={8}
          interval={0}
        />
        <YAxis
          width={56}
          domain={[0, chart.ticks.at(-1)!]}
          ticks={chart.ticks}
          interval={0}
          tick={TICK}
          tickLine={false}
          axisLine={false}
          tickFormatter={(tick) => (tick === 0 ? "0" : chart.format(tick))}
        />
        {tooltip}
        <Bar
          dataKey="value"
          radius={[4, 4, 0, 0]}
          maxBarSize={44}
          isAnimationActive={false}
        >
          <LabelList dataKey="label" content={<BarLabel side="top" />} />
        </Bar>
      </BarChart>
    </ChartContainer>
  )
}
