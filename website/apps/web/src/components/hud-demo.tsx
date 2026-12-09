import { Fragment, useEffect, useRef, useState } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { Check, Copy, Mic, RotateCcw, X } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { PLATFORMS, type Platform } from "@/lib/release"

type HudState =
  | "ptt"
  | "handsfree"
  | "transcribing"
  | "offer"
  | "mic"
  | "retry"

const HUD_ITEMS: {
  value: HudState
  label: string
  caption: string
  durationMs: number
}[] = [
  {
    value: "ptt",
    label: "Push to talk",
    caption:
      "Hold your shortcut, speak, and release. Your words paste right where you're typing.",
    durationMs: 3000,
  },
  {
    value: "handsfree",
    label: "Hands-free",
    caption:
      "Tap a second key while holding to lock recording on—handy for longer thoughts.",
    durationMs: 3000,
  },
  {
    value: "transcribing",
    label: "Transcribing",
    caption: "Wraps up in under a second once you finish speaking.",
    durationMs: 2800,
  },
  {
    value: "offer",
    label: "Copy card",
    caption:
      "Not in a text field? It turns into a quick copy card so nothing gets lost.",
    durationMs: 3800,
  },
  {
    value: "mic",
    label: "Mic switched",
    caption: "Brief heads-up whenever you switch or unplug a microphone.",
    durationMs: 2800,
  },
  {
    value: "retry",
    label: "Retry",
    caption:
      "If the network drops or a clip comes up empty, your audio stays ready for one-click retry.",
    durationMs: 3200,
  },
]

const BAR_HEIGHTS = [5, 8, 11, 14, 16, 15, 13, 10, 7, 5]
const BAR_DELAYS = [0, 0.1, 0.2, 0.3, 0.4, -0.5, -0.4, -0.3, -0.2, -0.1]

const SAMPLE_TRANSCRIPT =
  "Let's move the design review to Thursday afternoon—I'll share the updated link before lunch."

function KeyCombo({ keys }: { keys: string[] }) {
  return (
    <>
      {keys.map((k, i) => (
        <Fragment key={k}>
          {i > 0 && (
            <span aria-hidden="true" className="text-xs text-muted-foreground">
              +
            </span>
          )}
          <kbd className="kbd">{k}</kbd>
        </Fragment>
      ))}
    </>
  )
}

