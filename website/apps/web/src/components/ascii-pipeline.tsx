import { useEffect, useRef, useState } from "react"

const DIAGRAM_LINES = [
  "  ┌─────────────────────────┐      ┌──────────────────────────┐",
  "  │ Global Shortcut         │      │ Your Pinned Mic          │",
  "  │ Hold to talk · Tap lock ├─────▶│ Keeps headphones stereo  │",
  "  └─────────────────────────┘      └────────────┬─────────────┘",
  "                                                │",
  "                        ┌───────────────────────┴───────────────────────┐",
  "                        ▼                                               ▼",
  "          ┌───────────────────────────┐                   ┌───────────────────────────┐",
  "          │ Live Cloud Speech         │  ── offline ───▶  │ On-Device Apple Speech    │",
  "          │ Multilingual · under 1 s  │                   │ Built into macOS · 0 MB   │",
  "          └─────────────┬─────────────┘                   └─────────────┬─────────────┘",
  "                        └───────────────────────┬───────────────────────┘",
  "                                                ▼",
  "  ┌─────────────────────────┐      ┌──────────────────────────┐",
  "  │ Instant Paste           │◀─────┤ Smart Formatting         │",
  "  │ Leaves clipboard intact │      │ Spacing & capitalization │",
  "  └─────────────────────────┘      └──────────────────────────┘",
]

const SHADE_STEPS = ["░", "▒", "▓"]

const ARCHITECTURE_NOTES = [
  {
    title: "AirPods stay in crisp stereo",
    body: "Pin your laptop or desk mic so dictating never drops your Bluetooth headphones into muddy call mode.",
  },
  {
    title: "Never overwrites your clipboard",
    body: "Pastes cleanly without cluttering clipboard managers like Raycast, Maccy, Klipper, or Windows Clipboard History, then restores whatever you copied before.",
  },
  {
    title: "Smart spacing and capitalization",
    body: "Reads the words around your cursor so mid-sentence dictation gets the right spaces and casing automatically.",
  },
  {
    title: "Works offline automatically",
    body: "Streams live while you're online, and on macOS switches silently to Apple's built-in on-device speech when you're not.",
  },
]

export function AsciiPipeline() {
  const ref = useRef<HTMLPreElement>(null)
  const [rendered, setRendered] = useState<string>(DIAGRAM_LINES.join("\n"))

  useEffect(() => {
    const node = ref.current
    if (!node) return
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      return
    }

    let rafId = 0
    let started = false

    const startDevelop = () => {
      if (started) return
      started = true
      const startTime = performance.now()
      const duration = 760
      const totalRows = DIAGRAM_LINES.length
      const maxCols = Math.max(...DIAGRAM_LINES.map((l) => l.length))

      const step = (now: number) => {
        const progress = Math.min(1, (now - startTime) / duration)
        if (progress >= 1) {
          setRendered(DIAGRAM_LINES.join("\n"))
          return
        }

        const wave = progress * (maxCols + totalRows * 2.2)
        const lines = DIAGRAM_LINES.map((line, r) => {
          let out = ""
          for (let c = 0; c < line.length; c++) {
            const ch = line[c]
            if (ch === " ") {
              out += " "
              continue
            }
            const dist = wave - (c + r * 2.2)
            if (dist >= 6) {
              out += ch
            } else if (dist >= 4) {
              out += SHADE_STEPS[2]
            } else if (dist >= 2) {
              out += SHADE_STEPS[1]
            } else if (dist >= 0) {
              out += SHADE_STEPS[0]
            } else {
              out += " "
            }
          }
          return out
        })
        setRendered(lines.join("\n"))
        rafId = requestAnimationFrame(step)
      }

      rafId = requestAnimationFrame(step)
    }

    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          startDevelop()
          io.disconnect()
        }
      },
      { threshold: 0.25 }
    )
    io.observe(node)
    return () => {
      io.disconnect()
      cancelAnimationFrame(rafId)
    }
  }, [])

  return (
    <section
      id="architecture"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-foreground sm:text-[38px]">
            Thoughtful details, zero setup.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Audio streams while you talk, so your words appear in under a
            second—and fall back offline automatically if Wi-Fi drops.
          </p>
        </div>

        {/* Calm ASCII signal-path diagram */}
        <div className="mt-10 overflow-x-auto rounded-[14px] border border-white/[0.09] bg-[#090b10] px-5 py-7 sm:px-8">
          <pre
            ref={ref}
            role="img"
            aria-label="How Yap turns your voice into formatted text at your cursor"
            className="mx-auto w-fit font-mono text-[11.5px] leading-[1.55] text-foreground/85 sm:text-[12.5px]"
          >
            {rendered}
          </pre>
        </div>

        {/* 4 Concise Technical Pillars */}
        <div className="mt-6 grid grid-cols-1 gap-4 md:grid-cols-2">
          {ARCHITECTURE_NOTES.map((note) => (
            <div
              key={note.title}
              className="rounded-xl border border-border bg-card p-6"
            >
              <h3 className="text-[15.5px] font-medium tracking-[-0.01em] text-foreground">
                {note.title}
              </h3>
              <p className="mt-2 text-[14px] leading-[1.6] text-muted-foreground">
                {note.body}
              </p>
            </div>
          ))}
        </div>
      </div>
    </section>
  )
}
