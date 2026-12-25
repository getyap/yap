import { useState } from "react"
import { Cloud, Laptop, Mic } from "lucide-react"
import {
  Tabs,
  TabsIndicator,
  TabsList,
  TabsPanel,
  TabsTab,
} from "@ui-sdk/react/tabs"

import { Badge } from "@workspace/ui/components/badge"
import { Switch } from "@workspace/ui/components/switch"
import { cn } from "@workspace/ui/lib/utils"

import { MODEL_LINEUPS } from "@/lib/models"
import { PLATFORMS, PLATFORM_ORDER, type Platform } from "@/lib/release"

const PROMISES = [
  {
    title: "What you say at home stays at home",
    body: "Pick a model on your computer and your voice never leaves it. If the model trips up, Yap won't sneak off to the cloud behind your back.",
  },
  {
    title: "Tidies up after itself",
    body: "Only one model is awake at a time, and after ten quiet minutes it gives the memory back.",
  },
]

/** Pull the plug and see where your voice goes instead. */
function Route({ backup, fallback }: { backup: string; fallback: string }) {
  const [online, setOnline] = useState(true)
  const stop = (Icon: typeof Cloud, label: string, on: boolean) => (
    <span
      className={cn(
        "relative grid size-11 place-items-center rounded-[12px] border transition-[border-color,background-color,color] duration-200",
        on ? "border-yap/45 bg-yap/12 text-yap" : "border-border text-white/45"
      )}
    >
      <Icon className="size-[19px]" strokeWidth={1.8} />
      <span
        className={cn(
          "absolute top-full mt-2 text-[12.5px] leading-[1.3] whitespace-nowrap transition-colors duration-200",
          on ? "text-foreground" : "text-white/55"
        )}
      >
        {label}
      </span>
    </span>
  )

  return (
    <div className="mt-6 rounded-[12px] border border-border bg-background p-4">
      <div
        aria-hidden="true"
        className="grid grid-cols-[44px_1fr_44px_1fr_44px] items-center gap-2 px-5 pt-1.5 pb-8"
      >
        {stop(Cloud, "Yap Cloud", online)}
        <span data-on={online} className="route-line route-line-left" />
        <span className="grid size-11 place-items-center rounded-full bg-foreground text-background">
          <Mic className="size-[19px]" strokeWidth={2} />
        </span>
        <span data-on={!online} className="route-line" />
        {stop(Laptop, backup, !online)}
      </div>
      <label className="flex cursor-pointer items-center justify-between gap-3 border-t border-border pt-3.5 text-[14px] font-medium select-none">
        Wi-Fi
        <Switch
          checked={online}
          onCheckedChange={setOnline}
          className="cursor-pointer data-checked:bg-yap"
        />
      </label>
      <p
        role="status"
        className="mt-1.5 min-h-[42px] text-[13.5px] leading-[21px] text-balance text-muted-foreground"
      >
        {online ? "All good. Yap Cloud is listening." : fallback}
      </p>
    </div>
  )
}

function OurPick({ className }: { className?: string }) {
  return (
    <Badge
      variant="outline"
      className={cn("border-yap/30 bg-yap/10 font-normal text-yap", className)}
    >
      Our pick
    </Badge>
  )
}

type Props = {
  platform: Platform
  onPlatformChange: (platform: Platform) => void
}

export function ModelsSection({ platform, onPlatformChange }: Props) {
  return (
    <section id="models" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Free in the cloud, or private on your computer.
          </h2>
          <p className="section-lede">
            Yap Cloud works the second you install. Want your voice to stay
            home? Download a model and unplug the internet.
          </p>
        </div>

        <div className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="panel flex flex-col p-6 sm:p-7 lg:col-span-4">
            <div className="flex items-center gap-2.5">
              <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                Yap Cloud
              </h3>
              <Badge
                variant="outline"
                className="border-border font-normal text-muted-foreground"
              >
                Default
              </Badge>
            </div>
            <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
              Listens along while you talk, so it's nearly done by the time you
              let go.
            </p>
            <dl className="mt-6 divide-y divide-border border-y border-border text-[14px]">
              {[
                ["Price", "Free"],
                ["Let go to typed", "0.7–1.0 s"],
                ["Languages", "Multilingual"],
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
            <div className="lg:mt-auto">
              <Route
                backup={MODEL_LINEUPS[platform].backup}
                fallback={MODEL_LINEUPS[platform].fallback}
              />
            </div>
          </div>

          <Tabs
            value={platform}
            onValueChange={(value) => {
              if (value) onPlatformChange(value as Platform)
            }}
            className="panel flex flex-col p-6 sm:p-7 lg:col-span-8"
          >
            <div className="flex flex-col justify-between gap-4 sm:flex-row sm:items-start">
              <div>
                <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                  On your computer
                </h3>
                <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
                  Works on planes, in tunnels and in cabins in the woods.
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
                Install) never moves the page. Shorter lists stretch to fit. */}
            <div className="mt-5 grid min-h-[577px] min-[380px]:min-h-[469px] sm:min-h-[391px]">
              {PLATFORM_ORDER.map((id) => (
                <TabsPanel
                  key={id}
                  value={id}
                  className="flex flex-col outline-none"
                >
                  <ul className="flex flex-1 flex-col divide-y divide-border border-t border-border">
                    {MODEL_LINEUPS[id].models.map((model) => (
                      <li
                        key={model.name}
                        data-model-row=""
                        className="flex min-h-[96px] flex-1 items-center justify-between gap-4 min-[380px]:min-h-[78px] sm:min-h-[65px]"
                      >
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[14.5px] font-medium text-foreground">
                            {model.name}
                            {model.recommended && (
                              <OurPick className="max-sm:hidden" />
                            )}
                          </div>
                          <div className="text-[13px] leading-[1.5] text-muted-foreground">
                            {model.traits} · {model.languages}
                          </div>
                        </div>
                        <div className="tabular flex shrink-0 flex-col items-end gap-1 text-[13.5px] text-foreground/85">
                          {model.size}
                          {model.recommended && (
                            <OurPick className="sm:hidden" />
                          )}
                        </div>
                      </li>
                    ))}
                  </ul>
                  {MODEL_LINEUPS[id].note && (
                    <p className="border-t border-border pt-5 text-[14px] leading-[1.6] text-pretty text-muted-foreground">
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
              <dd className="mt-1.5 max-w-[60ch] text-[14px] leading-[1.6] text-balance text-muted-foreground">
                {item.body}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </section>
  )
}
