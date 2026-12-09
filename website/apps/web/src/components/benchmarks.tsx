import { useLayoutEffect, useMemo, useRef, useState } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"

import { cn } from "@workspace/ui/lib/utils"

type MetricId = "appSize" | "memory" | "disk" | "launch" | "cpu"
type ScaleMode = "linear" | "log"

type BenchmarkMetric = {
  id: MetricId
  label: string
  shortLabel: string
  ratio: number
  ratioLabel: string
  verb: string
  wisprLabel: string
  yapLabel: string
  savingsLabel: string
  yapPct: number
  unitNote: string
}

const METRICS: BenchmarkMetric[] = [
  {
    id: "appSize",
    label: "App size",
    shortLabel: "App size",
    ratio: 177,
    ratioLabel: "177×",
    verb: "smaller",
    wisprLabel: "616.3 MB",
    yapLabel: "3.5 MB",
    savingsLabel: "Saves 612.8 MB",
    yapPct: (3.5 / 616.3) * 100,
    unitNote: "Each square is 3.5 MB — one full copy of Yap.",
  },
  {
    id: "memory",
    label: "Idle memory",
    shortLabel: "Memory",
    ratio: 36,
    ratioLabel: "36×",
    verb: "less RAM",
    wisprLabel: "871 MB",
    yapLabel: "24 MB",
    savingsLabel: "Saves 847 MB RAM",
    yapPct: (24 / 871) * 100,
    unitNote: "Each square is 24 MB — Yap's entire idle memory.",
  },
  {
    id: "disk",
    label: "Total disk",
    shortLabel: "Disk",
    ratio: 130,
    ratioLabel: "130×",
    verb: "smaller",
    wisprLabel: "872.5 MB",
    yapLabel: "6.7 MB",
    savingsLabel: "Saves 865.8 MB",
    yapPct: (6.7 / 872.5) * 100,
    unitNote: "Each square is 6.7 MB — app, cache, and support data.",
  },
  {
    id: "launch",
    label: "Launch time",
    shortLabel: "Launch",
    ratio: 11.3,
    ratioLabel: "11.3×",
    verb: "faster",
    wisprLabel: "1.78 s",
    yapLabel: "0.16 s",
    savingsLabel: "1.62 s faster",
    yapPct: (0.158 / 1.782) * 100,
    unitNote: "Each square is 0.16 s — Yap's full cold launch.",
  },
  {
    id: "cpu",
    label: "Idle CPU",
    shortLabel: "Idle CPU",
    ratio: 79,
    ratioLabel: "79×",
    verb: "lower",
    wisprLabel: "15.7%",
    yapLabel: "0.2%",
    savingsLabel: "15.5% less CPU",
    yapPct: (0.2 / 15.7) * 100,
    unitNote: "Each square is 0.2% CPU — Yap waiting in the menu bar.",
  },
]

const PAD = { top: 24, right: 16, bottom: 34, left: 46 }
const CHART_HEIGHT = 248
const LINEAR_TICKS = [0, 25, 50, 75, 100]
const LOG_TICKS = [0.1, 1, 10, 100]

function pctToNormalized(pct: number, scale: ScaleMode): number {
  const clamped = Math.max(0.1, Math.min(100, pct))
  if (scale === "linear") return clamped / 100
  // log10 maps [0.1, 100] -> [-1, 2] -> [0, 1]
  return (Math.log10(clamped) - -1) / 3
}

function getGridDims(count: number): { cols: number; rows: number } {
  if (count <= 14) return { cols: 6, rows: Math.ceil(count / 6) }
  if (count <= 40) return { cols: 9, rows: Math.ceil(count / 9) }
  if (count <= 90) return { cols: 14, rows: Math.ceil(count / 14) }
  return { cols: 18, rows: Math.ceil(count / 18) }
}

