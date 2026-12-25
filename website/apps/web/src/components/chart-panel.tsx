import { lazy, Suspense, type ReactNode } from "react"

import type { Chart, PLATFORM_CHARTS } from "@/lib/benchmarks"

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

function Frame({
  heading,
  height,
  children,
}: {
  heading: ReactNode
  height: number
  children: ReactNode
}) {
  return (
    <div className="panel min-w-0 p-4 sm:p-5">
      {heading}
      <div className="mt-4" style={{ height }}>
        <Suspense>{children}</Suspense>
      </div>
    </div>
  )
}

/** Yap beside other apps, with the headline difference in the corner. */
export function AppPanel({ chart }: { chart: Chart }) {
  return (
    <Frame
      height={chart.rows.length * 36 + 28}
      heading={
        <div className="flex flex-wrap items-baseline justify-between gap-x-3">
          <h4 className="text-[15px] font-medium text-foreground">
            {chart.title}
          </h4>
          <p className="text-[13px] whitespace-nowrap text-muted-foreground">
            <span className="mr-0.5 font-heading text-[22px] leading-none font-medium tracking-[-0.02em] text-yap">
              {chart.lead}
            </span>{" "}
            {chart.leadNote}
          </p>
        </div>
      }
    >
      <AppBars chart={chart} />
    </Frame>
  )
}

export function PlatformPanel({
  chart,
}: {
  chart: (typeof PLATFORM_CHARTS)[number]
}) {
  return (
    <Frame
      height={224}
      heading={
        <>
          <h4 className="text-[15px] font-medium text-foreground">
            {chart.title}
          </h4>
          <p className="text-[13px] text-muted-foreground">{chart.note}</p>
        </>
      }
    >
      <PlatformColumns chart={chart} />
    </Frame>
  )
}
