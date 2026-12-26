/* Six moments from a normal day, each with exactly what Yap puts on your screen. */
import { useEffect, useRef, useState, type ReactNode } from "react"
import {
  SegmentedControl,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import {
  AudioLines,
  Check,
  Copy,
  Lock,
  Mic,
  RotateCcw,
  StickyNote,
  TextCursorInput,
  X,
  type LucideIcon,
} from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { AppWindow } from "@/components/app-windows"
import { KeyCombo } from "@/components/key-combo"
import { VOICE_SURFACE, VoicePill, Waveform } from "@/components/voice"
import { useOnScreen, useReducedMotion } from "@/lib/hooks"
import { PLATFORMS, type Platform } from "@/lib/release"

type Moment = "hold" | "ramble" | "drop" | "nowhere" | "mic" | "retry"

const MOMENTS: {
  id: Moment
  label: string
  icon: LucideIcon
  caption: string
  /** How long it stays up when the tour runs by itself. */
  ms: number
}[] = [
  {
    id: "hold",
    label: "Quick thought",
    icon: AudioLines,
    caption: "Hold the key, say it, let go. Faster than picking an emoji.",
    ms: 3600,
  },
  {
    id: "ramble",
    label: "Big ramble",
    icon: Lock,
    caption: "Lock it on, put your feet up and keep going. No hands needed.",
    ms: 3800,
  },
  {
    id: "drop",
    label: "And… done",
    icon: TextCursorInput,
    caption: "Your words land about a second later, right where you were.",
    ms: 4200,
  },
  {
    id: "nowhere",
    label: "No text box",
    icon: StickyNote,
    caption: "Forgot to click somewhere first? Your words wait on a card.",
    ms: 4400,
  },
  {
    id: "mic",
    label: "New mic",
    icon: Mic,
    caption: "Plug one in or yank one out. You'll know which one is listening.",
    ms: 3400,
  },
  {
    id: "retry",
    label: "Second chance",
    icon: RotateCcw,
    caption: "Wi-Fi blinked? Your recording is safe. One tap tries again.",
    ms: 4000,
  },
]

/* What the copy card says in each app: HudPanel.swift, and hud_render.rs for the rest. */
const CARD_HINTS: Record<Platform, string> = {
  macos: "Select a text field first, then dictate",
  windows: "No text field focused — copy instead",
  linux: "No text field focused — copy instead",
}

const MIC_NAMES: Record<Platform, string> = {
  macos: "MacBook Pro Microphone",
  windows: "Shure MV7 USB Microphone",
  linux: "USB Condenser Microphone",
}

/* Said with a capital, typed without one: it lands in the middle of a sentence. */
const TYPED = "Hey Jo, quick one:"
const SAID =
  "Can we move dinner to eight? I found a place with a dessert trolley."
const LANDED = SAID[0].toLowerCase() + SAID.slice(1)
const RAMBLE =
  "so nobody reads the manual, right, so what if the manual reads you, no wait, hear me out, it's a manual but it's also kind of a dog, "

/** What you're saying at that moment, floating just above Yap's ear. */
function Heard({ moment }: { moment: Moment }) {
  if (moment === "ramble") {
    return (
      <p aria-hidden="true" className="flow-ticker">
        <span>
          {RAMBLE}
          {RAMBLE}
        </span>
      </p>
    )
  }
  if (moment !== "hold") return null
  return (
    <p aria-hidden="true" className="flow-heard">
      {`“${SAID.slice(0, SAID.indexOf("?") + 1)}”`.split(" ").map((word, i) => (
        <span key={i} style={{ animationDelay: `${450 + i * 330}ms` }}>
          {word}{" "}
        </span>
      ))}
    </p>
  )
}

function RoundButton({
  label,
  className,
  onClick,
  children,
}: {
  label: string
  className: string
  onClick: () => void
  children: ReactNode
}) {
  return (
    <button
      type="button"
      aria-label={label}
      onClick={onClick}
      className={cn(
        "relative inline-flex size-[18px] cursor-pointer items-center justify-center rounded-full transition-[scale,opacity] duration-150 ease-out after:absolute after:-inset-2.5 hover:opacity-85 active:scale-[0.96]",
        className
      )}
    >
      {children}
    </button>
  )
}

function CopyCard({
  hint,
  onDismiss,
}: {
  hint: string
  onDismiss: () => void
}) {
  const [copied, setCopied] = useState(false)
  useEffect(() => {
    if (!copied) return
    const timer = window.setTimeout(() => setCopied(false), 1600)
    return () => window.clearTimeout(timer)
  }, [copied])

  return (
    <div
      role="group"
      aria-label="Your words, ready to copy"
      className={cn(
        "w-full max-w-[380px] rounded-[24px] p-4 text-left",
        VOICE_SURFACE
      )}
    >
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <img
            src="/icon.png"
            alt=""
            width={16}
            height={16}
            className="size-4 object-contain"
          />
          <span className="text-[12px] text-[#fcfcfb]/60">{hint}</span>
        </div>
        <button
          type="button"
          onClick={onDismiss}
          aria-label="Dismiss card"
          className="inline-flex size-6 flex-none cursor-pointer items-center justify-center rounded-full border border-[#fcfcfb]/60 bg-white/15 transition-colors hover:bg-white/25"
        >
          <X className="size-3" strokeWidth={2.2} aria-hidden="true" />
        </button>
      </div>
      <p className="mt-2.5 text-[14px] leading-[20px] text-[#b3b2ad]">{SAID}</p>
      <div className="mt-3.5 flex justify-end">
        <button
          type="button"
          onClick={() => {
            void navigator.clipboard?.writeText(SAID).catch(() => {})
            setCopied(true)
          }}
          className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-[8px] bg-[#71716e] px-3 text-[14px] font-semibold text-[#fcfcfb] transition-[scale,background-color] duration-150 ease-out hover:bg-[#5b5b59] active:scale-[0.96]"
        >
          {copied ? (
            <Check className="size-3.5" strokeWidth={2.4} aria-hidden="true" />
          ) : (
            <Copy className="size-3.5" strokeWidth={2.1} aria-hidden="true" />
          )}
          {copied ? "Copied" : "Copy"}
        </button>
      </div>
    </div>
  )
}

/** Thinks for a moment, then your words are simply there. */
function useLanding(active: boolean) {
  const reduced = useReducedMotion()
  const [landed, setLanded] = useState(false)
  useEffect(() => {
    if (!active) return
    const timer = window.setTimeout(() => setLanded(true), 850)
    return () => window.clearTimeout(timer)
  }, [active])
  return active && (landed || reduced)
}

function Stage({
  moment,
  cancelled,
  platform,
  onMoment,
}: {
  moment: Moment
  /** Second chances come from a lost connection, or from you changing your mind. */
  cancelled: boolean
  platform: Platform
  onMoment: (moment: Moment, cancelled?: boolean) => void
}) {
  const landed = useLanding(moment === "drop")
  const away = moment === "nowhere"
  const rambling = moment === "ramble"

  return (
    <div className="flow-stage-inner">
      <div aria-hidden="true" data-away={away} className="flow-window">
        <AppWindow
          platform={platform}
          title={rambling ? "Notes" : "New message"}
          barClassName="bg-[#f3f1ec] text-[#4a4843]"
          className="h-full bg-[#fdfcf9]"
        >
          <div className="px-5 text-[15px] leading-[1.6] text-[#2b2a27] sm:px-6 sm:text-[16px]">
            {rambling ? (
              <p className="pt-4 pb-1.5 text-[20px] font-semibold tracking-[-0.01em] text-[#1d1c1a]">
                Big idea, do not lose
              </p>
            ) : (
              <p className="mb-3.5 border-b border-black/[0.07] py-2.5 text-[14px] text-[#77746c]">
                To: <span className="text-[#2b2a27]">Jo</span>
              </p>
            )}
            <p>
              {!rambling && `${TYPED} `}
              {landed && <span className="just-landed">{LANDED}</span>}
              {!away && <span className="app-caret app-caret-blink" />}
            </p>
          </div>
        </AppWindow>
      </div>

      <div key={moment} className={cn("flow-voice", away && "flow-voice-card")}>
        <Heard moment={moment} />
        {moment === "hold" && (
          <div role="group" aria-label="Listening while you hold the key">
            <VoicePill />
          </div>
        )}
        {moment === "ramble" && (
          <div
            role="group"
            aria-label="Listening with your hands free"
            className={cn(
              "flex h-[30px] w-[102.5px] items-center justify-between rounded-full px-[6px]",
              VOICE_SURFACE
            )}
          >
            <RoundButton
              label="Cancel recording"
              className="bg-[#4d4a42]"
              onClick={() => onMoment("retry", true)}
            >
              <X className="size-2.5" strokeWidth={2.5} aria-hidden="true" />
            </RoundButton>
            <Waveform />
            <RoundButton
              label="Finish and type it"
              className="bg-[#fcfcfb]"
              onClick={() => onMoment("drop")}
            >
              <span
                aria-hidden="true"
                className="block size-[6px] rounded-[1.5px] bg-[#1a1a1a]"
              />
            </RoundButton>
          </div>
        )}
        {moment === "drop" && !landed && (
          <div role="group" aria-label="Typing it up">
            <VoicePill thinking />
          </div>
        )}
        {moment === "nowhere" && (
          <CopyCard
            hint={CARD_HINTS[platform]}
            onDismiss={() => onMoment("hold")}
          />
        )}
        {moment === "mic" && (
          <div
            role="group"
            aria-label="Microphone changed"
            className={cn(
              "inline-flex h-[44px] max-w-full items-center gap-2 rounded-[20px] px-4 text-[14px]",
              VOICE_SURFACE
            )}
          >
            <Mic
              className="size-4 shrink-0"
              strokeWidth={2}
              aria-hidden="true"
            />
            <span className="truncate">Using {MIC_NAMES[platform]}</span>
          </div>
        )}
        {moment === "retry" && (
          <div
            role="group"
            aria-label={
              cancelled
                ? "Cancelled, but the recording is safe"
                : "Lost the connection, but the recording is safe"
            }
            className={cn(
              "inline-flex h-[30px] items-center rounded-full pr-[5px] text-[12px] font-medium",
              VOICE_SURFACE,
              cancelled ? "gap-2 pl-[14px]" : "gap-3 border-[#ee6a6a] pl-[17px]"
            )}
          >
            {cancelled ? (
              "Cancelled"
            ) : (
              <span aria-hidden="true" className="flex gap-[2px]">
                {Array.from({ length: 10 }, (_, i) => (
                  <span
                    key={i}
                    className="h-1 w-[2px] rounded-[0.75px] bg-[#ee6a6a]"
                  />
                ))}
              </span>
            )}
            <RoundButton
              label="Try again"
              className="bg-[#4d4a42]"
              onClick={() => onMoment("drop")}
            >
              <svg
                aria-hidden="true"
                viewBox="0 0 18 18"
                className="flow-countdown"
              >
                <circle cx="9" cy="9" r="8.25" pathLength="1" />
              </svg>
              <RotateCcw
                className="size-2.5"
                strokeWidth={2.3}
                aria-hidden="true"
              />
            </RoundButton>
          </div>
        )}
      </div>
    </div>
  )
}

/** The keys behind each moment, in the visitor's own shortcuts. */
function Keys({ moment, platform }: { moment: Moment; platform: Platform }) {
  const { hold, lockPrefix, lockKeys, finish } = PLATFORMS[platform].workflow
  const word = (text: string) => (
    <span className="text-[12.5px] text-muted-foreground">{text}</span>
  )
  switch (moment) {
    case "hold":
      return (
        <>
          {word("Hold")} <KeyCombo keys={hold} />
        </>
      )
    case "ramble":
      return (
        <>
          {word(lockPrefix)} <KeyCombo keys={lockKeys} />
        </>
      )
    case "drop":
      return (
        <>
          {word("Let go, or tap")} <KeyCombo keys={finish} />
        </>
      )
    default:
      return null
  }
}

export function FlowSection({ platform }: { platform: Platform }) {
  const section = useRef<HTMLElement>(null)
  const onScreen = useOnScreen(section, 0.25)
  const [{ moment, cancelled }, setScene] = useState<{
    moment: Moment
    cancelled: boolean
  }>({ moment: "hold", cancelled: false })
  const setMoment = (moment: Moment, cancelled = false) =>
    setScene({ moment, cancelled })
  const [busy, setBusy] = useState(false)
  const index = MOMENTS.findIndex((item) => item.id === moment)
  const active = MOMENTS[index]

  return (
    <section id="hud" ref={section} className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Never lose your train of thought.
          </h2>
          <p className="section-lede">
            Hold a key, say the thing, let go. Yap takes care of the awkward
            bits in between.
          </p>
        </div>

        <div
          data-paused={busy || !onScreen || undefined}
          className="flow panel mt-10"
          onPointerEnter={(event) =>
            event.pointerType === "mouse" && setBusy(true)
          }
          onPointerLeave={() => setBusy(false)}
          onFocus={() => setBusy(true)}
          onBlur={(event) => {
            if (!event.currentTarget.contains(event.relatedTarget)) {
              setBusy(false)
            }
          }}
        >
          <SegmentedControl
            value={moment}
            onValueChange={(value) => {
              if (value) setMoment(value as Moment)
            }}
            aria-label="Pick a moment"
            className="flow-moments"
          >
            {MOMENTS.map((item, i) => (
              <SegmentedControlItem
                key={item.id}
                value={item.id}
                aria-label={item.label}
                data-passed={i < index || undefined}
                data-last={i === MOMENTS.length - 1 || undefined}
              >
                <span className="flow-stop">
                  <item.icon
                    aria-hidden="true"
                    className="size-4"
                    strokeWidth={2}
                  />
                </span>
                <span className="flow-text">
                  <span className="flow-label">{item.label}</span>
                  <span className="flow-caption">{item.caption}</span>
                </span>
                {/* This line is the clock: when it fills, the next moment starts. */}
                <span aria-hidden="true" className="flow-track">
                  {item.id === moment && (
                    <span
                      className="flow-clock"
                      style={{ animationDuration: `${item.ms}ms` }}
                      onAnimationEnd={() =>
                        setMoment(MOMENTS[(index + 1) % MOMENTS.length].id)
                      }
                    />
                  )}
                </span>
              </SegmentedControlItem>
            ))}
          </SegmentedControl>

          <div className="desktop flow-stage">
            <Stage
              key={moment === "drop" ? "drop" : "rest"}
              moment={moment}
              cancelled={cancelled}
              platform={platform}
              onMoment={setMoment}
            />
            <div className="flow-keys">
              <Keys moment={moment} platform={platform} />
            </div>
          </div>
          <p className="flow-caption-below">
            <strong>{active.label}</strong>
            <span>{active.caption}</span>
          </p>
        </div>
      </div>
    </section>
  )
}
