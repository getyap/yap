/* What you said, tidied up right where it stands. */
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react"

import { Switch } from "@workspace/ui/components/switch"

import { ReplayButton } from "@/components/replay-button"
import { useArrival, useReducedMotion } from "@/lib/hooks"
import { blowAway, WIND_MS } from "@/lib/sand"

type Part = {
  text: string
  cut?: boolean
  /** What the first letter becomes once the words before it are gone. */
  capital?: string
}

type Example = {
  heard: Part[]
  pasted: string
  /** What the reader thinks, with cleanup on and with it off. */
  asides: [clean: string, raw: string]
}

/* Every pair is real output from CleanupTagger v3.1. Rerun the model before
   changing one: it leaves some corrections alone, so a plausible pair can be false. */
const EXAMPLES: Example[] = [
  {
    heard: [
      { text: "Let's meet on" },
      { text: "Tuesday, sorry,", cut: true },
      { text: "Wednesday." },
    ],
    pasted: "Let's meet on Wednesday.",
    asides: ["Tuesday never happened.", "So… Tuesday?"],
  },
  {
    heard: [
      { text: "Hey, can we meet tomorrow at" },
      { text: "5 pm? No,", cut: true },
      { text: "6\u00a0pm." },
    ],
    pasted: "Hey, can we meet tomorrow at 6 pm.",
    asides: ["An extra hour of nap.", "Five? Six? Hello?"],
  },
  {
    heard: [
      { text: "Um,", cut: true },
      { text: "deploy to", capital: "D" },
      { text: "staging, actually no,", cut: true },
      { text: "production." },
    ],
    pasted: "Deploy to production.",
    asides: ["Bold. We like it.", "Nobody move. Deploy it where?"],
  },
  {
    heard: [{ text: "Keep --port 8080 and --port 9090." }],
    pasted: "Keep --port 8080 and --port 9090.",
    asides: [
      "Nothing to fix, so hands off.",
      "Exactly the same. As it should be.",
    ],
  },
]

const WORDS_CUT = EXAMPLES.flatMap((example) => example.heard)
  .filter((part) => part.cut)
  .reduce((sum, part) => sum + part.text.split(" ").length, 0)

const FACTS = [
  {
    title: "Off until you want it.",
    body: "It's a small download (27 to 30 MB) you switch on in Models, and remove there too.",
  },
  {
    title: "Stays on your computer.",
    body: "The tidying happens right on your machine, thanks to Hex's open-source CleanupTagger. It's built for English.",
  },
  {
    title: "Knows when to shut up.",
    body: "Numbers, commands and “don't” stay put. It can miss a correction, but if it's unsure you get your exact words.",
  },
]

/** You get to read it as you said it, and then the wind picks up. */
const READ_MS = 900
/** One sentence after the other, close enough to feel like one gust. */
const ROW_MS = 260
const DRY_MS = 160

/** Text that can close up to nothing without leaving a gap. */
function Closing({ gone, children }: { gone: boolean; children: ReactNode }) {
  return (
    <span className="cleanup-gap" data-gone={gone}>
      <span>{children}</span>
    </span>
  )
}

function Sentence({ heard, clean }: { heard: Part[]; clean: boolean }) {
  return heard.map((part, i) => {
    const space = i < heard.length - 1 ? " " : ""
    if (part.cut) {
      return (
        <Closing key={part.text} gone={clean}>
          <span className="cleanup-cut">{part.text}</span>
          {space}
        </Closing>
      )
    }
    if (part.capital) {
      return (
        <span key={part.text} className="cleanup-swap" data-clean={clean}>
          <Closing gone={clean}>{part.text[0]}</Closing>
          <Closing gone={!clean}>{part.capital}</Closing>
          {part.text.slice(1) + space}
        </span>
      )
    }
    return <span key={part.text}>{part.text + space}</span>
  })
}