function ScaleMatrix({ metric }: { metric: BenchmarkMetric }) {
  const [hovered, setHovered] = useState(false)
  const fullUnits = Math.floor(metric.ratio)
  const remainder = metric.ratio - fullUnits
  const totalCells = remainder >= 0.15 ? fullUnits + 1 : fullUnits
  const { cols, rows } = getGridDims(totalCells)

  const gap = totalCells > 90 ? 3 : totalCells > 40 ? 4 : 6
  const viewW = 360
  const maxViewH = 148
  const cellSize = Math.min(
    (viewW - (cols - 1) * gap) / cols,
    (maxViewH - (rows - 1) * gap) / rows,
    28
  )
  const gridW = cols * cellSize + (cols - 1) * gap
  const gridH = rows * cellSize + (rows - 1) * gap
  const offsetX = (viewW - gridW) / 2
  const offsetY = (maxViewH - gridH) / 2
  const radius = Math.max(2, Math.min(5, cellSize * 0.24))

  return (
    <div
      className="flex h-full flex-col justify-between p-5 sm:p-6"
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
    >
      <div>
        <div className="flex items-baseline justify-between gap-3">
          <div>
            <div className="text-[12.5px] text-muted-foreground">
              True-scale comparison · {metric.label}
            </div>
            <div className="mt-1 flex items-baseline gap-2">
              <span className="tabular font-heading text-[32px] leading-none font-medium tracking-[-0.03em] text-[#5eead4]">
                {metric.ratioLabel}
              </span>
              <span className="text-[14px] text-foreground/85">
                {metric.verb}
              </span>
            </div>
          </div>
          <div className="text-right">
            <div className="tabular text-[13px] font-medium text-foreground">
              {metric.yapLabel}{" "}
              <span className="font-normal text-muted-foreground">
                vs {metric.wisprLabel}
              </span>
            </div>
            <div className="mt-0.5 text-[12px] text-[#5eead4]/90">
              {metric.savingsLabel}
            </div>
          </div>
        </div>

        <div className="mt-4 rounded-[10px] border border-white/[0.06] bg-[#06080d] px-3 py-3">
          <svg
            viewBox={`0 0 ${viewW} ${maxViewH}`}
            role="img"
            aria-label={`${metric.ratioLabel} proportional grid: 1 square for Yap (${metric.yapLabel}) versus ${totalCells} squares for Wispr Flow (${metric.wisprLabel})`}
            className="block h-[142px] w-full"
          >
            {Array.from({ length: totalCells }, (_, i) => {
              const col = i % cols
              const row = Math.floor(i / cols)
              const x = offsetX + col * (cellSize + gap)
              const y = offsetY + row * (cellSize + gap)
              const isYap = i === 0
              const isPartial =
                remainder >= 0.15 && i === totalCells - 1 && !isYap
              const w = isPartial ? Math.max(3, cellSize * remainder) : cellSize
              return (
                <rect
                  key={`${metric.id}-${i}`}
                  x={x}
                  y={y}
                  width={w}
                  height={cellSize}
                  rx={radius}
                  fill={
                    isYap
                      ? "#5eead4"
                      : hovered
                        ? "rgb(91 123 178 / 50%)"
                        : "rgb(91 123 178 / 34%)"
                  }
                  stroke={
                    isYap
                      ? "rgb(94 234 212 / 90%)"
                      : "rgb(91 123 178 / 45%)"
                  }
                  strokeWidth={isYap ? 1 : 0.75}
                  className="transition-colors duration-200"
                />
              )
            })}
          </svg>
        </div>
      </div>

      <p className="mt-3 text-[12.5px] leading-[1.45] text-muted-foreground">
        <span className="font-medium text-[#5eead4]">1 square</span> for Yap
        vs{" "}
        <span className="font-medium text-foreground/85">
          {metric.ratioLabel.replace("×", "")} squares
        </span>{" "}
        for Wispr Flow. {metric.unitNote}
      </p>
    </div>
  )
}

