import {
  Tabs,
  TabsIndicator,
  TabsList,
  TabsPanel,
  TabsTab,
} from "@ui-sdk/react/tabs"

import { Badge } from "@workspace/ui/components/badge"

import { MODEL_LINEUPS } from "@/lib/models"
import { PLATFORMS, PLATFORM_ORDER, type Platform } from "@/lib/release"

const PROMISES = [
  {
    title: "Audio stays put",
    body: "With a local model, your voice never leaves your computer. Yap won't quietly switch to the cloud if the model fails.",
  },
  {
    title: "Light when idle",
    body: "One model is loaded at a time, and it's unloaded after 10 minutes without use.",
  },
]

type Props = {
  platform: Platform
  onPlatformChange: (platform: Platform) => void
}

export function ModelsSection({ platform, onPlatformChange }: Props) {
  return (
    <section
      id="models"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-balance text-foreground sm:text-[38px]">
            Free in the cloud, or private on your computer.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Yap Cloud works the moment you install. Download a model when you
            want your audio to stay with you.
          </p>
        </div>

        <div className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="flex flex-col rounded-[16px] border border-white/[0.09] bg-[#090b10] p-6 sm:p-7 lg:col-span-4">
            <div className="flex items-center gap-2.5">
              <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                Yap Cloud
              </h3>
              <Badge
                variant="outline"
                className="border-white/10 bg-white/[0.04] font-normal text-muted-foreground"
              >
                Default
              </Badge>
            </div>
            <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
              Streams while you talk, so most of the work is done when you let
              go.
            </p>
            <dl className="mt-6 divide-y divide-white/[0.07] border-y border-white/[0.07] text-[14px]">
              {[
                ["Price", "Free"],
                ["Text after release", "0.7–1.0 s"],
                ["Languages", "Multilingual"],
                ["Download", "None"],
              ].map(([label, value]) => (
                <div
                  key={label}
                  className="flex items-baseline justify-between gap-4 py-3"
                >
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="tabular text-foreground">{value}</dd>
                </div>
              ))}
            </dl>
            <p className="mt-6 text-[14px] leading-[1.6] text-muted-foreground lg:mt-auto lg:pt-6">
              {MODEL_LINEUPS[platform].fallback}
            </p>
          </div>

          <Tabs
            value={platform}
            onValueChange={(value) => {
              if (value) onPlatformChange(value as Platform)
            }}
            className="flex flex-col rounded-[16px] border border-white/[0.09] bg-[#090b10] p-6 sm:p-7 lg:col-span-8"
          >
            <div className="flex flex-col justify-between gap-4 sm:flex-row sm:items-start">
              <div>
                <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                  On your computer
                </h3>
                <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
                  {MODEL_LINEUPS[platform].runtime}
                </p>
              </div>
              <TabsList
                aria-label="Show models for"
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

            {/* Sized for the six macOS rows, so switching platform (here or in
                Install) never moves the page. */}
            <div className="mt-5 min-h-[577px] min-[380px]:min-h-[469px] sm:min-h-[391px]">
              {PLATFORM_ORDER.map((id) => (
                <TabsPanel key={id} value={id} className="outline-none">
                  <ul className="divide-y divide-white/[0.07] border-t border-white/[0.07]">
                    {MODEL_LINEUPS[id].models.map((model) => (
                      <li
                        key={model.name}
                        data-model-row=""
                        className="flex h-[96px] items-center justify-between gap-4 min-[380px]:h-[78px] sm:h-[65px]"
                      >
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[14.5px] font-medium text-foreground">
                            {model.name}
                            {model.recommended && (
                              <Badge
                                variant="outline"
                                className="border-chart-2/30 bg-chart-2/10 font-normal text-chart-2"
                              >
                                Recommended
                              </Badge>
                            )}
                          </div>
                          <div className="text-[13px] leading-[1.5] text-muted-foreground">
                            <span className="tabular min-[380px]:hidden">
                              {model.size} ·{" "}
                            </span>
                            {model.traits} · {model.languages}
                          </div>
                        </div>
                        <div className="tabular hidden shrink-0 text-[13.5px] text-foreground/85 min-[380px]:block">
                          {model.size}
                        </div>
                      </li>
                    ))}
                  </ul>
                  {MODEL_LINEUPS[id].note && (
                    <p className="max-w-[56ch] border-t border-white/[0.07] pt-5 text-[14px] leading-[1.6] text-muted-foreground">
                      {MODEL_LINEUPS[id].note}
                    </p>
                  )}
                </TabsPanel>
              ))}
            </div>
          </Tabs>
        </div>

        <dl className="mt-8 grid grid-cols-1 gap-x-8 gap-y-6 md:grid-cols-2">
          {PROMISES.map((item) => (
            <div key={item.title}>
              <dt className="text-[14.5px] font-medium text-foreground">
                {item.title}
              </dt>
              <dd className="mt-1.5 max-w-[60ch] text-[14px] leading-[1.6] text-muted-foreground">
                {item.body}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </section>
  )
}
