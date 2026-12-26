import { lazy, Suspense } from "react"

import type { Chart } from "@/lib/benchmarks"

/* Recharts is heavier than the rest of the page and sits far below the fold, so
   the plots load on their own. Every frame has its final height from the start. */
const AppBars = lazy(() =>
  import("@/components/bench-charts").then((m) => ({ default: m.AppBars }))
)

/** Five rows and an axis. */
const HEIGHT = 5 * 36 + 28

/** Yap beside other apps, with the whole range of the difference in the corner. */
export function ChartPanel({ chart }: { chart: Chart }) {
  return (
    <div className="panel min-w-0 p-4 sm:p-5">
      <div className="flex flex-wrap items-baseline justify-between gap-x-3">
        <h3 className="text-[15px] font-medium text-foreground">
          {chart.title}
        </h3>
        <p className="text-[13px] whitespace-nowrap text-muted-foreground max-[379px]:mt-1 max-[379px]:basis-full">
          <span className="mr-0.5 font-heading text-[22px] leading-none font-medium tracking-[-0.02em] text-yap">
            {chart.lead}
          </span>{" "}
          {chart.leadNote}
        </p>
      </div>
      <p className="mt-0.5 text-[13px] leading-[1.5] text-muted-foreground">
        {chart.note}
      </p>
      <div className="mt-4" style={{ height: HEIGHT }}>
        <Suspense>
          <AppBars chart={chart} />
        </Suspense>
      </div>
    </div>
  )
}
