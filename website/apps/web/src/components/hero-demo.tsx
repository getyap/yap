/* The live stage. It plays by itself until someone hovers, then hands over the key. */
import { useEffect, useReducer, useRef, useState } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { NotebookPen } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import {
  ClaudeWindow,
  NotesWindow,
  SlackWindow,
  type AppView,
} from "@/components/app-windows"
import { VoicePill } from "@/components/voice"
import {
  APP_ORDER,
  loudnessOf,
  msToSay,
  SCRIPT,
  wordsOf,
  type AppId,
  type Line,
} from "@/lib/demo-script"
import { useOnScreen, usePress, useReducedMotion } from "@/lib/hooks"
import type { Platform } from "@/lib/release"

const APPS: Record<
  AppId,
  { label: string; Window: (view: AppView) => React.ReactNode }
> = {
  notes: { label: "Notes", Window: NotesWindow },
  slack: { label: "Slack", Window: SlackWindow },
  claude: { label: "Claude Code", Window: ClaudeWindow },
}

type Phase = "idle" | "talk" | "think" | "landed"

type State = {
  app: AppId
  /** Lines typed into each app so far. They stay there when you switch away. */
  landed: Record<AppId, number>
  phase: Phase
  spoken: number
  driver: "auto" | "visitor"
  held: boolean
  /** Let go early: say the rest quickly instead of cutting the sentence off. */
  rushed: boolean
}

type Action =
  | { type: "tick" }
  | { type: "press" }
  | { type: "release"; tapped: boolean }
  | { type: "open"; app: AppId }

const START: State = {
  app: "notes",
  landed: { notes: 0, slack: 0, claude: 0 },
  phase: "idle",
  spoken: 0,
  driver: "auto",
  held: false,
  rushed: false,
}

/** Where it rests when nothing may move: said, crossed out and typed. */
const AT_REST: State = {
  ...START,
  landed: { notes: 1, slack: 1, claude: 1 },
  phase: "landed",
}

/** A full page starts over. */
const lineAt = (state: State) =>
  state.landed[state.app] % SCRIPT[state.app].length

function talk(state: State): State {
  const full = state.landed[state.app] === SCRIPT[state.app].length
  return {
    ...state,
    landed: full ? { ...state.landed, [state.app]: 0 } : state.landed,
    phase: "talk",
    spoken: 0,
    rushed: false,
  }
}

function reduce(state: State, action: Action): State {
  switch (action.type) {
    case "open":
      if (action.app === state.app) return state
      return {
        ...state,
        app: action.app,
        driver: "visitor",
        phase: "idle",
        spoken: 0,
        held: false,
      }
    case "press":
      if (state.phase === "think") return state
      // Tap to start, tap again to finish.
      if (state.driver === "visitor" && state.phase === "talk") {
        return { ...state, held: true, rushed: true }
      }
      return { ...talk(state), driver: "visitor", held: true }
    case "release":
      return {
        ...state,
        held: false,
        rushed: state.rushed || !action.tapped,
      }
    case "tick": {
      const { app, landed, phase, spoken } = state
      if (phase === "idle") return talk(state)
      if (phase === "talk") {
        const words = wordsOf(SCRIPT[app][lineAt(state)].said).length
        return spoken < words
          ? { ...state, spoken: spoken + 1 }
          : { ...state, phase: "think" }
      }
      if (phase === "think") {
        return {
          ...state,
          phase: "landed",
          landed: { ...landed, [app]: landed[app] + 1 },
        }
      }
      const idle = { ...state, phase: "idle" as const, spoken: 0 }
      if (state.driver === "visitor" || landed[app] < SCRIPT[app].length) {
        return idle
      }
      const next = APP_ORDER[(APP_ORDER.indexOf(app) + 1) % APP_ORDER.length]
      return { ...idle, app: next, landed: { ...landed, [next]: 0 } }
    }
  }
}

/** Milliseconds until something happens by itself, or null to wait for the visitor. */
function untilNext(state: State, paused: boolean): number | null {
  const auto = state.driver === "auto"
  switch (state.phase) {
    case "idle":
      return auto && !paused ? 420 : null
    case "talk": {
      const word = wordsOf(SCRIPT[state.app][lineAt(state)].said)[state.spoken]
      if (word) return state.rushed ? 16 : msToSay(word.text)
      return state.held ? null : 90
    }
    // Long enough to see it think, short enough that nobody waits for a demo.
    case "think":
      return 240
    case "landed":
      return auto ? (paused ? null : 1300) : 1100
  }
}

function hint({ phase, held, driver }: State) {
  if (driver === "auto" || phase === "idle")
    return "Or just tap it. We're not fussy."
  if (phase === "talk")
    return held ? "Listening. Let go when you're done." : "Listening…"
  if (phase === "think") return "Typing it up…"
  return "Boom. Typed. Go again?"
}

