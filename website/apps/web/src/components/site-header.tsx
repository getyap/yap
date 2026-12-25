import { ArrowUpRight } from "lucide-react"

import { Badge } from "@workspace/ui/components/badge"
import { cn } from "@workspace/ui/lib/utils"

import { REPO_URL, VERSION } from "@/lib/release"

const NAV_LINKS = [
  { href: "#use-cases", label: "Use cases", className: "hidden lg:inline" },
  { href: "#hud", label: "How it works", className: "hidden md:inline" },
  { href: "#models", label: "Models", className: "hidden sm:inline" },
  { href: "#benchmarks", label: "Benchmarks", className: "" },
  { href: "#install", label: "Install", className: "" },
]

export function SiteHeader() {
  return (
    <header className="sticky top-0 z-40 border-b border-white/[0.06] bg-background/75 backdrop-blur-md">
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
            className="size-[22px] object-contain"
          />
          <span className="font-heading font-medium">Yap</span>
          <Badge
            variant="outline"
            className="hidden border-white/10 bg-white/[0.04] text-[11.5px] font-normal text-muted-foreground sm:inline-flex"
          >
            {VERSION}
          </Badge>
        </a>

        <nav
          aria-label="Primary"
          className="flex items-center gap-4 text-[13.5px] text-muted-foreground sm:gap-7"
        >
          {NAV_LINKS.map((link) => (
            <a
              key={link.href}
              href={link.href}
              className={cn(
                "transition-colors hover:text-foreground",
                link.className
              )}
            >
              {link.label}
            </a>
          ))}
          <a
            href={REPO_URL}
            target="_blank"
            rel="noopener noreferrer"
            className="inline-flex items-center gap-1 transition-colors hover:text-foreground"
          >
            <span>GitHub</span>
            <ArrowUpRight className="size-3.5 opacity-70" aria-hidden="true" />
          </a>
        </nav>
      </div>
    </header>
  )
}
