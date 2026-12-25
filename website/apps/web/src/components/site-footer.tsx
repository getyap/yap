import { useRef } from "react"
import { ArrowUpRight } from "lucide-react"

import { YapWord } from "@/components/yap-word"
import { useArrival } from "@/lib/hooks"
import {
  PLATFORMS,
  PLATFORM_ORDER,
  RELEASE_URL,
  REPO_URL,
  VERSION,
} from "@/lib/release"

type FooterLink = { label: string; href: string; download?: boolean }

const DOWNLOAD_NAMES = {
  macos: "macOS .dmg",
  windows: "Windows installer",
  linux: "Linux .tar.gz",
}

const COLUMNS: { title: string; links: FooterLink[] }[] = [
  {
    title: "Look around",
    links: [
      { label: "Use cases", href: "#use-cases" },
      { label: "How it feels", href: "#hud" },
      { label: "Cleanup", href: "#cleanup" },
      { label: "Models", href: "#models" },
      { label: "Benchmarks", href: "#benchmarks" },
      { label: "Voice to words", href: "#features" },
      { label: "Install", href: "#install" },
    ],
  },
  {
    title: "Take it home",
    links: PLATFORM_ORDER.map((id) => ({
      label: DOWNLOAD_NAMES[id],
      href: PLATFORMS[id].downloadUrl,
      download: true,
    })),
  },
  {
    title: "Open source",
    links: [
      { label: "GitHub", href: REPO_URL },
      { label: `${VERSION} release`, href: RELEASE_URL },
      {
        label: "Platform parity",
        href: `${REPO_URL}/blob/main/PLATFORM-PARITY.md`,
      },
      { label: "MIT License", href: `${REPO_URL}/blob/main/LICENSE` },
    ],
  },
]

/** The last word. A light follows the pointer along its edges, and it yaps back. */
function Wordmark() {
  const mark = useRef<HTMLDivElement>(null)
  const arrival = useArrival(mark, 0.7)
  return (
    <div
      ref={mark}
      data-arrived={arrival === "here" || undefined}
      className="footer-mark"
      onPointerMove={(event) => {
        const node = mark.current
        if (!node) return
        const box = node.getBoundingClientRect()
        node.style.setProperty("--lamp-x", `${event.clientX - box.left}px`)
        node.style.setProperty("--lamp-y", `${event.clientY - box.top}px`)
      }}
    >
      <YapWord
        aria-label="just yap. Plays a silly sound"
        squash={0.05}
        className="footer-word"
        popsClassName="top-[0.12em] left-[64%]"
      >
        <span data-text="just yap." className="footer-word-text">
          just yap.
        </span>
      </YapWord>
    </div>
  )
}

export function SiteFooter() {
  return (
    <footer className="overflow-hidden border-t border-border pt-16 sm:pt-20">
      <div className="site-container">
        <div className="grid grid-cols-2 gap-x-6 gap-y-12 md:grid-cols-[1.7fr_1fr_1fr_1fr]">
          <div className="max-md:col-span-2">
            <a
              href="#top"
              className="inline-flex items-center gap-2.5 text-[17px] font-medium text-foreground"
            >
              <img
                src="/icon.png"
                alt=""
                width={26}
                height={26}
                className="size-[26px] object-contain"
              />
              <span className="font-heading">Yap</span>
            </a>
            <p className="mt-4 max-w-[30ch] text-[15px] leading-[1.6] text-balance text-muted-foreground">
              For people who think faster than they type. So, people.
            </p>
            <a
              href={RELEASE_URL}
              target="_blank"
              rel="noopener noreferrer"
              className="group mt-6 inline-flex h-8 items-center gap-2 rounded-full border border-white/12 bg-white/[0.03] pr-3 pl-3 text-[13px] font-medium text-foreground transition-[scale,border-color,background-color] duration-150 ease-out hover:border-white/22 hover:bg-white/[0.07] active:scale-[0.96]"
            >
              <span aria-hidden="true" className="footer-live" />
              {VERSION} is out
              <ArrowUpRight
                aria-hidden="true"
                className="size-3.5 text-muted-foreground transition-[translate,color] duration-150 ease-out group-hover:translate-x-px group-hover:-translate-y-px group-hover:text-foreground"
              />
            </a>
          </div>

          {COLUMNS.map((column) => (
            <nav key={column.title} aria-label={column.title}>
              <h2 className="text-[13px] font-medium text-foreground">
                {column.title}
              </h2>
              <ul className="mt-4 grid gap-2.5 text-[14px] text-muted-foreground">
                {column.links.map((link) => {
                  const away = link.href.startsWith("http") && !link.download
                  return (
                    <li key={link.label}>
                      <a
                        href={link.href}
                        download={link.download}
                        target={away ? "_blank" : undefined}
                        rel={away ? "noopener noreferrer" : undefined}
                        className="transition-colors duration-150 hover:text-foreground"
                      >
                        {link.label}
                      </a>
                    </li>
                  )
                })}
              </ul>
            </nav>
          ))}
        </div>

        <Wordmark />
      </div>
    </footer>
  )
}
