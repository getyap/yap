import { useEffect, useRef, useState } from "react"
import {
  Tabs,
  TabsIndicator,
  TabsList,
  TabsPanel,
  TabsTab,
} from "@ui-sdk/react/tabs"
import { Check, Copy, Terminal } from "lucide-react"

import { Button } from "@workspace/ui/components/button"

import { AppleLogo, PlatformLogo, WindowsLogo } from "@/components/brand-logos"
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
              <Check className="size-3.5 text-yap" aria-hidden="true" />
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

const LOGOS = {
  macos: <AppleLogo className="-mt-0.5 size-4" />,
  windows: <WindowsLogo className="size-[15px]" />,
  linux: undefined,
}

/** One system's download, and how to get going. */
function Details({ id }: { id: Platform }) {
  const info = PLATFORMS[id]
  return (
    <>
      <div className="flex flex-col justify-between gap-x-16 gap-y-7 lg:flex-row lg:items-start">
        <div className="max-w-[60ch] text-[15px] leading-[1.6]">
          <p className="font-medium text-foreground">{info.requirements}</p>
          <p className="mt-1.5 text-pretty text-muted-foreground">
            {info.steps.split(/(yap\u00a0--toggle)/).map((part, i) =>
              i % 2 ? (
                <code
                  key={i}
                  className="font-mono text-[13.5px] whitespace-nowrap text-foreground/90"
                >
                  {part}
                </code>
              ) : (
                part
              )
            )}
          </p>
        </div>

        <div className="flex shrink-0 flex-col items-start gap-3 lg:items-end">
          <Cta href={info.downloadUrl} icon={LOGOS[id]} download>
            {info.downloadLabel}
          </Cta>
          <p className="text-[13px] text-muted-foreground">
            {VERSION} · {info.size} ·{" "}
            <a
              href={RELEASE_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="text-foreground/85 underline decoration-white/25 underline-offset-3 transition-colors duration-150 hover:text-foreground hover:decoration-white/60"
            >
              Release notes
            </a>
          </p>
        </div>
      </div>

      {info.commands.map((c) => (
        <div key={c.label} className="mt-8">
          <CommandBar {...c} />
        </div>
      ))}
    </>
  )
}

type InstallSectionProps = {
  platform: Platform
  onPlatformChange: (platform: Platform) => void
}

export function InstallSection({
  platform,
  onPlatformChange,
}: InstallSectionProps) {
  return (
    <section id="install" className="section">
      <div className="site-container">
        <Tabs
          value={platform}
          onValueChange={(value) => {
            if (value) onPlatformChange(value as Platform)
          }}
          className="panel p-5 min-[360px]:p-7 sm:p-10"
        >
          <div className="flex flex-col justify-between gap-6 sm:flex-row sm:items-end">
            <div className="max-w-xl">
              <h2 className="section-heading section-title">
                Ready in thirty seconds.
              </h2>
              <p className="mt-3 text-[15px] leading-[1.6] text-muted-foreground">
                Download it, open it, say hello. Free and open source, on all
                three.
              </p>
            </div>

            <TabsList
              aria-label="Choose your platform"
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

          <div className="tab-stack mt-8 border-t border-border pt-8">
            {/* Holds room for the longest one, so switching never moves the page. */}
            {PLATFORM_ORDER.map((id) => (
              <div key={id} aria-hidden="true" inert className="invisible">
                <Details id={id} />
              </div>
            ))}
            {PLATFORM_ORDER.map((id) => (
              <TabsPanel key={id} value={id} className="outline-none">
                <Details id={id} />
              </TabsPanel>
            ))}
          </div>
        </Tabs>
      </div>
    </section>
  )
}
