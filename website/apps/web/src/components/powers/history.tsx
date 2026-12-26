import { Fragment, useEffect, useRef, useState } from "react"
import { Play, Search, Square, X } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { fuzzyMatch } from "@/lib/fuzzy"
import { babble, play } from "@/lib/sounds"

const ENTRIES = [
  { time: "16:48", text: "Remind Dave karaoke is on Friday." },
  { time: "15:20", text: "The kids ate broccoli. Write that down." },
  { time: "14:05", text: "The cabin is definitely not haunted." },
  { time: "11:32", text: "New rule: no meetings before coffee." },
  { time: "10:15", text: "Buy more karaoke batteries. And earplugs." },
  { time: "09:40", text: "Ask Priya for that broccoli soup recipe." },
  { time: "08:02", text: "I will definitely go to the gym tomorrow." },
].map((entry) => ({ ...entry, seconds: babble(entry.text).seconds }))
/** The list shows this many, so it never changes height. */
const ROWS = 4

/* Spelled the way people actually type them. Yap finds two of each. */
const TYPOS = ["karoke", "definitly", "brocoli"]

const clock = (seconds: number) =>
  `0:${String(Math.max(1, Math.round(seconds))).padStart(2, "0")}`

/** The shape of a recording: loud on the words, quiet between them. */
const shapeOf = (text: string) =>
  Array.from({ length: 17 }, (_, i) => {
    const letter = text[Math.floor((i / 17) * text.length)]
    if (letter === " ") return 3
    return 5 + ((text.charCodeAt(i) * 7 + i * 5) % 11)
  })

/** How long a clip is, until you play it. Then it shows you where it's up to. */
function Clip({ entry, on }: { entry: (typeof ENTRIES)[number]; on: boolean }) {
  const shape = shapeOf(entry.text)
  const bars = shape.map((height, i) => <span key={i} style={{ height }} />)
  return (
    <span
      aria-hidden="true"
      className="relative h-5 w-[66px] flex-none max-sm:hidden"
    >
      <span
        className={cn(
          "tabular absolute inset-0 text-right font-mono text-[12.5px] leading-5 text-muted-foreground transition-opacity duration-150 ease-out",
          on && "opacity-0"
        )}
      >
        {clock(entry.seconds)}
      </span>
      {on && (
        <span className="pill-enter absolute inset-0">
          <span className="clip">{bars}</span>
          <span
            className="clip clip-played"
            style={{ animationDuration: `${entry.seconds}s` }}
          >
            {bars}
          </span>
        </span>
      )}
    </span>
  )
}

function Highlighted({
  text,
  ranges,
}: {
  text: string
  ranges: [number, number][]
}) {
  const chars = [...text]
  const slice = (from: number, to?: number) => chars.slice(from, to).join("")
  return (
    <>
      {ranges.map(([start, end], i) => (
        <Fragment key={start}>
          {slice(ranges[i - 1]?.[1] ?? 0, start)}
          <mark className="rounded-[2px] bg-[#ffd52e] text-black">
            {slice(start, end)}
          </mark>
        </Fragment>
      ))}
      {slice(ranges.at(-1)?.[1] ?? 0)}
    </>
  )
}

