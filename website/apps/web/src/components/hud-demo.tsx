import { useState } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { Check, Copy, Mic, RotateCcw, X } from "lucide-react"

type HudState =
  | "ptt"
  | "handsfree"
  | "transcribing"
  | "offer"
  | "mic"
  | "retry"

const HUD_ITEMS: { value: HudState; label: string; caption: string }[] = [
  {
    value: "ptt",
    label: "Push to talk",
    caption:
      "73 × 30 pt floating pill with 10 real-time RMS waveform bars. Hold your shortcut, speak, release.",
  },
  {
    value: "handsfree",
    label: "Hands-free",
    caption:
      "102.5 × 30 pt morph with cancel and stop controls. Press your extra key mid-hold to lock in without dropping audio.",
  },
  {
    value: "transcribing",
    label: "Transcribing",
    caption:
      "Bars freeze in place beside a conic-gradient spinner while Google WebChannel finalizes the last word (~0.7 s).",
  },
  {
    value: "offer",
    label: "Copy card",
    caption:
      "When no text field accepts ⌘V, the pill expands into a 380 pt copy card with a 10-second countdown ring.",
  },
  {
    value: "mic",
    label: "Mic switched",
    caption:
      "44 pt mini notice triggered live by CoreAudio whenever you pin a mic or switch system input devices.",
  },
  {
    value: "retry",
    label: "Retry",
    caption:
      "Silent press, Esc cancel, or network drop keeps your recording in memory and offers a one-click retry.",
  },
]

const BAR_HEIGHTS = [5, 8, 11, 14, 16, 15, 13, 10, 7, 5]
const BAR_DELAYS = [0, 0.1, 0.2, 0.3, 0.4, -0.5, -0.4, -0.3, -0.2, -0.1]

const SAMPLE_TRANSCRIPT =
  "Ship v0.2.0 with dual shortcuts, smart spacing, and on-device Apple Speech fallback."