function Line({
  example,
  clean,
  order,
}: {
  example: Example
  clean: boolean
  order: number
}) {
  const start = order * ROW_MS
  const delays = {
    "--dry": `${start}ms`,
    "--close": `${start + DRY_MS + WIND_MS}ms`,
  } as CSSProperties
  return (
    <li className="cleanup-line" style={delays}>
      <div className="grid">
        <p className="sr-only">
          You say:{" "}
          {example.heard.map((part, i) => (
            <span key={part.text}>
              {i > 0 && " "}
              {part.cut ? <del>{part.text}</del> : part.text}
            </span>
          ))}
        </p>
        <p className="sr-only">
          Yap types:{" "}
          {clean ? example.pasted : example.heard.map((p) => p.text).join(" ")}
        </p>
        {/* Holds room for the longest version, so nothing below it ever moves. Built from
            the same pieces, because the cut words don't wrap like plain text does. */}
        <p aria-hidden="true" className="invisible [grid-area:1/1]">
          <Sentence heard={example.heard} clean={false} />
        </p>
        <p aria-hidden="true" data-live="" className="[grid-area:1/1]">
          <Sentence heard={example.heard} clean={clean} />
        </p>
      </div>
      <p className="cleanup-aside" data-clean={clean}>
        {example.asides.map((aside, i) => {
          const shown = (i === 0) === clean
          return (
            <span key={aside} data-shown={shown} aria-hidden={!shown}>
              {aside}
            </span>
          )
        })}
      </p>
    </li>
  )
}

export function CleanupSection() {
  const list = useRef<HTMLUListElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)
  const reduced = useReducedMotion()
  const arrival = useArrival(list, 0.55)
  const [on, setOn] = useState(true)
  // It arrives as you said it, then tidies itself up while you watch.
  const [tidied, setTidied] = useState(false)
  const [replaying, setReplaying] = useState(false)
  const messy = replaying || (!tidied && arrival !== "resting")
  const clean = on && !messy

  useEffect(() => {
    if (!messy || arrival === "coming") return
    const timer = window.setTimeout(() => {
      setTidied(true)
      setReplaying(false)
    }, READ_MS)
    return () => window.clearTimeout(timer)
  }, [messy, arrival])

  // Only a change that happens on screen is worth a gust. Resting and reduced motion
  // go straight to the finished sentence.
  const wasClean = useRef(clean)
  useLayoutEffect(() => {
    const before = wasClean.current
    wasClean.current = clean
    if (!clean || before || reduced || !list.current || !canvas.current) return
    const piles = [...list.current.children].flatMap((row, order) =>
      [...row.querySelectorAll<HTMLElement>("[data-live] .cleanup-cut")].map(
        (node) => ({ node, at: order * ROW_MS + DRY_MS })
      )
    )
    return blowAway(canvas.current, list.current, piles)
  }, [clean, reduced])

  return (
    <section id="cleanup" className="section">
      <div className="site-container">
        <div className="flex flex-col justify-between gap-7 md:flex-row md:items-end">
          <div className="max-w-2xl">
            <h2 className="section-heading section-title">
              Change your mind mid-sentence.
            </h2>
            <p className="section-lede">
              Say “um”. Say “wait, no”. Yap keeps the version you meant and
              politely loses the rest.
            </p>
          </div>
          <div className="flex flex-none items-center gap-5">
            <label className="flex cursor-pointer items-center gap-2.5 text-[14px] font-medium text-foreground select-none">
              Cleanup
              <Switch
                checked={on}
                onCheckedChange={setOn}
                className="cursor-pointer data-checked:bg-yap"
              />
            </label>
            <ReplayButton
              disabled={!clean}
              aria-label="Replay the cleanup"
              onClick={() => setReplaying(true)}
            >
              Replay
            </ReplayButton>
          </div>
        </div>

        <div className="cleanup mt-9 sm:mt-12">
          <ul ref={list}>
            {EXAMPLES.map((example, order) => (
              <Line
                key={example.pasted}
                example={example}
                clean={clean}
                order={order}
              />
            ))}
          </ul>
          <canvas ref={canvas} aria-hidden="true" className="cleanup-sand" />
        </div>

        <div className="mt-8 grid gap-x-12 gap-y-3 border-t border-border pt-8 text-[15px] leading-[1.7] lg:grid-cols-[250px_minmax(0,1fr)]">
          <p className="text-[#e8b98f]">
            {on
              ? `${WORDS_CUT} words quietly binned.`
              : "Every word, exactly as it came out."}
          </p>
          <p className="text-pretty text-muted-foreground">
            {FACTS.map((fact) => (
              <span key={fact.title}>
                <span className="font-medium text-foreground">
                  {fact.title}
                </span>{" "}
                {fact.body}{" "}
              </span>
            ))}
          </p>
        </div>
      </div>
    </section>
  )
}
