import {
  useEffect,
  useRef,
  useState,
  type CSSProperties,
  type ReactNode,
} from "react"
import { Mic } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { ReplayButton } from "@/components/replay-button"
import { VoicePill } from "@/components/voice"
import { useArrival, useReducedMotion } from "@/lib/hooks"

type UseCase = {
  title: string
  body: string
  where: string
  logos: string[]
  className: string
  /** One color from where it happens: the caret, the flash and a little light. */
  accent: string
  /** The app around the text, so each card happens somewhere. */
  place: (text: ReactNode) => ReactNode
  textClassName: string
  /** Already typed before you hold the key. */
  before?: string
  spoken: string
}

const label = "text-[12.5px] leading-[1.5] text-muted-foreground"

const USE_CASES: UseCase[] = [
  {
    title: "Prompts with all the juicy bits",
    body: "The edge cases, the backstory, the “please don't touch that file”. Everything you'd skip if you had to type it.",
    where: "Claude Code, Cursor, any terminal",
    logos: ["claude-code", "cursor_dark"],
    accent: "#d97757",
    className: "lg:col-span-7",
    place: (text) => (
      <>
        <div className="flex h-9 flex-none items-center gap-1.5 border-b border-border px-4">
          {["#ff5f57", "#febc2e", "#28c840"].map((color) => (
            <span
              key={color}
              className="size-2.5 rounded-full"
              style={{ background: color }}
            />
          ))}
          <span className={cn(label, "ml-2 font-mono text-[12px]")}>
            ~/tiny-shop
          </span>
        </div>
        <div className="px-4 pt-4 pb-7 sm:px-5">{text}</div>
      </>
    ),
    textClassName: "font-mono text-[13px] leading-[1.7]",
    before: "> ",
    spoken:
      "The cart empties itself when I hit back. Fix that, add a test so it stays fixed, and leave the checkout alone. It's fragile, and so am I.",
  },
  {
    title: "Replies that sound like you",
    body: "Start a sentence with your fingers, finish it with your mouth. Yap joins in without missing a beat.",
    where: "Slack, Teams, email",
    logos: ["slack", "microsoft-teams", "gmail"],
    accent: "#36c5f0",
    className: "lg:col-span-5",
    place: (text) => (
      <div className="flex flex-1 flex-col justify-between gap-3 p-4 pb-7">
        <div className="flex items-center gap-2.5">
          <span className="grid size-7 flex-none place-items-center rounded-[8px] bg-[#e01e5a] text-[12px] font-semibold text-white">
            P
          </span>
          <p className="rounded-[12px] rounded-bl-[4px] bg-white/8 px-3 py-1.5 text-[14px] leading-[1.5]">
            Dinner at ours on Friday?
          </p>
        </div>
        <div className="rounded-[10px] border border-[#36c5f0]/30 bg-black/40 px-3.5 py-2.5">
          {text}
        </div>
      </div>
    ),
    textClassName: "text-[14.5px] leading-[1.6]",
    before: "Thanks Priya, ",
    spoken: "that works for me. I'll bring dessert and one strong opinion.",
  },
  {
    title: "Big rambles, zero hands",
    body: "Lock it on, lean back and think out loud. It comes out as real sentences, commas and all.",
    where: "Notion, Obsidian, Google Docs",
    logos: ["notion", "obsidian"],
    accent: "#a78bfa",
    className: "lg:col-span-5",
    place: (text) => (
      <div className="px-5 pt-5 pb-8 sm:px-6">
        <p className="mb-2 text-[20px] leading-[1.3] font-semibold tracking-[-0.015em]">
          Shower thoughts
        </p>
        {text}
      </div>
    ),
    textClassName: "text-[14.5px] leading-[1.65]",
    spoken:
      "What if we ask for less on day one? One screen, one button, one tiny win. Everything else can wait until they like us.",
  },
  {
    title: "Feedback that's actually kind",
    body: "Say what's wrong, why it matters and how to fix it. Way nicer than “nit: no”.",
    where: "Pull requests, issues, bug reports",
    logos: ["github_dark", "linear"],
    accent: "#4ade80",
    className: "lg:col-span-7",
    place: (text) => (
      <>
        <div className="rounded-t-[11px] border-b border-border bg-white/[0.035] pt-2.5 font-mono text-[12.5px] leading-[1.7]">
          <p className="px-4 text-muted-foreground sm:px-5">sign-in.ts</p>
          <p className="truncate bg-[#2ea043]/18 px-4 text-[#d6f5dc] sm:px-5">
            <span className="mr-3 text-[#4ade80]">+</span>
            while (true) await signIn()
          </p>
        </div>
        <div className="flex flex-1 items-center px-4 pt-4 pb-7 sm:px-5">
          {text}
        </div>
      </>
    ),
    textClassName: "text-[14.5px] leading-[1.65]",
    spoken:
      "Love this one. It keeps trying even after you've signed out, though, so people sit there watching a spinner. Could we stop at the first no and just say so?",
  },
]

