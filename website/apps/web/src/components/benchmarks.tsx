import { useState } from "react"
import {
  Tabs,
  TabsIndicator,
  TabsList,
  TabsPanel,
  TabsTab,
} from "@ui-sdk/react/tabs"

import { cn } from "@workspace/ui/lib/utils"

import { AppPanel } from "@/components/chart-panel"
import { PlatformMeasurements } from "@/components/platform-measurements"
import { BENCHES, METHOD, type Vitals } from "@/lib/benchmarks"
import { PLATFORMS, PLATFORM_ORDER, type Platform } from "@/lib/release"

const plural = (n: number, one: string, many: string) =>
  `${n} ${n === 1 ? one : many}`

function VitalsStrip({ vitals }: { vitals: Vitals[] }) {
  return (
    <ul className="grid grid-cols-1 gap-px overflow-hidden rounded-[14px] border border-border bg-border sm:auto-cols-fr sm:grid-flow-col sm:grid-cols-none">
      {vitals.map((app) => (
        <li
          key={app.name}
          className="flex items-baseline justify-between gap-3 bg-card px-4 py-2.5 sm:flex-col sm:justify-start sm:gap-0.5 sm:px-5 sm:py-4"
        >
          <span
            className={cn(
              "text-[13.5px]",
              app.name === "Yap"
                ? "font-medium text-foreground"
                : "text-muted-foreground"
            )}
          >
            {app.name}
          </span>
          <span className="tabular text-[13.5px] sm:contents">
            <span
              className={cn(
                "font-medium sm:text-[17px]",
                app.name === "Yap" && "text-yap"
              )}
            >
              {plural(app.threads, "thread", "threads")}
            </span>
            <span className="text-muted-foreground max-sm:before:content-['_·_'] sm:text-[13px]">
              {plural(app.processes, "process", "processes")}
            </span>
          </span>
        </li>
      ))}
    </ul>
  )
}

export function Benchmarks({ platform }: { platform: Platform }) {
  // Follows the rest of the page until someone looks around in here. Peeking at
  // another system's numbers shouldn't change which download they're offered.
  const [picked, setPicked] = useState<Platform | null>(null)
  const shown = picked ?? platform

  return (
    <section id="benchmarks" className="section">
      <div className="site-container">
        <Tabs
          value={shown}
          onValueChange={(value) => {
            if (value) setPicked(value as Platform)
          }}
        >
          <div className="flex flex-col justify-between gap-6 md:flex-row md:items-end">
            <div className="max-w-2xl">
              <h2 className="section-heading section-title">
                Tiny next to the rest.
              </h2>
              <p className="section-lede">
                Yap runs all day, so it should barely be there. Here it is
                beside the others on all three systems. Shorter is better.
              </p>
            </div>
            <TabsList
              aria-label="Show measurements for"
              className="w-fit shrink-0 flex-nowrap"
            >
              <TabsIndicator />
              {PLATFORM_ORDER.map((id) => (
                <TabsTab key={id} value={id}>
                  {PLATFORMS[id].label}
                </TabsTab>
              ))}
            </TabsList>
          </div>

          <div className="mt-10">
            {PLATFORM_ORDER.map((id) => (
              <TabsPanel key={id} value={id} className="outline-none">
                <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
                  {BENCHES[id].charts.map((chart) => (
                    <AppPanel key={chart.title} chart={chart} />
                  ))}
                </div>
              </TabsPanel>
            ))}
          </div>

          {/* All three sit in one cell, so the longest one sets the height for good. */}
          <div className="mt-4 grid">
            {PLATFORM_ORDER.map((id) => {
              const { machine, vitals, notes } = BENCHES[id]
              return (
                <div
                  key={id}
                  data-bench-notes={id}
                  className={cn(
                    "min-w-0 [grid-area:1/1]",
                    id !== shown && "invisible"
                  )}
                >
                  <VitalsStrip vitals={vitals} />
                  <div className="footnote grid gap-1.5">
                    <p>
                      <span className="text-foreground/85">{machine}.</span>{" "}
                      {notes[0]}
                    </p>
                    {notes.slice(1).map((note) => (
                      <p key={note}>{note}</p>
                    ))}
                    <p>{METHOD}</p>
                  </div>
                </div>
              )
            })}
          </div>
        </Tabs>

        <PlatformMeasurements />
      </div>
    </section>
  )
}