export function HudDemo() {
  const [state, setState] = useState<HudState>("handsfree")
  const [copied, setCopied] = useState(false)

  const activeMeta = HUD_ITEMS.find((i) => i.value === state) ?? HUD_ITEMS[0]

  const handleCopySample = () => {
    void navigator.clipboard?.writeText(SAMPLE_TRANSCRIPT).catch(() => {})
    setCopied(true)
    window.setTimeout(() => setCopied(false), 1200)
  }

  return (
    <section id="hud" className="border-t border-white/[0.06] py-24 sm:py-28">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-foreground sm:text-[38px]">
            A quiet floating bar, never a heavy window.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Drawn directly in CoreGraphics inside a non-activating NSPanel so
            focus stays in your editor, terminal, or browser. Inspect every HUD
            state below.
          </p>
        </div>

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
            {/* Actual macOS HUD mockup */}
            {state === "ptt" && (
              <div
                aria-label="Push to talk HUD pill"
                className="flex h-[30px] w-[73px] items-center justify-center rounded-full border border-[#30302f] bg-black shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <div className="flex h-[16px] items-center gap-[2px]">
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
                aria-label="Hands-free HUD pill"
                className="flex h-[30px] w-[102.5px] items-center justify-between rounded-full border border-[#30302f] bg-black px-[6px] shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <button
                  type="button"
                  onClick={() => setState("retry")}
                  aria-label="Cancel recording"
                  className="inline-flex size-[18px] cursor-pointer items-center justify-center rounded-full bg-[#4d4a42] text-[#fcfcfb] transition-opacity hover:opacity-90"
                >
                  <X className="size-2.5" strokeWidth={2.5} />
                </button>
                <div className="flex h-[16px] items-center gap-[2px]">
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
                  <span className="block size-[6px] rounded-[1.5px] bg-[#1a1a1a]" />
                </button>
              </div>
            )}

            {state === "transcribing" && (
              <div
                aria-label="Transcribing HUD pill"
                className="flex h-[30px] w-[84px] items-center justify-between rounded-full border border-[#30302f] bg-black pr-[8px] pl-[12px] shadow-[0_6px_22px_rgb(0_0_0/60%)]"
              >
                <div className="flex h-[16px] items-center gap-[2px] opacity-35">
                  {BAR_HEIGHTS.map((h, i) => (
                    <span
                      key={i}
                      className="block w-[2px] rounded-[0.75px] bg-[#fcfcfb]"
                      style={{ height: `${Math.max(4, Math.round(h * 0.55))}px` }}
                    />
                  ))}
                </div>
                <span className="hud-spinner block" aria-hidden />
              </div>
            )}

            {state === "offer" && (
              <div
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
                    <span className="text-[12px] text-[#fcfcfb]/40">
                      Select a text field first, then dictate
                    </span>
                  </div>
                  <button
                    type="button"
                    onClick={() => setState("ptt")}
                    aria-label="Dismiss card"
                    className="inline-flex size-6 cursor-pointer items-center justify-center rounded-full border border-[#fcfcfb]/60 bg-white/15 text-[#fcfcfb] transition-colors hover:bg-white/25"
                  >
                    <X className="size-3" strokeWidth={2.2} />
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
                      <Check className="size-3.5" strokeWidth={2.4} />
                    ) : (
                      <Copy className="size-3.5" strokeWidth={2.1} />
                    )}
                    <span>{copied ? "Copied" : "Copy"}</span>
                  </button>
                </div>
              </div>
            )}

            {state === "mic" && (
              <div
                aria-label="Microphone switched HUD notice"
                className="inline-flex h-[44px] max-w-[440px] items-center gap-2 rounded-[20px] border border-[#30302f] bg-black px-4 text-[14px] text-[#fcfcfb] shadow-[0_8px_28px_rgb(0_0_0/60%)]"
              >
                <Mic className="size-4 shrink-0 text-[#fcfcfb]" strokeWidth={2} />
                <span className="truncate">Using MacBook Pro Microphone</span>
              </div>
            )}

            {state === "retry" && (
              <div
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
                  <RotateCcw className="size-2.5" strokeWidth={2.3} />
                </button>
              </div>
            )}

            <p className="mt-8 max-w-md text-center text-[13px] leading-[1.55] text-muted-foreground">
              {activeMeta.caption}
            </p>
          </div>

          {/* Dual-shortcut seamless lock-in workflow strip */}
          <div className="grid grid-cols-1 divide-y divide-white/[0.07] border-t border-white/[0.07] md:grid-cols-4 md:divide-x md:divide-y-0">
            <div className="p-5">
              <div className="font-mono text-[12px] text-muted-foreground">
                01 · Hold
              </div>
              <div className="mt-2 flex items-center gap-1.5">
                <kbd className="kbd">Fn</kbd>
                <span className="text-xs text-muted-foreground">+</span>
                <kbd className="kbd">Space</kbd>
              </div>
              <p className="mt-2 text-[13px] text-muted-foreground">
                Start speaking immediately. Release for quick replies.
              </p>
            </div>
            <div className="p-5">
              <div className="font-mono text-[12px] text-muted-foreground">
                02 · Lock hands-free
              </div>
              <div className="mt-2 flex items-center gap-1.5">
                <span className="text-[12px] text-muted-foreground">Add</span>
                <kbd className="kbd">⌃</kbd>
              </div>
              <p className="mt-2 text-[13px] text-muted-foreground">
                Tap the extra modifier mid-hold when a thought runs long.
              </p>
            </div>
            <div className="p-5">
              <div className="font-mono text-[12px] text-muted-foreground">
                03 · Lift hands
              </div>
              <div className="mt-2 flex items-center gap-1.5 font-mono text-[12px] text-[#5eead4]">
                Recording stays live
              </div>
              <p className="mt-2 text-[13px] text-muted-foreground">
                HUD morphs to show × and ■ without dropping a syllable.
              </p>
            </div>
            <div className="p-5">
              <div className="font-mono text-[12px] text-muted-foreground">
                04 · Finish &amp; paste
              </div>
              <div className="mt-2 flex items-center gap-1.5">
                <kbd className="kbd">Fn</kbd>
                <span className="text-xs text-muted-foreground">+</span>
                <kbd className="kbd">Space</kbd>
              </div>
              <p className="mt-2 text-[13px] text-muted-foreground">
                Press either shortcut again. Context-aware text pastes in ~0.7 s.
              </p>
            </div>
          </div>
        </div>
      </div>
    </section>
  )
}
