import { lazy, Suspense, type ReactNode } from "react"

import { cn } from "@workspace/ui/lib/utils"

import type { Chart, PlatformChart } from "@/lib/benchmarks"

/* Recharts is heavier than the rest of the page and sits far below the fold, so
   the plots load on their own. Every frame has its final height from the start. */
const AppBars = lazy(() =>
  import("@/components/bench-charts").then((m) => ({ default: m.AppBars }))
)
const PlatformColumns = lazy(() =>
  import("@/components/bench-charts").then((m) => ({
    default: m.PlatformColumns,
  }))
)

/** Five rows and an axis. Three apps get the same frame, so switching never jumps. */
const APP_CHART_HEIGHT = 5 * 36 + 28

function Frame({
  title,
  note,
  lead,
  height,
  children,
}: {
  title: string
  note: string
  lead?: ReactNode
  height: number
  children: ReactNode
}) {
  return (
    <div className="panel min-w-0 p-4 sm:p-5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3">
        <h4 className="text-[15px] font-medium text-foreground">{title}</h4>
        {lead}
      </div>
      <p className="mt-0.5 text-[13px] leading-[1.5] text-muted-foreground">
        {note}
      </p>
      <div className="mt-4" style={{ height }}>
        <Suspense>{children}</Suspense>
      </div>
    </div>
  )
}

/** Yap beside other apps, with the whole range of the difference in the corner. */
export function AppPanel({ chart }: { chart: Chart }) {
  return (
    <Frame
      title={chart.title}
      note={chart.note}
      height={APP_CHART_HEIGHT}
      lead={
        <p className="text-[13px] whitespace-nowrap text-muted-foreground max-[379px]:mt-1 max-[379px]:basis-full">
          <span
            className={cn(
              "mr-0.5 font-heading text-[22px] leading-none font-medium tracking-[-0.02em]",
              chart.behind ? "text-foreground" : "text-yap"
            )}
          >
            {chart.lead}
          </span>{" "}
          {chart.leadNote}
        </p>
      }
    >
      <AppBars chart={chart} />
    </Frame>
  )
}

export function PlatformPanel({ chart }: { chart: PlatformChart }) {
  return (
    <Frame title={chart.title} note={chart.note} height={208}>
      <PlatformColumns chart={chart} />
    </Frame>
  )
}