export function Benchmarks() {
  const [selectedId, setSelectedId] = useState<MetricId>("appSize")
  const [hoveredId, setHoveredId] = useState<MetricId | null>(null)
  const [scale, setScale] = useState<ScaleMode>("linear")
  const chartWrapRef = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)

  useLayoutEffect(() => {
    const el = chartWrapRef.current
    if (!el) return
    const ro = new ResizeObserver(([entry]) =>
      setWidth(Math.round(entry.contentRect.width))
    )
    ro.observe(el)
    setWidth(el.clientWidth)
    return () => ro.disconnect()
  }, [])

  const activeId = hoveredId ?? selectedId
  const activeMetric =
    METRICS.find((m) => m.id === activeId) ?? METRICS[0]

  const ticks = scale === "linear" ? LINEAR_TICKS : LOG_TICKS

  const geo = useMemo(() => {
    if (!width) return null
    const plotW = Math.max(120, width - PAD.left - PAD.right)
    const plotH = CHART_HEIGHT - PAD.top - PAD.bottom
    const colW = plotW / METRICS.length
    const barGap = Math.max(5, Math.min(10, colW * 0.08))
    const barW = Math.max(14, Math.min(34, (colW - barGap - 22) / 2))
    const yFor = (pct: number) =>
      PAD.top + (1 - pctToNormalized(pct, scale)) * plotH
    const baseY = PAD.top + plotH
    return { plotW, plotH, colW, barGap, barW, yFor, baseY }
  }, [width, scale])

  const hoveredIndex = hoveredId
    ? METRICS.findIndex((m) => m.id === hoveredId)
    : -1
  const hoveredMetric = hoveredIndex >= 0 ? METRICS[hoveredIndex] : null

  let tipX = 0
  if (geo && hoveredIndex >= 0) {
    const centerX = PAD.left + geo.colW * (hoveredIndex + 0.5)
    const tipW = 196
    tipX = Math.max(8, Math.min(width - tipW - 8, centerX - tipW / 2))
  }

  return (
    <section
      id="benchmarks"
      className="border-t border-white/[0.06] py-20 sm:py-24"
    >
      <div className="site-container">
        <div className="flex flex-col gap-5 lg:flex-row lg:items-end lg:justify-between">
          <div className="max-w-xl">
            <h2 className="section-heading text-[30px] leading-[1.15] text-foreground sm:text-[38px]">
              Benchmarked against Wispr Flow.
            </h2>
            <p className="mt-2.5 text-[15px] leading-[1.6] text-muted-foreground">
              Dictation lives in your menu bar all day. Measured on macOS
              (Apple M4)—hover or select any metric to compare the real scale.
            </p>
          </div>

          <div className="flex flex-wrap items-center gap-4">
            <div className="flex items-center gap-4 text-[12.5px] text-muted-foreground">
              <span className="inline-flex items-center gap-1.5">
                <span className="inline-block size-2.5 rounded-[3px] bg-[#5b7bb2]" />
                Wispr Flow
              </span>
              <span className="inline-flex items-center gap-1.5">
                <span className="inline-block size-2.5 rounded-[3px] bg-[#5eead4]" />
                Yap
              </span>
            </div>

            <SegmentedControl
              value={scale}
              onValueChange={(v) => {
                if (v) setScale(v as ScaleMode)
              }}
              aria-label="Chart scale"
            >
              <SegmentedControlIndicator />
              <SegmentedControlItem value="linear">Linear</SegmentedControlItem>
              <SegmentedControlItem value="log">Log scale</SegmentedControlItem>
            </SegmentedControl>
          </div>
        </div>

        {/* Single unified interactive benchmark card */}
        <div className="mt-7 overflow-hidden rounded-[16px] border border-white/[0.09] bg-[#090b10]">
          <div className="grid grid-cols-1 divide-y divide-white/[0.07] lg:grid-cols-12 lg:divide-x lg:divide-y-0">
            {/* Left: Interactive Grouped Column Chart */}
            <div className="p-5 sm:p-6 lg:col-span-7">
              <div className="flex items-baseline justify-between gap-2">
                <span className="text-[12.5px] text-muted-foreground">
                  Relative footprint (% of Wispr Flow · lower is better)
                </span>
                <span className="text-[12px] text-muted-foreground/75">
                  {scale === "linear"
                    ? "True proportion"
                    : "Logarithmic (0.1% – 100%)"}
                </span>
              </div>

              <div
                ref={chartWrapRef}
                className="relative mt-3 w-full select-none"
                style={{ height: CHART_HEIGHT }}
                onPointerLeave={() => setHoveredId(null)}
              >
                {geo && (
                  <svg
                    width={width}
                    height={CHART_HEIGHT}
                    role="img"
                    aria-label="Interactive column chart comparing Yap and Wispr Flow across app size, memory, total disk, launch time, and idle CPU"
                    className="block overflow-visible"
                  >
                    {/* Horizontal Y-axis gridlines and ticks */}
                    {ticks.map((tick) => {
                      const y =
                        tick === 0 && scale === "linear"
                          ? geo.baseY
                          : geo.yFor(tick)
                      return (
                        <g key={tick}>
                          <line
                            x1={PAD.left}
                            x2={width - PAD.right}
                            y1={y}
                            y2={y}
                            stroke={
                              tick === 0 || (scale === "log" && tick === 0.1)
                                ? "rgb(255 255 255 / 12%)"
                                : "rgb(255 255 255 / 6%)"
                            }
                            strokeDasharray={
                              tick === 0 || (scale === "log" && tick === 0.1)
                                ? undefined
                                : "2 4"
                            }
                          />
                          <text
                            x={PAD.left - 10}
                            y={y}
                            dy="0.32em"
                            textAnchor="end"
                            className="tabular fill-muted-foreground text-[11px]"
                          >
                            {tick}%
                          </text>
                        </g>
                      )
                    })}

                    {/* Metric column groups */}
                    {METRICS.map((m, i) => {
                      const colX = PAD.left + i * geo.colW
                      const groupW = geo.barW * 2 + geo.barGap
                      const startX = colX + (geo.colW - groupW) / 2
                      const wisprY = geo.yFor(100)
                      const wisprH = Math.max(2, geo.baseY - wisprY)
                      const yapY = geo.yFor(m.yapPct)
                      const yapH = Math.max(3, geo.baseY - yapY)
                      const isActive = m.id === activeId

                      return (
                        <g
                          key={m.id}
                          role="button"
                          tabIndex={0}
                          aria-label={`${m.label}: Yap ${m.yapLabel} versus Wispr Flow ${m.wisprLabel}, ${m.ratioLabel} ${m.verb}`}
                          className="cursor-pointer outline-none"
                          onPointerEnter={() => setHoveredId(m.id)}
                          onClick={() => setSelectedId(m.id)}
                          onFocus={() => setSelectedId(m.id)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter" || e.key === " ") {
                              e.preventDefault()
                              setSelectedId(m.id)
                            }
                          }}
                        >
                          {/* Subtle active column highlight */}
                          <rect
                            x={colX + 4}
                            y={PAD.top - 8}
                            width={Math.max(0, geo.colW - 8)}
                            height={geo.plotH + 14}
                            rx={8}
                            fill={
                              isActive
                                ? "rgb(255 255 255 / 4%)"
                                : "transparent"
                            }
                            className="transition-colors duration-200"
                          />

                          {/* Wispr Flow bar (100% baseline) */}
                          <rect
                            x={startX}
                            y={wisprY}
                            width={geo.barW}
                            height={wisprH}
                            rx={4}
                            fill="#5b7bb2"
                            opacity={isActive ? 0.92 : 0.45}
                            className="transition-opacity duration-200"
                          />

                          {/* Yap bar */}
                          <rect
                            x={startX + geo.barW + geo.barGap}
                            y={yapY}
                            width={geo.barW}
                            height={yapH}
                            rx={Math.min(4, yapH / 2)}
                            fill="#5eead4"
                            opacity={isActive ? 1 : 0.72}
                            style={{
                              transition:
                                "y 380ms var(--ease-out), height 380ms var(--ease-out), opacity 200ms ease",
                            }}
                          />

                          {/* Direct value callout above Yap bar */}
                          <text
                            x={startX + geo.barW + geo.barGap + geo.barW / 2}
                            y={Math.max(PAD.top - 6, yapY - 7)}
                            textAnchor="middle"
                            className={cn(
                              "tabular text-[10.5px] font-medium transition-opacity duration-200",
                              isActive
                                ? "fill-[#5eead4] opacity-100"
                                : "fill-[#5eead4]/75 opacity-80"
                            )}
                            style={{
                              transition: "y 380ms var(--ease-out)",
                            }}
                          >
                            {m.yapLabel}
                          </text>

                          {/* X-axis label */}
                          <text
                            x={colX + geo.colW / 2}
                            y={CHART_HEIGHT - 10}
                            textAnchor="middle"
                            className={cn(
                              "text-[11.5px] transition-colors duration-200",
                              isActive
                                ? "fill-foreground font-medium"
                                : "fill-muted-foreground"
                            )}
                          >
                            {m.shortLabel}
                          </text>
                        </g>
                      )
                    })}
                  </svg>
                )}

                {/* Gliding hover tooltip */}
                <div
                  role="status"
                  className="pointer-events-none absolute top-2 left-0 z-10 w-[196px] rounded-[10px] border border-white/[0.12] bg-[#0b0e16]/95 px-3 py-2.5 text-[12px] shadow-[0_12px_30px_rgb(0_0_0/55%)] backdrop-blur-md"
                  style={{
                    transform: `translate3d(${tipX}px, 0, 0)`,
                    opacity: hoveredMetric ? 1 : 0,
                    visibility: hoveredMetric ? "visible" : "hidden",
                    transition:
                      "transform 160ms var(--ease-out), opacity 150ms ease",
                  }}
                >
                  {hoveredMetric && (
                    <>
                      <div className="flex items-baseline justify-between gap-2">
                        <span className="font-medium text-foreground">
                          {hoveredMetric.label}
                        </span>
                        <span className="tabular font-medium text-[#5eead4]">
                          {hoveredMetric.ratioLabel} {hoveredMetric.verb}
                        </span>
                      </div>
                      <div className="mt-2 space-y-1">
                        <div className="flex items-center justify-between text-muted-foreground">
                          <span className="inline-flex items-center gap-1.5">
                            <span className="inline-block size-2 rounded-[2px] bg-[#5b7bb2]" />
                            Wispr Flow
                          </span>
                          <span className="tabular text-foreground/90">
                            {hoveredMetric.wisprLabel}
                          </span>
                        </div>
                        <div className="flex items-center justify-between text-muted-foreground">
                          <span className="inline-flex items-center gap-1.5">
                            <span className="inline-block size-2 rounded-[2px] bg-[#5eead4]" />
                            Yap
                          </span>
                          <span className="tabular font-medium text-[#5eead4]">
                            {hoveredMetric.yapLabel}
                          </span>
                        </div>
                      </div>
                    </>
                  )}
                </div>
              </div>
            </div>

            {/* Right: True-Scale 1:N Proportional Matrix */}
            <div className="lg:col-span-5">
              <ScaleMatrix metric={activeMetric} />
            </div>
          </div>

          {/* Compact interactive metric selector strip */}
          <div className="grid grid-cols-2 divide-y divide-white/[0.07] border-t border-white/[0.07] sm:grid-cols-5 sm:divide-x sm:divide-y-0">
            {METRICS.map((m) => {
              const isSelected = m.id === activeId
              return (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => setSelectedId(m.id)}
                  onPointerEnter={() => setHoveredId(m.id)}
                  onPointerLeave={() => setHoveredId(null)}
                  className={cn(
                    "relative cursor-pointer px-4 py-3.5 text-left transition-colors duration-200",
                    isSelected
                      ? "bg-white/[0.035]"
                      : "hover:bg-white/[0.02]"
                  )}
                >
                  <span
                    aria-hidden
                    className={cn(
                      "absolute inset-x-0 top-0 h-[1.5px] transition-opacity duration-200",
                      isSelected
                        ? "bg-[#5eead4] opacity-100"
                        : "bg-transparent opacity-0"
                    )}
                  />
                  <div className="flex items-baseline justify-between gap-2">
                    <span className="text-[12px] text-muted-foreground">
                      {m.shortLabel}
                    </span>
                    <span className="tabular text-[13px] font-medium text-[#5eead4]">
                      {m.ratioLabel}
                    </span>
                  </div>
                  <div className="tabular mt-1 flex items-baseline gap-1.5 text-[12px]">
                    <span className="font-medium text-foreground">
                      {m.yapLabel}
                    </span>
                    <span className="text-muted-foreground/75">vs</span>
                    <span className="text-muted-foreground">
                      {m.wisprLabel}
                    </span>
                  </div>
                </button>
              )
            })}
          </div>
        </div>

        <p className="mt-4 text-[12.5px] leading-[1.55] text-muted-foreground">
          Measured on an Apple M4 MacBook (16 GB RAM) after 15 seconds at idle
          using Activity Monitor readings — native Swift (1 process, 7 files) vs
          Electron (12 processes, 1,145 files).
        </p>
      </div>
    </section>
  )
}