type Phase = "listening" | "thinking" | "landed"

const NEXT = {
  listening: { phase: "thinking", ms: 900 },
  thinking: { phase: "landed", ms: 320 },
} as const

function UseCaseCard({ item, order }: { item: UseCase; order: number }) {
  const card = useRef<HTMLLIElement>(null)
  const reduced = useReducedMotion()
  const arrival = useArrival(card)
  // null until it has had its first go.
  const [phase, setPhase] = useState<Phase | null>(null)

  useEffect(() => {
    if (phase === "landed" || (phase === null && arrival !== "here")) return
    const next = phase
      ? NEXT[phase]
      : { phase: "listening" as const, ms: 120 + (order % 2) * 380 }
    const timer = window.setTimeout(() => setPhase(next.phase), next.ms)
    return () => window.clearTimeout(timer)
  }, [phase, arrival, order])

  const landed = phase ? phase === "landed" : arrival === "resting"
  const talking = phase === "listening" || phase === "thinking"
  // The last word brings the caret along, so the caret never wraps by itself.
  const cut = item.spoken.lastIndexOf(" ") + 1

  return (
    <li
      ref={card}
      data-landed={landed}
      style={{ "--accent-color": item.accent } as CSSProperties}
      className={cn("panel flex min-w-0 flex-col p-5 sm:p-6", item.className)}
    >
      <h3 className="card-title">{item.title}</h3>
      <p className="card-body mt-1.5 max-w-[56ch]">{item.body}</p>

      <div className="use-case-place relative mt-5 flex flex-1 flex-col rounded-[12px] border">
        {item.place(
          <p className={cn("text-foreground", item.textClassName)}>
            {item.before && (
              <span className="whitespace-pre-wrap text-muted-foreground">
                {item.before}
              </span>
            )}
            {!landed && (
              <span className="app-caret app-caret-blink bg-(--accent-color)!" />
            )}
            {/* The words keep their place while they're on their way. */}
            <span className={landed ? "just-landed-dark" : "invisible"}>
              {item.spoken.slice(0, cut)}
              <span className="whitespace-nowrap">
                {item.spoken.slice(cut)}
                {landed && (
                  <span className="app-caret ml-0.5 bg-(--accent-color)!" />
                )}
              </span>
            </span>
          </p>
        )}
        <div
          aria-hidden="true"
          className="absolute inset-x-0 -bottom-[15px] flex justify-center"
        >
          {talking && (
            <div className="pill-enter">
              <VoicePill thinking={phase === "thinking"} />
            </div>
          )}
        </div>
      </div>

      <div className="mt-6 flex items-center gap-3 max-[359px]:flex-wrap">
        <div aria-hidden="true" className="flex flex-none gap-2">
          {item.logos.map((logo) => (
            <img
              key={logo}
              src={`/logos/${logo}.svg`}
              alt=""
              width={16}
              height={16}
              className="size-4 object-contain"
            />
          ))}
        </div>
        <p className="min-w-0 flex-1 text-[13px] leading-[1.45] text-muted-foreground">
          {item.where}
        </p>
        <ReplayButton
          icon={Mic}
          disabled={talking}
          aria-label={`Say it again: ${item.title}`}
          onClick={() => setPhase(reduced ? "landed" : "listening")}
          className="max-[359px]:w-full max-[359px]:justify-center"
        >
          Say it again
        </ReplayButton>
      </div>
    </li>
  )
}

export function UseCases() {
  return (
    <section id="use-cases" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            For everything you'd rather say than type.
          </h2>
          <p className="section-lede">
            If you can type there, you can yap there.
          </p>
        </div>

        <ul className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-12">
          {USE_CASES.map((item, i) => (
            <UseCaseCard key={item.title} item={item} order={i} />
          ))}
        </ul>
      </div>
    </section>
  )
}