/** What you're saying, lighting up a word at a time. */
function Bubble({
  line,
  spoken,
  live,
}: {
  line: Line
  spoken: number
  live: boolean
}) {
  const words = wordsOf(line.said)
  return line.said.map((part, index) => {
    const own = words
      .map((word, i) => ({ ...word, i }))
      .filter((word) => word.part === index)
    // The strike comes the moment you've moved on to what you meant.
    const struck = part.cut && live && spoken > own.at(-1)!.i + 1
    return (
      <span key={index}>
        {index > 0 && " "}
        <span className={cn(part.cut && "cut", struck && "cut-on")}>
          {own.map((word, n) => (
            <span
              key={word.i}
              className={cn(
                "said-word",
                live && word.i < spoken && "said-word-on"
              )}
            >
              {n > 0 && " "}
              {word.i === 0 && "“"}
              {word.text}
              {word.i === words.length - 1 && "”"}
            </span>
          ))}
        </span>
      </span>
    )
  })
}

export function HeroDemo({ platform }: { platform: Platform }) {
  const stage = useRef<HTMLDivElement>(null)
  const reduced = useReducedMotion()
  const onScreen = useOnScreen(stage, 0.1)
  const [busy, setBusy] = useState(false)
  const [state, dispatch] = useReducer(reduce, reduced ? AT_REST : START)
  const { app, phase, driver, held } = state

  // Under reduced motion nothing plays by itself, but the key still works.
  const paused = busy || !onScreen || reduced
  useEffect(() => {
    const ms = untilNext(state, paused)
    if (ms === null) return
    const timer = window.setTimeout(() => dispatch({ type: "tick" }), ms)
    return () => window.clearTimeout(timer)
  }, [state, paused])

  const press = usePress(
    () => dispatch({ type: "press" }),
    (heldMs) => dispatch({ type: "release", tapped: heldMs < 320 })
  )

  const landedLine = state.landed[app] - 1
  const current = phase === "landed" ? landedLine : lineAt(state)
  const talking = phase === "talk" || phase === "think"
  const down = held || (driver === "auto" && phase === "talk")

  return (
    <div
      ref={stage}
      role="group"
      aria-label="Try Yap"
      className="desktop hero-stage"
      onPointerEnter={(event) => event.pointerType === "mouse" && setBusy(true)}
      onPointerLeave={() => setBusy(false)}
      onFocus={() => setBusy(true)}
      onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget)) setBusy(false)
      }}
    >
      <div aria-hidden="true" className="hero-windows">
        {APP_ORDER.map((id) => {
          const { Window } = APPS[id]
          const done = state.landed[id]
          const active = id === app
          // A finished line sits at the cursor until you start the next one.
          const waiting = done > 0 && !(active && talking)
          return (
            <div key={id} data-active={active} className="hero-window">
              <Window
                platform={platform}
                sent={waiting ? done - 1 : done}
                draft={waiting ? SCRIPT[id][done - 1].typed : null}
                fresh={active && phase === "landed"}
                active={active}
              />
            </div>
          )
        })}
      </div>

      {/* The apps live where they would on a real desktop: in the dock. */}
      <SegmentedControl
        aria-label="Yap into"
        value={app}
        onValueChange={(value) => {
          if (value) dispatch({ type: "open", app: value as AppId })
        }}
        className="hero-dock"
      >
        <SegmentedControlIndicator />
        {APP_ORDER.map((id) => (
          <SegmentedControlItem key={id} value={id}>
            <span aria-hidden="true" data-app={id} className="hero-dock-icon">
              {id === "notes" ? (
                <NotebookPen className="size-4" strokeWidth={2.2} />
              ) : (
                <img
                  src={`/logos/${id === "slack" ? "slack" : "claude-code"}.svg`}
                  alt=""
                  width={17}
                  height={17}
                  className="size-[17px] object-contain"
                />
              )}
            </span>
            {id === "claude" ? (
              <span>
                Claude<span className="max-[399px]:hidden"> Code</span>
              </span>
            ) : (
              APPS[id].label
            )}
          </SegmentedControlItem>
        ))}
      </SegmentedControl>

      <div className="hero-you">
        {/* Every quote shares one cell, so the tallest sets the height for good. */}
        <div aria-hidden="true" className="hero-bubble">
          {APP_ORDER.flatMap((id) =>
            SCRIPT[id].map((line, i) => {
              const shown = id === app && i === current
              return (
                <p
                  key={line.typed}
                  data-shown={shown}
                  className="col-start-1 row-start-1"
                >
                  <Bubble
                    line={line}
                    live={shown && phase !== "idle"}
                    spoken={phase === "talk" ? state.spoken : Infinity}
                  />
                </p>
              )
            })
          )}
        </div>
        <button
          type="button"
          {...press}
          data-down={down || undefined}
          data-live={phase === "talk" || undefined}
          className="yap-key"
        >
          <span className="yap-key-cap">Hold to yap</span>
        </button>
        <p aria-hidden="true" className="hero-hint">
          {hint(state)}
        </p>
      </div>

      <div aria-hidden="true" className="hero-pill">
        {talking && (
          <VoicePill
            thinking={phase === "think"}
            level={loudnessOf(
              wordsOf(SCRIPT[app][lineAt(state)].said)[state.spoken]?.text
            )}
          />
        )}
      </div>

      <p role="status" className="sr-only">
        {driver === "visitor" && phase === "landed"
          ? `Typed into ${APPS[app].label}: ${SCRIPT[app][landedLine].typed}`
          : ""}
      </p>
    </div>
  )
}
