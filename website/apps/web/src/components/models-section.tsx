import { useState } from "react"
import { AudioLines, Cloud, Wifi, WifiOff } from "lucide-react"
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

import { PlatformLogo } from "@/components/brand-logos"
import { MODEL_LINEUPS, type Lab, type LocalModel } from "@/lib/models"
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

/* svgl has no mark for Underdog, so Bark gets a plain icon instead of a made-up logo. */
const LAB_LOGOS: Partial<Record<Lab, string>> = {
  cohere: "cohere",
  nvidia: "nvidia",
  apple: "apple_dark",
}

function Tile({ lab }: { lab: Lab | "cloud" }) {
  const logo = lab === "cloud" ? undefined : LAB_LOGOS[lab]
  const Icon = lab === "cloud" ? Cloud : AudioLines
  return (
    <span
      aria-hidden="true"
      className="grid size-9 flex-none place-items-center rounded-[10px] border border-border bg-white/[0.045]"
    >
      {logo ? (
        <img
          src={`/logos/${logo}.svg`}
          alt=""
          width={20}
          height={20}
          className="size-5 object-contain"
        />
      ) : (
        <Icon className="size-[18px]" strokeWidth={1.9} />
      )}
    </span>
  )
}

function ModelRow({
  model,
  group,
  picked,
  active,
  onPick,
}: {
  model: LocalModel
  group: string
  picked: boolean
  active: boolean
  onPick: () => void
}) {
  return (
    <li data-model-row="" className="model-row">
      <label className="relative flex h-full cursor-pointer items-center gap-3.5">
        {/* Covers the row, so focusing it never scrolls the page to somewhere else. */}
        <input
          type="radio"
          name={group}
          aria-label={model.name}
          checked={picked}
          onChange={onPick}
          className="absolute inset-0 size-full cursor-pointer appearance-none opacity-0"
        />
        <Tile lab={model.lab} />
        <span data-model-text="" className="min-w-0 flex-1">
          <span className="flex items-center gap-2.5 text-[14.5px] leading-[1.45] font-medium text-foreground">
            {model.name}
            {model.recommended && (
              <Badge variant="success" className="max-sm:hidden">
                Recommended
              </Badge>
            )}
            <Badge
              variant="success"
              className={cn(
                "transition-opacity duration-200 max-sm:hidden",
                !active && "invisible opacity-0"
              )}
            >
              Active
            </Badge>
          </span>
          <span className="block text-[13px] leading-[1.5] text-muted-foreground">
            {model.recommended && (
              <span className="text-green-300 sm:hidden">Recommended · </span>
            )}
            <span className={cn(model.recommended && "max-sm:hidden")}>
              {model.traits} ·{" "}
            </span>
            {model.languages}
            <span className="whitespace-nowrap sm:hidden">
              {" "}
              · {model.size.replace(" ", "\u00a0")}
            </span>
          </span>
        </span>
        <span className="tabular text-[13.5px] text-foreground/85 max-sm:hidden">
          {model.size}
        </span>
        <span
          aria-hidden="true"
          className="model-pick relative size-4 flex-none rounded-full border border-white/25 transition-colors duration-150"
        />
      </label>
    </li>
  )
}

type Props = {
  platform: Platform
  onPlatformChange: (platform: Platform) => void
}

