import { useState } from "react"
import { Check, Copy, Terminal } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { Cta } from "@/components/cta"
import {
  PLATFORMS,
  PLATFORM_ORDER,
  RELEASE_URL,
  VERSION,
  detectPlatform,
  type Platform,
} from "@/lib/release"

function CommandBar({ label, command }: { label: string; command: string }) {
  const [copied, setCopied] = useState(false)

  const handleCopy = () => {
    void navigator.clipboard?.writeText(command).catch(() => {})
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1600)
  }

  return (
    <div>
      <div className="flex items-center gap-2 text-[12.5px] text-muted-foreground">
        <Terminal className="size-3.5" />
        <span>{label}</span>
      </div>
      <div className="mt-2.5 flex items-center justify-between gap-3 rounded-[10px] border border-white/[0.08] bg-[#050608] px-4 py-3">
        <code className="min-w-0 overflow-x-auto font-mono text-[12.5px] whitespace-nowrap text-[#cbd5e1]">
          {command}
        </code>
        <button
          type="button"
          onClick={handleCopy}
          aria-label={`Copy ${label.toLowerCase()} command`}
          className="inline-flex h-8 shrink-0 cursor-pointer items-center gap-1.5 rounded-[7px] border border-white/10 bg-white/[0.05] px-2.5 text-[12px] font-medium text-foreground/90 transition-colors hover:bg-white/[0.1]"
        >
          {copied ? (
            <>
              <Check className="size-3.5 text-[#5eead4]" />
              <span>Copied</span>
            </>
          ) : (
            <>
              <Copy className="size-3.5" />
              <span>Copy</span>
            </>
          )}
        </button>
      </div>
    </div>
  )
}

export function InstallSection() {
  const [detected] = useState(detectPlatform)
  const [platform, setPlatform] = useState<Platform>(detected ?? "macos")

  const info = PLATFORMS[platform]

  return (
    <section
      id="install"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="rounded-[16px] border border-white/[0.09] bg-[#0b0d12] p-7 sm:p-10">
          <div className="flex flex-col justify-between gap-6 sm:flex-row sm:items-end">
            <div className="max-w-xl">
              <h2 className="section-heading text-[28px] leading-[1.15] text-foreground sm:text-[36px]">
                Ready in thirty seconds.
              </h2>
              <p className="mt-3 text-[15px] leading-[1.6] text-muted-foreground">
                Native on macOS, Windows, and Linux. Free and open source.
              </p>
            </div>

            <div
              role="tablist"
              aria-label="Choose your platform"
              className="inline-flex w-fit shrink-0 rounded-full border border-white/[0.09] bg-[#050608] p-1"
            >
              {PLATFORM_ORDER.map((id) => {
                const selected = id === platform
                return (
                  <button
                    key={id}
                    type="button"
                    role="tab"
                    aria-selected={selected}
                    aria-controls="install-panel"
                    onClick={() => setPlatform(id)}
                    className={cn(
                      "h-8 cursor-pointer rounded-full px-3.5 text-[13px] font-medium transition-colors sm:px-4",
                      selected
                        ? "bg-white/[0.09] text-foreground"
                        : "text-muted-foreground hover:text-foreground"
                    )}
                  >
                    {PLATFORMS[id].label}
                  </button>
                )
              })}
            </div>
          </div>

          <div
            id="install-panel"
            role="tabpanel"
            aria-label={`${info.label} install`}
            className="mt-8 border-t border-white/[0.08] pt-7"
          >
            <div className="flex flex-col justify-between gap-8 lg:flex-row lg:items-start">
              <div className="max-w-xl">
                <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-[12.5px] text-muted-foreground">
                  <span className="font-medium text-foreground/90">
                    {info.requirements}
                  </span>
                  <span aria-hidden className="text-white/20">
                    ·
                  </span>
                  <span>{info.stack}</span>
                  {detected === platform && (
                    <span className="rounded-full border border-[#5eead4]/25 bg-[#5eead4]/[0.06] px-2 py-0.5 text-[11.5px] text-[#5eead4]">
                      Detected
                    </span>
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
                          <span key={k} className="flex items-center gap-1">
                            {i > 0 && (
                              <span className="text-xs text-muted-foreground">
                                +
                              </span>
                            )}
                            <kbd className="kbd">{k}</kbd>
                          </span>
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
          </div>
        </div>
      </div>
    </section>
  )
}
