import { ArrowUpRight } from "lucide-react"

const REPO_URL = "https://github.com/mohiwalla/fishpr-mac"

export function SiteHeader() {
  return (
    <header className="sticky top-0 z-40 border-b border-white/[0.06] bg-[#050608]/75 backdrop-blur-md">
      <div className="site-container flex h-15 items-center justify-between gap-4">
        <a
          href="#top"
          className="inline-flex items-center gap-2.5 text-[15px] font-medium tracking-[-0.015em] text-foreground"
        >
          <img
            src="/icon.png"
            alt=""
            width={22}
            height={22}
            className="size-[22px] rounded-[5px] object-contain"
          />
          <span className="font-heading font-medium">fishpr</span>
          <span className="hidden rounded-full border border-white/10 bg-white/[0.04] px-2 py-0.5 font-mono text-[11px] text-muted-foreground sm:inline-block">
            v0.2.0
          </span>
        </a>

        <nav
          aria-label="Primary"
          className="flex items-center gap-4 text-[13.5px] text-muted-foreground sm:gap-7"
        >
          <a
            href="#hud"
            className="hidden transition-colors hover:text-foreground sm:inline"
          >
            Interface
          </a>
          <a
            href="#benchmarks"
            className="transition-colors hover:text-foreground"
          >
            Benchmarks
          </a>
          <a
            href="#architecture"
            className="hidden transition-colors hover:text-foreground md:inline"
          >
            Architecture
          </a>
          <a
            href="#install"
            className="transition-colors hover:text-foreground"
          >
            Install
          </a>
          <a
            href={REPO_URL}
            target="_blank"
            rel="noreferrer"
            className="inline-flex items-center gap-1 transition-colors hover:text-foreground"
          >
            <span>GitHub</span>
            <ArrowUpRight className="size-3.5 opacity-70" />
          </a>
        </nav>
      </div>
    </header>
  )
}
