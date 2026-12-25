import {
  Fragment,
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react"
import { ArrowRight } from "lucide-react"

import { Switch } from "@workspace/ui/components/switch"
import { cn } from "@workspace/ui/lib/utils"

import { ReplayButton } from "@/components/replay-button"
import { useArrival } from "@/lib/hooks"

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
    title: "Off until you want it",
    body: "It's a small download (27 to 30 MB) you switch on in Models. Not your thing? Remove it there too.",
  },
  {
    title: "Stays on your computer",
    body: "The tidying happens right on your machine, thanks to Hex's open-source CleanupTagger. It's built for English.",
  },
  {
    title: "Knows when to shut up",
    body: "Numbers, commands and “don't” stay put. It can miss a correction, but if it's unsure you get your exact words.",
  },
]

/** Text that can close up to nothing without leaving a gap. */
function Closing({ gone, children }: { gone: boolean; children: ReactNode }) {
  return (
    <span className="cleanup-gap" data-gone={gone}>
      <span>{children}</span>
    </span>
  )
}

/** The result, live: it crosses out what you took back, then closes over it. */
function Result({ heard, clean }: { heard: Part[]; clean: boolean }) {
  return heard.map((part, i) => {
    const space = i < heard.length - 1 ? " " : ""
    if (part.cut) {
      return (
        <Closing key={part.text} gone={clean}>
          <span className="cleanup-line" data-on={clean}>
            {part.text}
          </span>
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

function Row({
  example,
  on,
  order,
}: {
  example: Example
  on: boolean
  order: number
}) {
  const row = useRef<HTMLLIElement>(null)
  // Every row arrives as you said it, then tidies itself up while you watch.
  const arrival = useArrival(row, 0.6)
  const [tidied, setTidied] = useState(false)
  const [replaying, setReplaying] = useState(false)
  const messy = replaying || (!tidied && arrival !== "resting")
  const clean = on && !messy
  const changes = example.heard.some((part) => part.cut)

  useEffect(() => {
    if (!messy || arrival === "coming") return
    const timer = window.setTimeout(() => {
      setTidied(true)
      setReplaying(false)
    }, 1000)
    return () => window.clearTimeout(timer)
  }, [messy, arrival])

  return (
    <li
      ref={row}
      className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-4 gap-y-1.5 px-5 py-5 sm:px-7 md:grid-cols-[minmax(0,1fr)_20px_minmax(0,1fr)_96px] md:gap-x-6"
      style={{ "--order": order } as CSSProperties}
    >
      <p className="text-[14.5px] leading-[1.6] text-muted-foreground max-md:col-span-2 md:text-[15.5px]">
        <span className="sr-only">You say: </span>
        {example.heard.map((part, i) => (
          <Fragment key={part.text}>
            {i > 0 && " "}
            {part.cut ? (
              <del className="cleanup-line no-underline" data-on={clean}>
                {part.text}
              </del>
            ) : (
              part.text
            )}
          </Fragment>
        ))}
      </p>
      <ArrowRight
        className="hidden size-4 text-white/30 md:block"
        strokeWidth={1.5}
        aria-hidden="true"
      />
      <div className="grid text-[17px] leading-[1.5] text-foreground">
        <p className="sr-only">
          Yap types:{" "}
          {clean ? example.pasted : example.heard.map((p) => p.text).join(" ")}
        </p>
        {/* Holds room for the longest version, so nothing below it ever moves. Built from
            the same pieces, because the cut words don't wrap like plain text does. */}
        <p aria-hidden="true" className="invisible [grid-area:1/1]">
          <Result heard={example.heard} clean={false} />
        </p>
        <p aria-hidden="true" className="self-center [grid-area:1/1]">
          <Result heard={example.heard} clean={clean} />
        </p>
        <p className="grid text-[13px] leading-[1.5] text-muted-foreground">
          {example.asides.map((aside, i) => {
            const shown = (i === 0) === clean
            return (
              <span
                key={aside}
                aria-hidden={!shown}
                className={cn(
                  "transition-opacity duration-200 [grid-area:1/1]",
                  shown ? "delay-200" : "opacity-0"
                )}
              >
                {aside}
              </span>
            )
          })}
        </p>
      </div>
      {changes && (
        <ReplayButton
          disabled={!clean}
          onClick={() => setReplaying(true)}
          aria-label={`Replay: ${example.pasted}`}
          className="justify-self-end max-md:size-9 max-md:justify-center max-md:p-0"
        >
          <span className="max-md:hidden">Replay</span>
        </ReplayButton>
      )}
    </li>
  )
}

export function CleanupSection() {
  const [on, setOn] = useState(true)

  return (
    <section id="cleanup" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Change your mind mid-sentence.
          </h2>
          <p className="section-lede">
            Say “um”. Say “wait, no”. Yap keeps the version you meant and
            politely loses the rest.
          </p>
        </div>

        <div className="panel mt-10 overflow-hidden">
          <div className="flex items-center justify-between gap-4 border-b border-border px-5 py-3.5 sm:px-7">
            <p className="text-[13.5px] text-muted-foreground">
              {on
                ? `${WORDS_CUT} words quietly binned`
                : "Every word, exactly as it came out"}
            </p>
            <label className="flex cursor-pointer items-center gap-3 text-[14.5px] font-medium text-foreground select-none">
              Cleanup
              <Switch
                checked={on}
                onCheckedChange={setOn}
                className="cursor-pointer data-checked:bg-yap"
              />
            </label>
          </div>
          <ul className="divide-y divide-border">
            {EXAMPLES.map((example, i) => (
              <Row key={example.pasted} example={example} on={on} order={i} />
            ))}
          </ul>
        </div>

        <dl className="mt-8 grid grid-cols-1 gap-x-8 gap-y-6 md:grid-cols-3">
          {FACTS.map((fact) => (
            <div key={fact.title}>
              <dt className="text-[14.5px] font-medium text-foreground">
                {fact.title}
              </dt>
              <dd className="mt-1.5 text-[14px] leading-[1.6] text-pretty text-muted-foreground">
                {fact.body}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </section>
  )
}
