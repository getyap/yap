import { useState } from "react"
import { Check, Copy, Terminal } from "lucide-react"

import { Cta } from "@/components/cta"

const DMG_URL =
  "https://github.com/mohiwalla/fishpr-mac/releases/download/v0.2.0/fishpr-v0.2.0.dmg"
const RELEASE_URL =
  "https://github.com/mohiwalla/fishpr-mac/releases/tag/v0.2.0"

const BUILD_CMD =
  "git clone https://github.com/mohiwalla/fishpr-mac.git && cd fishpr-mac && ./scripts/build-app.sh --install"

export function InstallSection() {
  const [copied, setCopied] = useState(false)

  const handleCopy = () => {
    void navigator.clipboard?.writeText(BUILD_CMD).catch(() => {})
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1600)
  }

  return (
    <section
      id="install"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="rounded-[16px] border border-white/[0.09] bg-[#0b0d12] p-7 sm:p-10">
          <div className="flex flex-col justify-between gap-8 lg:flex-row lg:items-center">
            <div className="max-w-xl">
              <h2 className="section-heading text-[28px] leading-[1.15] text-foreground sm:text-[36px]">
                Install fishpr in thirty seconds.
              </h2>
              <p className="mt-3 text-[15px] leading-[1.6] text-muted-foreground">
                Download the 3.1 MB disk image, drag{" "}
                <code className="font-mono text-foreground/90">fishpr.app</code>{" "}
                to Applications, and grant Microphone + Accessibility in
                Settings. Built-in GitHub Releases updates keep it current.
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-3">
              <Cta href={DMG_URL} icon="download" download>
                Download fishpr v0.2.0
              </Cta>
              <Cta href={RELEASE_URL} variant="link">
                Release notes
              </Cta>
            </div>
          </div>

          {/* Build from source command bar */}
          <div className="mt-8 border-t border-white/[0.08] pt-6">
            <div className="flex items-center gap-2 text-[12.5px] text-muted-foreground">
              <Terminal className="size-3.5" />
              <span>Or build locally with Swift 6 (macOS 14+, Apple Silicon)</span>
            </div>
            <div className="mt-2.5 flex items-center justify-between gap-3 rounded-[10px] border border-white/[0.08] bg-[#050608] px-4 py-3">
              <code className="overflow-x-auto font-mono text-[12.5px] whitespace-nowrap text-[#cbd5e1]">
                {BUILD_CMD}
              </code>
              <button
                type="button"
                onClick={handleCopy}
                aria-label="Copy build command"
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
        </div>
      </div>
    </section>
  )
}
