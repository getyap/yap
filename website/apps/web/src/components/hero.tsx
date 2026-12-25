import { useEffect, useRef, useState } from "react"

import { cn } from "@workspace/ui/lib/utils"

import { Cta } from "@/components/cta"
import { ComboKeys } from "@/components/hero-keys"
import { PLATFORMS, REPO_URL, type Platform } from "@/lib/release"

type Phase = "idle" | "talk" | "transcribe" | "pasted"

const LINES = [
  "Ask Priya for the venue deposit by Friday.",
  "Move the design review to Thursday at three.",
  "Book train tickets for the twelfth, window seats if we can.",
]

const STARTING_NOTES = ["Offsite prep", "Send the agenda to everyone"]

// ms per phase; "talk" stretches with the length of the sentence
const TIMING = { idle: 1100, transcribe: 520, pasted: 1700 }
const MS_PER_WORD = 260

const BAR_HEIGHTS = [5, 8, 11, 14, 16, 15, 13, 10, 7, 5]
const BAR_DELAYS = [0, 0.1, 0.2, 0.3, 0.4, -0.5, -0.4, -0.3, -0.2, -0.1]

function useReducedMotion() {
  const [reduced, setReduced] = useState(
    () => window.matchMedia("(prefers-reduced-motion: reduce)").matches
  )

  useEffect(() => {
    const query = window.matchMedia("(prefers-reduced-motion: reduce)")
    const update = () => setReduced(query.matches)
    query.addEventListener("change", update)
    return () => query.removeEventListener("change", update)
  }, [])

  return reduced
}

/** Drives the loop: idle → talk (words arrive) → transcribe → pasted → next line. */
function useDictationLoop(paused: boolean) {
  const [line, setLine] = useState(0)
  const [phase, setPhase] = useState<Phase>("idle")
  const [spoken, setSpoken] = useState(0)

  useEffect(() => {
    if (paused) return
    const words = LINES[line % LINES.length].split(" ").length
    let t: number

    if (phase === "idle") {
      t = window.setTimeout(() => {
        setSpoken(0)
        setPhase("talk")
      }, TIMING.idle)
    } else if (phase === "talk") {
      t =
        spoken < words
          ? window.setTimeout(() => setSpoken((n) => n + 1), MS_PER_WORD)
          : window.setTimeout(() => setPhase("transcribe"), 420)
    } else if (phase === "transcribe") {
      t = window.setTimeout(() => setPhase("pasted"), TIMING.transcribe)
    } else {
      t = window.setTimeout(() => {
        // after the last line, clear the note and start over
        setLine((n) => (n + 1 >= LINES.length ? 0 : n + 1))
        setPhase("idle")
      }, TIMING.pasted)
    }
    return () => window.clearTimeout(t)
  }, [paused, phase, spoken, line])

  return { line, phase, spoken }
}

function Pill({ phase }: { phase: Phase }) {
  if (phase !== "talk" && phase !== "transcribe") return null
  const transcribing = phase === "transcribe"

  return (
    <div className="relative flex h-[30px] w-[84px] items-center justify-center">
      <div
        className={cn(
          "absolute inset-0 rounded-full border border-[#30302f] bg-black shadow-[0_6px_22px_rgb(0_0_0/60%)] transition-transform duration-150 ease-out",
          !transcribing && "scale-x-[0.87]"
        )}
      />
      <div
        className={cn(
          "relative flex h-4 items-center gap-[2px] transition-[translate,opacity] duration-150 ease-out",
          transcribing && "-translate-x-2.5 opacity-35"
        )}
      >
        {BAR_HEIGHTS.map((height, i) => (
          <span
            key={i}
            className={cn(
              "block w-[2px] rounded-[0.75px] bg-[#fcfcfb]",
              !transcribing && "hud-bar"
            )}
            style={{
              height: transcribing
                ? Math.max(4, Math.round(height * 0.55))
                : height,
              animationDelay: `${BAR_DELAYS[i]}s`,
            }}
          />
        ))}
      </div>
      {transcribing && <span className="hud-spinner absolute right-2" />}
    </div>
  )
}

function WindowChrome({ platform }: { platform: Platform }) {
  if (platform === "macos") {
    return (
      <div className="relative flex h-9 items-center border-b border-black/[0.06] bg-[#f3f1ec] px-3.5">
        <div className="flex gap-2">
          <span className="size-3 rounded-full bg-[#ff5f57]" />
          <span className="size-3 rounded-full bg-[#febc2e]" />
          <span className="size-3 rounded-full bg-[#28c840]" />
        </div>
        <span className="absolute inset-x-0 text-center text-[12.5px] font-semibold text-[#4a4843]">
          Offsite prep
        </span>
      </div>
    )
  }
  return (
    <div className="flex h-9 items-center justify-between border-b border-black/[0.06] bg-[#f3f1ec] pl-3.5 text-[12.5px] text-[#4a4843]">
      <span className="truncate">
        offsite-prep.txt – {platform === "windows" ? "Notepad" : "Kate"}
      </span>
      <div className="flex h-full">
        {["—", "☐", "✕"].map((c) => (
          <span
            key={c}
            className="grid w-7 place-items-center text-[11px] sm:w-11"
          >
            {c}
          </span>
        ))}
      </div>
    </div>
  )
}

