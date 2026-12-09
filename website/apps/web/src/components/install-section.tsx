import { Fragment, useEffect, useRef, useState } from "react"
import {
  Tabs,
  TabsIndicator,
  TabsList,
  TabsPanel,
  TabsTab,
} from "@ui-sdk/react/tabs"
import { Check, Copy, Terminal } from "lucide-react"

import { Badge } from "@workspace/ui/components/badge"
import { Button } from "@workspace/ui/components/button"

import { Cta } from "@/components/cta"
import {
  PLATFORMS,
  PLATFORM_ORDER,
  RELEASE_URL,
  VERSION,
  type Platform,
} from "@/lib/release"

function CommandBar({ label, command }: { label: string; command: string }) {
  const [copied, setCopied] = useState(false)
  const timerRef = useRef<number | null>(null)

  useEffect(() => {
    return () => {
      if (timerRef.current !== null) {
        window.clearTimeout(timerRef.current)
      }
    }
  }, [])

  const handleCopy = () => {
    void navigator.clipboard?.writeText(command).catch(() => {})
    setCopied(true)
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current)
    }
    timerRef.current = window.setTimeout(() => {
      setCopied(false)
      timerRef.current = null
    }, 1600)
  }

  return (
    <div>
      <div className="flex items-center gap-2 text-[12.5px] text-muted-foreground">
        <Terminal className="size-3.5" aria-hidden="true" />
        <span>{label}</span>
      </div>
      <div className="mt-2.5 flex items-center justify-between gap-3 rounded-lg border border-border bg-background px-4 py-3">
        <code className="min-w-0 overflow-x-auto font-mono text-[12.5px] whitespace-nowrap text-foreground/85">
          {command}
        </code>
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={handleCopy}
          aria-label={`Copy ${label.toLowerCase()} command`}
          className="h-8 shrink-0 px-2.5 text-[12px]"
        >
          {copied ? (
            <>
              <Check className="size-3.5 text-chart-2" aria-hidden="true" />
              <span>Copied</span>
            </>
          ) : (
            <>
              <Copy className="size-3.5" aria-hidden="true" />
              <span>Copy</span>
            </>
          )}
        </Button>
        <span className="sr-only" aria-live="polite">
          {copied ? `${label} command copied to clipboard` : ""}
        </span>
      </div>
    </div>
  )
}

type InstallSectionProps = {
  platform: Platform
  detected: Platform | null
  onPlatformChange: (platform: Platform) => void
}

export function InstallSection({
  platform,
  detected,
  onPlatformChange,
}: InstallSectionProps) {
  return (
    <section
      id="install"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="rounded-[16px] border border-border bg-card p-7 sm:p-10">
          <Tabs
            value={platform}
            onValueChange={(value) => {
              if (value) onPlatformChange(value as Platform)
            }}
          >
            <div className="flex flex-col justify-between gap-6 sm:flex-row sm:items-end">
              <div className="max-w-xl">
                <h2 className="section-heading text-[28px] leading-[1.15] text-foreground sm:text-[36px]">
                  Ready in thirty seconds.
                </h2>
                <p className="mt-3 text-[15px] leading-[1.6] text-muted-foreground">
                  Native on macOS, Windows, and Linux. Free and open source.
                </p>
              </div>

              <TabsList
                aria-label="Choose your platform"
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

            {PLATFORM_ORDER.map((id) => {
              const info = PLATFORMS[id]
              return (
                <TabsPanel
                  key={id}
                  value={id}
                  className="mt-8 border-t border-border pt-7 outline-none"
                >
                  <div className="flex flex-col justify-between gap-8 lg:flex-row lg:items-start">
                    <div className="max-w-xl">
                      <div className="flex flex-wrap items-center gap-x-3 gap-y-1.5 text-[12.5px] text-muted-foreground">
                        <span className="font-medium text-foreground/90">
                          {info.requirements}
                        </span>
                        <span aria-hidden="true" className="text-white/20">
                          ·
                        </span>
                        <span>{info.stack}</span>
                        {detected === id && (
                          <Badge
                            variant="outline"
                            className="border-chart-2/30 bg-chart-2/10 text-chart-2"
                          >
                            Detected
                          </Badge>
                        )}
                      </div>
                      <p className="mt-3 text-[15px] leading-[1.6] text-muted-foreground">
                        {info.steps}
                      </p>
                      <dl className="mt-5 flex flex-wrap gap-x-6 gap-y-3">
                        {info.shortcuts.map((s) => (
                          <div key={s.label} className="flex flex-col gap-1.5">
                            <dt className="text-[12px] text-muted-foreground">
                              {s.label}
                            </dt>
                            <dd className="flex items-center gap-1">
                              {s.keys.map((k, i) => (
                                <Fragment key={k}>
                                  {i > 0 && (
                                    <span
                                      aria-hidden="true"
                                      className="text-xs text-muted-foreground"
                                    >
                                      +
                                    </span>
                                  )}
                                  <kbd className="kbd">{k}</kbd>
                                </Fragment>
                              ))}
                            </dd>
                          </div>
                        ))}
                      </dl>
                    </div>

                    <div className="flex shrink-0 flex-col gap-2.5 lg:items-end">
                      <div className="flex flex-wrap items-center gap-3">
                        <Cta href={info.downloadUrl} icon="download" download>
                          {info.downloadLabel}
                        </Cta>
                        <Cta href={RELEASE_URL} variant="link">
                          {VERSION} release notes
                        </Cta>
                      </div>
                      <span className="text-[12.5px] text-muted-foreground lg:pr-3">
                        {VERSION} · {info.size} · {info.memory}
                      </span>
                    </div>
                  </div>

                  {info.commands.length > 0 && (
                    <div className="mt-7 flex flex-col gap-5">
                      {info.commands.map((c) => (
                        <CommandBar key={c.label} {...c} />
                      ))}
                    </div>
                  )}
                </TabsPanel>
              )
            })}
          </Tabs>
        </div>
      </div>
    </section>
  )
}