export function ModelsSection({ platform, onPlatformChange }: Props) {
  const [online, setOnline] = useState(true)
  const [picks, setPicks] = useState<Partial<Record<Platform, string>>>({})
  const pickOf = (id: Platform) => picks[id] ?? MODEL_LINEUPS[id].backup

  const { models } = MODEL_LINEUPS[platform]
  const backup = models.find((model) => model.name === pickOf(platform))!
  const listening = [
    {
      lab: "cloud" as const,
      name: "Yap Cloud",
      note: "Listening right now, over Wi-Fi.",
    },
    {
      lab: backup.lab,
      name: backup.name,
      note:
        backup.lab === "apple"
          ? "Steps in for you. Nothing to download."
          : "Steps in for you, once it's downloaded.",
    },
  ]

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
          <div className="panel flex flex-col p-5 sm:p-7 lg:col-span-4">
            <div className="flex items-center gap-2.5">
              <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                Yap Cloud
              </h3>
              <Badge
                variant={online ? "success" : "secondary"}
                className={cn(!online && "text-muted-foreground")}
              >
                {online ? "Active" : "Offline"}
              </Badge>
            </div>
            <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
              Listens along while you talk, so it's nearly done by the time you
              let go.
            </p>
            <dl className="mt-6 divide-y divide-border border-t border-border text-[14px]">
              {[
                ["Price", "Free"],
                ["Let go to typed", "0.7–1.0 s"],
                ["Languages", "Multilingual"],
              ].map(([label, value]) => (
                <div
                  key={label}
                  className="flex h-12 items-center justify-between gap-4 lg:h-[58px]"
                >
                  <dt className="text-muted-foreground">{label}</dt>
                  <dd className="tabular text-foreground">{value}</dd>
                </div>
              ))}
            </dl>

            {/* Pull the plug and see who picks up. Same rows as everything around it. */}
            <label className="flex h-12 cursor-pointer items-center gap-2.5 border-t border-border text-[14px] text-muted-foreground select-none lg:h-[58px]">
              Wi-Fi
              <span aria-hidden="true" className="icon-swap ml-auto">
                <Wifi
                  data-shown={online}
                  className="size-4 text-green-300"
                  strokeWidth={2}
                />
                <WifiOff
                  data-shown={!online}
                  className="size-4"
                  strokeWidth={2}
                />
              </span>
              <Switch
                checked={online}
                onCheckedChange={setOnline}
                className="cursor-pointer data-checked:bg-success"
              />
            </label>
            <div
              aria-hidden="true"
              className="swap flex-1 items-center border-t border-border pt-5 max-[359px]:min-h-[104px] max-lg:min-h-[84px]"
            >
              {listening.map((who, i) => (
                <span
                  key={i}
                  data-shown={online === (i === 0)}
                  className="flex items-center gap-3.5"
                >
                  <Tile lab={who.lab} />
                  <span className="min-w-0">
                    <span className="block text-[14.5px] leading-[1.45] font-medium text-balance">
                      {who.name}
                    </span>
                    <span className="block text-[13px] leading-[1.5] text-muted-foreground">
                      {who.note}
                    </span>
                  </span>
                </span>
              ))}
            </div>
            <p role="status" className="sr-only">
              {online
                ? "All good. Yap Cloud is listening."
                : `Wi-Fi gone? ${backup.name}: ${listening[1].note}`}
            </p>
          </div>

          <Tabs
            value={platform}
            onValueChange={(value) => {
              if (value) onPlatformChange(value as Platform)
            }}
            className="panel flex flex-col p-5 sm:p-7 lg:col-span-8"
          >
            <div className="flex flex-col justify-between gap-4 sm:flex-row sm:items-start">
              <div>
                <div className="flex items-center gap-2.5">
                  <h3 className="text-[16.5px] font-medium tracking-[-0.01em] whitespace-nowrap text-foreground">
                    On your computer
                  </h3>
                  <Badge variant="success">Offline-ready</Badge>
                </div>
                <p className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
                  Pick who takes over on planes and in cabins in the woods.
                </p>
              </div>
              <TabsList
                aria-label="Show models for"
                className="platform-tabs w-fit shrink-0 flex-nowrap"
              >
                <TabsIndicator />
                {PLATFORM_ORDER.map((id) => (
                  <TabsTab key={id} value={id}>
                    <PlatformLogo platform={id} />
                    {PLATFORMS[id].label}
                  </TabsTab>
                ))}
              </TabsList>
            </div>

            <div className="model-list tab-stack mt-5 border-t border-border">
              {PLATFORM_ORDER.map((id) => (
                <TabsPanel key={id} value={id} className="outline-none">
                  <ul aria-label={`Models for ${PLATFORMS[id].label}`}>
                    {MODEL_LINEUPS[id].models.map((model) => {
                      const picked = model.name === pickOf(id)
                      return (
                        <ModelRow
                          key={model.name}
                          model={model}
                          group={`model-${id}`}
                          picked={picked}
                          active={picked && !online}
                          onPick={() =>
                            setPicks((all) => ({ ...all, [id]: model.name }))
                          }
                        />
                      )
                    })}
                  </ul>
                  {MODEL_LINEUPS[id].note && (
                    <div className="model-note">
                      <p className="max-w-[52ch] text-[14px] leading-[1.6] text-pretty text-muted-foreground">
                        {MODEL_LINEUPS[id].note}
                      </p>
                    </div>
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