/** Search as you type, typos included, and play any of it back. */
export function History() {
  const [query, setQuery] = useState("")
  const [playing, setPlaying] = useState<string | null>(null)
  const stop = useRef(() => {})
  useEffect(() => () => stop.current(), [])
  // The clip's own length ends it, not an animation, which may be switched off.
  useEffect(() => {
    const entry = ENTRIES.find(({ time }) => time === playing)
    if (!entry) return
    const timer = window.setTimeout(
      () => setPlaying(null),
      entry.seconds * 1000
    )
    return () => window.clearTimeout(timer)
  }, [playing])

  const found = ENTRIES.map((entry) => ({
    ...entry,
    ranges: query.trim() ? fuzzyMatch(query, entry.text) : [],
  }))
    .filter((entry) => entry.ranges !== null)
    .slice(0, ROWS)

  const toggle = (entry: (typeof ENTRIES)[number]) => {
    stop.current()
    if (playing === entry.time) return setPlaying(null)
    stop.current = play(babble(entry.text).sound)
    setPlaying(entry.time)
  }

  return (
    <div className="flex flex-1 flex-col justify-end">
      <div className="overflow-hidden rounded-[12px] border border-border bg-background transition-[border-color,box-shadow] duration-150 ease-out has-[input:focus-visible]:border-white/35 has-[input:focus-visible]:shadow-[0_0_0_3px_rgb(255_255_255/10%)]">
        <div className="flex items-center gap-2.5 border-b border-border pr-2 pl-4">
          <Search
            aria-hidden="true"
            className="size-4 flex-none text-muted-foreground"
          />
          <input
            type="search"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            placeholder="What was that thing I said…"
            aria-label="Search what you said"
            autoComplete="off"
            spellCheck={false}
            className="h-11 min-w-0 flex-1 bg-transparent text-[14.5px] shadow-none! outline-none placeholder:text-white/40 max-sm:text-[16px] [&::-webkit-search-cancel-button]:hidden"
          />
          <button
            type="button"
            aria-label="Clear search"
            onClick={() => setQuery("")}
            className={cn(
              "grid size-8 flex-none cursor-pointer place-items-center rounded-[8px] text-muted-foreground transition-[opacity,color] duration-150 hover:text-foreground",
              !query && "invisible opacity-0"
            )}
          >
            <X aria-hidden="true" className="size-4" />
          </button>
        </div>
        <ul className="h-[212px] sm:h-[184px]">
          {found.map((entry) => {
            const on = playing === entry.time
            return (
              <li
                key={entry.time}
                data-playing={on || undefined}
                className="relative flex min-h-[46px] items-center gap-3.5 py-1.5 pr-2 pl-4 transition-colors duration-150 data-playing:bg-white/[0.045] max-sm:min-h-[53px]"
              >
                <span className="tabular flex-none font-mono text-[12.5px] text-muted-foreground max-sm:hidden">
                  {entry.time}
                </span>
                <p className="min-w-0 flex-1 text-[14px] leading-[1.4]">
                  <Highlighted text={entry.text} ranges={entry.ranges!} />
                </p>
                <Clip entry={entry} on={on} />
                <button
                  type="button"
                  aria-label={`${on ? "Stop" : "Play"}: ${entry.text}`}
                  onClick={() => toggle(entry)}
                  className="relative grid size-8 flex-none cursor-pointer place-items-center rounded-[8px] text-muted-foreground transition-[scale,color] duration-150 ease-out after:absolute after:-inset-1.5 hover:text-foreground active:scale-[0.96]"
                >
                  <span className="icon-swap">
                    <Play
                      aria-hidden="true"
                      data-shown={!on}
                      className="ml-0.5 size-3.5 fill-current"
                    />
                    <Square
                      aria-hidden="true"
                      data-shown={on}
                      className="size-3.5 fill-current"
                    />
                  </span>
                </button>
                {on && (
                  <span
                    aria-hidden="true"
                    className="clip-line sm:hidden"
                    style={{ animationDuration: `${entry.seconds}s` }}
                  />
                )}
              </li>
            )
          })}
          {found.length === 0 && (
            <li className="grid h-full place-items-center px-6 text-center text-[14px] text-muted-foreground">
              Nothing. Are you sure you said that out loud?
            </li>
          )}
        </ul>
      </div>
      <div className="mt-3 flex flex-wrap items-center gap-x-2 gap-y-2 text-[13.5px] text-muted-foreground">
        Can't spell? Same. Try
        {TYPOS.map((typo) => (
          <button
            key={typo}
            type="button"
            aria-pressed={query === typo}
            onClick={() => setQuery(query === typo ? "" : typo)}
            className={cn(
              "h-7 cursor-pointer rounded-[7px] border px-2.5 text-[13px] text-foreground transition-[scale,background-color,border-color] duration-150 ease-out active:scale-[0.96]",
              query === typo
                ? "border-yap/40 bg-yap/12"
                : "border-white/12 hover:border-white/20 hover:bg-white/[0.06]"
            )}
          >
            {typo}
          </button>
        ))}
      </div>
    </div>
  )
}
