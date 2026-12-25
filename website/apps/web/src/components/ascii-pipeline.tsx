import { useEffect, useRef, useState } from "react"

import { cn } from "@workspace/ui/lib/utils"

const WIDE_DIAGRAM = [
  "  ┌──────────────────────────────────┐         ┌──────────────────────────────────┐",
  "  │ Your shortcut                    ├────────>│ Your microphone                  │",
  "  │ Hold to talk, tap to lock        │         │ Pinned, so AirPods stay stereo   │",
  "  └──────────────────────────────────┘         └────────────────┬─────────────────┘",
  "                                                                │",
  "                   ┌────────────────────────────────────────────┤",
  "                   ▼                                            ▼",
  "  ┌──────────────────────────────────┐         ┌──────────────────────────────────┐",
  "  │ Yap Cloud                        ├────────>│ On-device model                  │",
  "  │ Free, streams while you talk     │ offline │ Core ML or ONNX Runtime          │",
  "  └────────────────┬─────────────────┘         └────────────────┬─────────────────┘",
  "                   └─────────────────────┬──────────────────────┘",
  "                                         ▼",
  "                        ┌──────────────────────────────────┐",
  "                        │ Local cleanup, if it's on        │",
  "                        │ Drops fillers and false starts   │",
  "                        └────────────────┬─────────────────┘",
  "                   ┌─────────────────────┴──────────────────────┐",
  "                   ▼                                            ▼",
  "  ┌──────────────────────────────────┐         ┌──────────────────────────────────┐",
  "  │ Your cursor                      │         │ History                          │",
  "  │ Spacing, case, clipboard kept    │         │ Searchable, with the audio       │",
  "  └──────────────────────────────────┘         └──────────────────────────────────┘",
]

const NARROW_DIAGRAM = [
  "┌──────────────────────────────┐",
  "│ Your shortcut                │",
  "│ Hold to talk, tap to lock    │",
  "└──────────────┬───────────────┘",
  "               ▼",
  "┌──────────────────────────────┐",
  "│ Your microphone              │",
  "│ AirPods stay in stereo       │",
  "└──────────────┬───────────────┘",
  "               ▼",
  "┌──────────────────────────────┐",
  "│ Yap Cloud or local model     │",
  "│ Switches if you go offline   │",
  "└──────────────┬───────────────┘",
  "               ▼",
  "┌──────────────────────────────┐",
  "│ Local cleanup, if it's on    │",
  "│ Drops fillers, false starts  │",
  "└──────────────┬───────────────┘",
  "               ▼",
  "┌──────────────────────────────┐",
  "│ Your cursor + History        │",
  "│ Clipboard kept, searchable   │",
  "└──────────────────────────────┘",
]

const SHADE_STEPS = ["░", "▒", "▓"]

const CRAFT_NOTES = [
  {
    title: "AirPods stay in crisp stereo",
    body: "Pin your laptop or desk mic, and dictating never drops your headphones into muddy call mode.",
  },
  {
    title: "Your clipboard is left alone",
    body: "Whatever you copied comes back after the paste. Raycast, Maccy, Klipper and Win+V are told to skip the dictation.",
  },
  {
    title: "Spacing and case that fit",
    body: "Reads the text around your cursor through Accessibility on macOS, UI Automation on Windows and AT-SPI2 on Linux.",
  },
  {
    title: "Every word, findable",
    body: "Search History with typos and all, play a clip back, or export it: M4A on macOS, PCM WAV on Windows and Linux.",
  },
  {
    title: "Mutes the music for you",
    body: "Sound goes quiet while you talk, then returns to where it was. Start and stop chimes are there if you want them.",
  },
  {
    title: "Native, and updates itself",
    body: "Swift on macOS, Rust on Windows and Linux, no Electron anywhere. Updates install from inside the app.",
  },
]

/** Quiet lines, bright words, and teal only where the path is heading. */
function ink(text: string) {
  return text.split(/([─-╿]+|[▼>])/).map((part, i) => {
    if (i % 2 === 0) return part
    const arrow = part === "▼" || part === ">"
    return (
      <span key={i} className={arrow ? "text-yap" : "text-[#5c5c5c]"}>
        {part}
      </span>
    )
  })
}

function AsciiDiagram({
  lines,
  className,
}: {
  lines: string[]
  className?: string
}) {
  const ref = useRef<HTMLPreElement>(null)
  const [rendered, setRendered] = useState<string>(lines.join("\n"))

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
      const totalRows = lines.length
      const maxCols = Math.max(...lines.map((l) => l.length))

      const step = (now: number) => {
        const progress = Math.min(1, (now - startTime) / duration)
        if (progress >= 1) {
          setRendered(lines.join("\n"))
          return
        }

        const wave = progress * (maxCols + totalRows * 2.2)
        const frame = lines.map((line, r) => {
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
        setRendered(frame.join("\n"))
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
  }, [lines])

  return (
    <pre
      ref={ref}
      role="img"
      aria-label="Your voice goes from the pinned microphone to Yap Cloud or an on-device model, through optional local cleanup, then to your cursor and History"
      className={cn(
        "mx-auto w-fit font-mono text-[12.5px] leading-[1.25] text-foreground",
        className
      )}
    >
      {ink(rendered)}
    </pre>
  )
}

export function AsciiPipeline() {
  return (
    <section id="features" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            From your voice to your cursor.
          </h2>
          <p className="section-lede">
            The same path on macOS, Windows and Linux.
          </p>
        </div>

        <div className="panel mt-10 px-3 py-7 sm:px-8 sm:py-9">
          <AsciiDiagram lines={NARROW_DIAGRAM} className="md:hidden" />
          <AsciiDiagram lines={WIDE_DIAGRAM} className="hidden md:block" />
        </div>

        <div className="mt-4 grid grid-cols-1 gap-px overflow-hidden rounded-[14px] border border-border bg-border bg-clip-padding md:grid-cols-2 lg:grid-cols-3">
          {CRAFT_NOTES.map((note) => (
            <div key={note.title} className="bg-card p-6">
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
