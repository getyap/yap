import { useEffect, useRef, useState } from "react"
import { ArrowUpRight } from "lucide-react"

import { Badge } from "@workspace/ui/components/badge"
import { cn } from "@workspace/ui/lib/utils"

import { REPO_URL, VERSION } from "@/lib/release"

const NAV_LINKS = [
  { id: "use-cases", label: "Use cases", className: "hidden lg:inline" },
  { id: "hud", label: "How it feels", className: "hidden md:inline" },
  { id: "models", label: "Models", className: "hidden sm:inline" },
  { id: "benchmarks", label: "Benchmarks", className: "" },
  { id: "install", label: "Install", className: "" },
]

/** The section crossing the middle of the screen, and where its link sits. */
function useCurrentLink() {
  const nav = useRef<HTMLElement>(null)
  const [current, setCurrent] = useState<{
    id: string
    left: number
    width: number
  } | null>(null)

  useEffect(() => {
    const io = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          const { id } = entry.target
          if (entry.isIntersecting) {
            const link = nav.current?.querySelector<HTMLElement>(
              `a[href="#${id}"]`
            )
            setCurrent(
              link?.offsetWidth
                ? { id, left: link.offsetLeft, width: link.offsetWidth }
                : null
            )
          } else {
            setCurrent((now) => (now?.id === id ? null : now))
          }
        }
      },
      { rootMargin: "-45% 0px -54% 0px" }
    )
    document
      .querySelectorAll("main section[id]")
      .forEach((section) => io.observe(section))
    return () => io.disconnect()
  }, [])

  return { nav, current }
}

export function SiteHeader() {
  const { nav, current } = useCurrentLink()
  // The line fades out where it was instead of sliding away to nowhere.
  const [last, setLast] = useState(current)
  if (current && current !== last) setLast(current)

  return (
    <header className="sticky top-0 z-40 border-b border-border bg-background/75 backdrop-blur-md">
      <div className="site-container flex h-15 items-center justify-between gap-4">
        <a
          href="#top"
          className="inline-flex flex-none items-center gap-2.5 text-[15px] font-medium tracking-[-0.015em] text-foreground"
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
            className="hidden border-border text-[11.5px] font-normal text-muted-foreground sm:inline-flex"
          >
            {VERSION}
          </Badge>
        </a>

        <nav
          ref={nav}
          aria-label="Primary"
          className="relative flex h-full items-center gap-4 text-[13.5px] text-muted-foreground max-[359px]:gap-3 max-[359px]:text-[13px] sm:gap-7"
        >
          {NAV_LINKS.map((link) => (
            <a
              key={link.id}
              href={`#${link.id}`}
              aria-current={current?.id === link.id ? "location" : undefined}
              className={cn(
                "transition-colors duration-150 hover:text-foreground aria-[current]:text-foreground",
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
            className="inline-flex items-center gap-1 transition-colors duration-150 hover:text-foreground"
          >
            <span>GitHub</span>
            <ArrowUpRight className="size-3.5 opacity-70" aria-hidden="true" />
          </a>
          <span
            aria-hidden="true"
            className="absolute -bottom-px left-0 h-px bg-foreground transition-[translate,width,opacity] duration-300 ease-out"
            style={{
              translate: `${last?.left ?? 0}px 0`,
              width: last?.width ?? 0,
              opacity: current ? 1 : 0,
            }}
          />
        </nav>
      </div>
    </header>
  )
}
