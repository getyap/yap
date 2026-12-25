import { cn } from "@workspace/ui/lib/utils"

/* What Yap shows at the bottom of your screen, at the size and in the colors the
   app draws it (Sources/Yap/HudPanel.swift). */

const BARS = [
  [5, 0],
  [8, 0.1],
  [11, 0.2],
  [14, 0.3],
  [16, 0.4],
  [15, -0.5],
  [13, -0.4],
  [10, -0.3],
  [7, -0.2],
  [5, -0.1],
]

export const VOICE_SURFACE =
  "border border-[#30302f] bg-black text-[#fcfcfb] shadow-[0_6px_22px_rgb(0_0_0/60%)]"

export function Waveform({
  still = false,
  level = 1,
}: {
  still?: boolean
  /** How loudly someone is talking, 0 to 1. */
  level?: number
}) {
  return (
    <span
      aria-hidden="true"
      className="flex h-4 items-center gap-[2px] transition-[scale] duration-150 ease-out"
      style={{ scale: `1 ${still ? 1 : 0.2 + 0.8 * level}` }}
    >
      {BARS.map(([height, delay], i) => (
        <span
          key={i}
          className={cn(
            "block w-[2px] rounded-[0.75px] bg-[#fcfcfb]",
            !still && "voice-bar"
          )}
          style={{
            height: still ? Math.max(4, Math.round(height * 0.55)) : height,
            animationDelay: `${delay}s`,
          }}
        />
      ))}
    </span>
  )
}

/** Listening, then thinking. The capsule widens to make room for the spinner. */
export function VoicePill({
  thinking = false,
  level,
  className,
}: {
  thinking?: boolean
  level?: number
  className?: string
}) {
  return (
    <div
      className={cn(
        "relative flex h-[30px] w-[84px] items-center justify-center",
        className
      )}
    >
      <div
        className={cn(
          "absolute inset-0 rounded-full transition-transform duration-150 ease-out",
          VOICE_SURFACE,
          !thinking && "scale-x-[0.87]"
        )}
      />
      <div
        className={cn(
          "relative transition-[translate,opacity] duration-150 ease-out",
          thinking && "-translate-x-2.5 opacity-35"
        )}
      >
        <Waveform still={thinking} level={level} />
      </div>
      {thinking && <span className="voice-spinner absolute right-2" />}
    </div>
  )
}
