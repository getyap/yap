import { useEffect, useRef, useState } from "react"

const DIAGRAM_LINES = [
  "  ┌─────────────────────────┐      ┌──────────────────────────┐",
  "  │ CGEventTap              │      │ CoreAudio + AVAudioEngine│",
  "  │ Fn · Fn+Space · +⌃ lock ├─────▶│ Pinned mic · 16 kHz PCM  │",
  "  └─────────────────────────┘      └────────────┬─────────────┘",
  "                                                │",
  "                        ┌───────────────────────┴───────────────────────┐",
  "                        ▼                                               ▼",
  "          ┌───────────────────────────┐                   ┌───────────────────────────┐",
  "          │ Google WebChannel Stream  │  ── offline ───▶  │ On-Device Apple Speech    │",
  "          │ Multilingual · ~0.7 s end │                   │ SFSpeechRecognizer (0 MB) │",
  "          └─────────────┬─────────────┘                   └─────────────┬─────────────┘",
  "                        └───────────────────────┬───────────────────────┘",
  "                                                ▼",
  "  ┌─────────────────────────┐      ┌──────────────────────────┐",
  "  │ Lazy Pasteboard (⌘V)    │◀─────┤ AX Cursor Context        │",
  "  │ Restores your clipboard │      │ Smart spaces & casing    │",
  "  └─────────────────────────┘      └──────────────────────────┘",
]

const SHADE_STEPS = ["░", "▒", "▓"]

const ARCHITECTURE_NOTES = [
  {
    title: "Pinned microphone without AirPods HFP drops",
    body: "Binds directly to your chosen CoreAudio AudioDeviceID before starting AVAudioEngine, keeping Bluetooth headphones in stereo playback mode.",
  },
  {
    title: "Clipboard-safe transient pasteboard lease",
    body: "Marks dictated text with org.nspasteboard.TransientType and ConcealedType so Raycast and Maccy ignore it, then restores your previous clipboard.",
  },
  {
    title: "Cursor-aware spacing and mid-sentence casing",
    body: "Reads 16 characters before and 4 after the caret via Accessibility to add missing spaces and lowercase mid-sentence continuations while keeping acronyms intact.",
  },
  {
    title: "Automatic offline fallback with zero downloads",
    body: "Streams live to Google's multilingual recognizer while online; if unreachable, falls back silently to macOS's built-in on-device Apple Speech framework.",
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
            One native Swift binary. Every macOS API used directly.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Audio streams while you speak, so transcription latency stays under
            a second even on long dictations. No background daemon, no Electron
            bridge, no third-party frameworks.
          </p>
        </div>

        {/* Calm ASCII signal-path diagram */}
        <div className="mt-10 overflow-x-auto rounded-[14px] border border-white/[0.09] bg-[#090b10] px-5 py-7 sm:px-8">
          <pre
            ref={ref}
            aria-label="Signal path from CGEventTap and CoreAudio through streaming transcription and Accessibility context to the lazy pasteboard"
            className="mx-auto w-fit font-mono text-[11.5px] leading-[1.55] text-[#cbd5e1] sm:text-[12.5px]"
          >
            {rendered}
          </pre>
        </div>

        {/* 4 Concise Technical Pillars */}
        <div className="mt-6 grid grid-cols-1 gap-4 md:grid-cols-2">
          {ARCHITECTURE_NOTES.map((note) => (
            <div
              key={note.title}
              className="rounded-[12px] border border-white/[0.08] bg-[#0b0d12] p-6"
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