function DemoScreen({
  platform,
  line,
  phase,
  spoken,
}: {
  platform: Platform
  line: number
  phase: Phase | "static"
  spoken: number
}) {
  const pastedCount = phase === "pasted" || phase === "static" ? line + 1 : line
  const justPasted = phase === "pasted" ? line : -1

  return (
    <div className="desktop hero-screen">
      {/* the app the user is typing in */}
      <div className="hero-window">
        <WindowChrome platform={platform} />
        <div className="px-4 py-4 font-sans text-[15px] leading-[1.5] text-[#2b2a27] sm:px-7 sm:py-5 sm:text-[16px] sm:leading-[1.7]">
          <p className="text-[19px] font-semibold text-[#1d1c1a]">
            {STARTING_NOTES[0]}
          </p>
          <ul className="mt-2 space-y-0.5">
            <li className="flex gap-2.5">
              <span className="text-[#a29f97]">–</span>
              {STARTING_NOTES[1]}
            </li>
            {/* Keep the real wrapped lines in flow so the window never grows on paste. */}
            {LINES.map((note, i) => (
              <li
                key={note}
                className={cn(
                  "flex gap-2.5",
                  i > pastedCount && "invisible",
                  i === justPasted && "hero-paste"
                )}
              >
                <span className="text-[#a29f97]">–</span>
                <span className="relative">
                  {i === pastedCount && <span className="hero-caret" />}
                  <span className={i >= pastedCount ? "invisible" : undefined}>
                    {note}
                  </span>
                </span>
              </li>
            ))}
          </ul>
        </div>
      </div>

      {/* The tallest quote sets the row height, including when the bubble fades out. */}
      <div
        className={cn(
          "hero-bubble",
          (phase === "static" ||
            ((phase === "talk" || phase === "transcribe") && spoken > 0)) &&
            "hero-bubble-on"
        )}
      >
        {LINES.map((text, i) => (
          <span
            key={text}
            className={cn("col-start-1 row-start-1", line !== i && "invisible")}
          >
            {`“${text}”`.split(" ").map((word, j) => (
              <span
                key={j}
                className={cn(
                  "hero-word",
                  (phase === "static" || j < spoken) && "hero-word-on"
                )}
              >
                {j > 0 && " "}
                {word}
              </span>
            ))}
          </span>
        ))}
      </div>

      <div className="absolute inset-x-0 bottom-5 flex justify-center">
        <Pill phase={phase === "static" ? "talk" : phase} />
      </div>
    </div>
  )
}

export function Hero({
  platform,
  detected,
}: {
  platform: Platform
  detected: Platform | null
}) {
  const ref = useRef<HTMLElement>(null)
  const [visible, setVisible] = useState(true)

  useEffect(() => {
    const node = ref.current
    if (!node) return
    const io = new IntersectionObserver(
      ([e]) => setVisible(e?.isIntersecting ?? true),
      { threshold: 0.1 }
    )
    io.observe(node)
    return () => io.disconnect()
  }, [])

  const reduced = useReducedMotion()
  const { line, phase, spoken } = useDictationLoop(!visible || reduced)
  const info = PLATFORMS[platform]
  const keys = info.workflow.hold

  return (
    <section ref={ref} className="hero-v2">
      <div className="site-container flex flex-col items-center pt-12 text-center sm:pt-16">
        <h1 className="display-heading hero-title text-foreground">
          Just yap.
        </h1>
        <p className="hero-description mt-6 text-muted-foreground">
          <span className="sr-only">
            Hold {keys.join(" + ")} and talk. Yap does the typing.
          </span>
          <span aria-hidden="true">
            <ComboKeys paused={!visible} reduced={reduced} />
          </span>
        </p>

        <div className="mt-8 flex w-full flex-wrap items-center justify-center gap-3">
          {detected ? (
            <Cta href={PLATFORMS[detected].downloadUrl} download>
              Download for {PLATFORMS[detected].label}
            </Cta>
          ) : (
            <Cta href="#install">Download Yap</Cta>
          )}
          <Cta
            href={REPO_URL}
            variant="outline"
            icon={
              <img src="/logos/github_dark.svg" alt="" width={18} height={18} />
            }
          >
            View on GitHub
          </Cta>
        </div>
      </div>

      <div
        className="site-container mt-10 sm:mt-14"
        role="img"
        aria-label={`Demo: someone holds ${keys.join(" + ")}, speaks a sentence, lets go, and the sentence is pasted into their notes.`}
      >
        <div aria-hidden="true">
          <DemoScreen
            platform={platform}
            line={reduced ? LINES.length - 1 : line}
            phase={reduced ? "static" : phase}
            spoken={spoken}
          />
        </div>
      </div>
    </section>
  )
}