export function HudDemo({ platform }: { platform: Platform }) {
  const sectionRef = useRef<HTMLElement>(null)
  const copyTimerRef = useRef<number | null>(null)
  const [state, setState] = useState<HudState>("ptt")
  const [copied, setCopied] = useState(false)
  const [isVisible, setIsVisible] = useState(false)
  const [isHovered, setIsHovered] = useState(false)
  const [isFocused, setIsFocused] = useState(false)
  const workflow = PLATFORMS[platform].workflow

  const activeIndex = Math.max(
    0,
    HUD_ITEMS.findIndex((i) => i.value === state)
  )
  const activeMeta = HUD_ITEMS[activeIndex] ?? HUD_ITEMS[0]

  useEffect(() => {
    return () => {
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current)
      }
    }
  }, [])

  useEffect(() => {
    const node = sectionRef.current
    if (!node) return
    const io = new IntersectionObserver(
      (entries) => {
        setIsVisible(entries.some((e) => e.isIntersecting))
      },
      { threshold: 0.2 }
    )
    io.observe(node)
    return () => io.disconnect()
  }, [])

  useEffect(() => {
    if (!isVisible || isHovered || isFocused) return
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) {
      return
    }
    const timer = window.setTimeout(() => {
      const next = HUD_ITEMS[(activeIndex + 1) % HUD_ITEMS.length]
      setState(next.value)
    }, activeMeta.durationMs)
    return () => window.clearTimeout(timer)
  }, [activeIndex, activeMeta.durationMs, isVisible, isHovered, isFocused])

  const handleCopySample = () => {
    void navigator.clipboard?.writeText(SAMPLE_TRANSCRIPT).catch(() => {})
    setCopied(true)
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current)
    }
    copyTimerRef.current = window.setTimeout(() => {
      setCopied(false)
      copyTimerRef.current = null
    }, 1200)
  }

  return (
    <section
      id="hud"
      ref={sectionRef}
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-balance text-foreground sm:text-[38px]">
            A quiet floating pill, never a heavy window.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Floats quietly above your screen without stealing focus from
            whatever you're typing in.
          </p>
        </div>

        <div
          onPointerEnter={() => setIsHovered(true)}
          onPointerLeave={() => setIsHovered(false)}
          onFocusCapture={() => setIsFocused(true)}
          onBlurCapture={(e) => {
            if (!e.currentTarget.contains(e.relatedTarget)) {
              setIsFocused(false)
            }
          }}
        >
          <div className="mt-8 flex justify-start overflow-x-auto pb-1">
            <SegmentedControl
              value={state}
              onValueChange={(v) => {
                if (v) setState(v as HudState)
              }}
              aria-label="Inspect HUD states"
              className="flex-nowrap"
            >
              <SegmentedControlIndicator />
              {HUD_ITEMS.map((item) => (
                <SegmentedControlItem key={item.value} value={item.value}>
                  {item.label}
                </SegmentedControlItem>
              ))}
            </SegmentedControl>
          </div>

          {/* Interactive HUD Stage */}
          <div className="mt-4 overflow-hidden rounded-[16px] border border-white/[0.09] bg-[#090b10]">
            <div
              className="relative flex min-h-[270px] flex-col items-center justify-center px-6 py-14"
              style={{
                backgroundImage:
                  "radial-gradient(60% 70% at 50% 52%, rgb(28 38 60 / 26%) 0%, rgb(9 11 16 / 0%) 100%)",
              }}
            >
              <div
                key={state}
                className="hud-stage-enter flex w-full flex-col items-center"
              >
            {/* Live HUD preview */}
            {state === "ptt" && (
              <div
                role="group"
                aria-label="Push to talk HUD pill"
                className="flex h-[30px] w-[73px] items-center justify-center rounded-full border border-[#30302f] bg-black shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <div className="flex h-[16px] items-center gap-[2px]" aria-hidden="true">
                  {BAR_HEIGHTS.map((h, i) => (
                    <span
                      key={i}
                      className="hud-bar block w-[2px] rounded-[0.75px] bg-[#fcfcfb]"
                      style={{
                        height: `${h}px`,
                        animationDelay: `${BAR_DELAYS[i]}s`,
                      }}
                    />
                  ))}
                </div>
              </div>
            )}

            {state === "handsfree" && (
              <div
                role="group"
                aria-label="Hands-free HUD pill"
                className="flex h-[30px] w-[102.5px] items-center justify-between rounded-full border border-[#30302f] bg-black px-[6px] shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <button
                  type="button"
                  onClick={() => setState("retry")}
                  aria-label="Cancel recording"
                  className="inline-flex size-[18px] cursor-pointer items-center justify-center rounded-full bg-[#4d4a42] text-[#fcfcfb] transition-opacity hover:opacity-90"
                >
                  <X className="size-2.5" strokeWidth={2.5} aria-hidden="true" />
                </button>
                <div className="flex h-[16px] items-center gap-[2px]" aria-hidden="true">
                  {BAR_HEIGHTS.map((h, i) => (
                    <span
                      key={i}
                      className="hud-bar block w-[2px] rounded-[0.75px] bg-[#fcfcfb]"
                      style={{
                        height: `${h}px`,
                        animationDelay: `${BAR_DELAYS[i]}s`,
                      }}
                    />
                  ))}
                </div>
                <button
                  type="button"
                  onClick={() => setState("transcribing")}
                  aria-label="Stop and transcribe"
                  className="inline-flex size-[18px] cursor-pointer items-center justify-center rounded-full bg-[#fcfcfb] transition-opacity hover:opacity-90"
                >
                  <span aria-hidden="true" className="block size-[6px] rounded-[1.5px] bg-[#1a1a1a]" />
                </button>
              </div>
            )}

            {state === "transcribing" && (
              <div
                role="group"
                aria-label="Transcribing HUD pill"
                className="flex h-[30px] w-[84px] items-center justify-between rounded-full border border-[#30302f] bg-black pr-[8px] pl-[12px] shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <div className="flex h-[16px] items-center gap-[2px] opacity-35" aria-hidden="true">
                  {BAR_HEIGHTS.map((h, i) => (
                    <span
                      key={i}
                      className="block w-[2px] rounded-[0.75px] bg-[#fcfcfb]"
                      style={{ height: `${Math.max(4, Math.round(h * 0.55))}px` }}
                    />
                  ))}
                </div>
                <span className="hud-spinner block" aria-hidden="true" />
              </div>
            )}

            {state === "offer" && (
              <div
                role="group"
                aria-label="Copy card HUD"
                className="w-full max-w-[380px] rounded-[24px] border border-[#30302f] bg-black p-4 shadow-[0_12px_36px_rgb(0_0_0/65%)]"
              >
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <img
                      src="/icon.png"
                      alt=""
                      width={16}
                      height={16}
                      className="size-4 object-contain"
                    />
                    <span className="text-[12px] text-[#fcfcfb]/50">
                      No text field focused — copy instead
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => setState("ptt")}
                    aria-label="Dismiss card"
                    className="inline-flex size-6 cursor-pointer items-center justify-center rounded-full border border-[#fcfcfb]/60 bg-white/15 text-[#fcfcfb] transition-colors hover:bg-white/25"
                  >
                    <X className="size-3" strokeWidth={2.2} aria-hidden="true" />
                  </button>
                </div>
                <p className="mt-2.5 text-[14px] leading-[20px] text-[#b3b2ad]">
                  {SAMPLE_TRANSCRIPT}
                </p>
                <div className="mt-3.5 flex justify-end">
                  <button
                    type="button"
                    onClick={handleCopySample}
                    className="inline-flex h-8 cursor-pointer items-center gap-1.5 rounded-[8px] bg-[#71716e] px-3 text-[14px] font-semibold text-[#eeebe3] transition-colors hover:bg-[#5b5b59]"
                  >
                    {copied ? (
                      <Check className="size-3.5" strokeWidth={2.4} aria-hidden="true" />
                    ) : (
                      <Copy className="size-3.5" strokeWidth={2.1} aria-hidden="true" />
                    )}
                    <span>{copied ? "Copied" : "Copy"}</span>
                  </button>
                </div>
              </div>
            )}

            {state === "mic" && (
              <div
                role="group"
                aria-label="Microphone switched HUD notice"
                className="inline-flex h-[44px] max-w-[440px] items-center gap-2 rounded-[20px] border border-[#30302f] bg-black px-4 text-[14px] text-[#fcfcfb] shadow-[0_8px_28px_rgb(0_0_0/60%)]"
              >
                <Mic className="size-4 shrink-0 text-[#fcfcfb]" strokeWidth={2} aria-hidden="true" />
                <span className="truncate">Using MacBook Pro Microphone</span>
              </div>
            )}

            {state === "retry" && (
              <div
                role="group"
                aria-label="Retry HUD pill"
                className="inline-flex h-[30px] items-center gap-2 rounded-full border border-[#30302f] bg-black pr-[6px] pl-[14px] text-[12px] font-medium text-[#fcfcfb] shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <span>No speech detected</span>
                <button
                  type="button"
                  onClick={() => setState("transcribing")}
                  aria-label="Retry transcription"
                  className="inline-flex size-[18px] cursor-pointer items-center justify-center rounded-full border border-[#fcfcfb]/60 bg-[#4d4a42] text-[#fcfcfb] transition-opacity hover:opacity-90"
                >
                  <RotateCcw className="size-2.5" strokeWidth={2.3} aria-hidden="true" />
                </button>
              </div>
            )}

              <p className="mt-8 max-w-md text-center text-[13px] leading-[1.55] text-muted-foreground">
                {activeMeta.caption}
              </p>
              </div>
            </div>

            {/* Dual-shortcut seamless lock-in workflow strip */}
            <div className="grid grid-cols-1 divide-y divide-white/[0.07] border-t border-white/[0.07] md:grid-cols-4 md:divide-x md:divide-y-0">
              <div
                className={cn(
                  "p-5 transition-colors duration-300",
                  state === "ptt" && "bg-white/[0.025]"
                )}
              >
                <div
                  className={cn(
                    "text-[12.5px] font-medium transition-colors duration-300",
                    state === "ptt"
                      ? "text-foreground"
                      : "text-muted-foreground"
                  )}
                >
                  01 · Hold
                </div>
                <div className="mt-2 flex flex-wrap items-center gap-1.5">
                  <KeyCombo keys={workflow.hold} />
                </div>
                <p className="mt-2 text-[13px] text-muted-foreground">
                  Start speaking right away. Release to paste.
                </p>
              </div>
              <div
                className={cn(
                  "p-5 transition-colors duration-300",
                  state === "handsfree" && "bg-white/[0.025]"
                )}
              >
                <div
                  className={cn(
                    "text-[12.5px] font-medium transition-colors duration-300",
                    state === "handsfree"
                      ? "text-foreground"
                      : "text-muted-foreground"
                  )}
                >
                  02 · Lock hands-free
                </div>
                <div className="mt-2 flex flex-wrap items-center gap-1.5">
                  <span className="text-[12px] text-muted-foreground">
                    {workflow.lockPrefix}
                  </span>
                  <KeyCombo keys={workflow.lockKeys} />
                </div>
                <p className="mt-2 text-[13px] text-muted-foreground">
                  Tap while holding when a thought runs long.
                </p>
              </div>
              <div
                className={cn(
                  "p-5 transition-colors duration-300",
                  state === "handsfree" && "bg-white/[0.025]"
                )}
              >
                <div
                  className={cn(
                    "text-[12.5px] font-medium transition-colors duration-300",
                    state === "handsfree"
                      ? "text-foreground"
                      : "text-muted-foreground"
                  )}
                >
                  03 · Keep talking
                </div>
                <div className="mt-2 flex items-center gap-1.5 text-[12.5px] font-medium text-chart-2">
                  Recording stays live
                </div>
                <p className="mt-2 text-[13px] text-muted-foreground">
                  Lift your hands and talk normally. Cancel or stop anytime.
                </p>
              </div>
              <div
                className={cn(
                  "p-5 transition-colors duration-300",
                  state === "transcribing" && "bg-white/[0.025]"
                )}
              >
                <div
                  className={cn(
                    "text-[12.5px] font-medium transition-colors duration-300",
                    state === "transcribing"
                      ? "text-foreground"
                      : "text-muted-foreground"
                  )}
                >
                  04 · Finish
                </div>
                <div className="mt-2 flex flex-wrap items-center gap-1.5">
                  <KeyCombo keys={workflow.finish} />
                </div>
                <p className="mt-2 text-[13px] text-muted-foreground">
                  Tap again when done. Clean text drops in under a second.
                </p>
              </div>
            </div>
          </div>
        </div>
      </div>
    </section>
  )
}
