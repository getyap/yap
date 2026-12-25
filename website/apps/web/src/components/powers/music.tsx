import { useEffect, useRef } from "react"
import {
  Slider,
  SliderControl,
  SliderIndicator,
  SliderThumb,
  SliderTrack,
} from "@ui-sdk/react/slider"
import { Volume2, VolumeX } from "lucide-react"

import { usePress } from "@/lib/hooks"
import { setHushed, setVolume, useJukebox } from "@/lib/jukebox"

/** A tap still mutes long enough to notice. */
const SHORTEST_HUSH = 1400

/** Set any volume, hold to talk, let go: it comes back to exactly where it was. */
export function Music() {
  const { volume, hushed } = useJukebox()
  const timer = useRef<number | undefined>(undefined)
  useEffect(
    () => () => {
      window.clearTimeout(timer.current)
      setHushed(false)
    },
    []
  )

  const press = usePress(
    () => {
      window.clearTimeout(timer.current)
      setHushed(true)
    },
    (heldMs) => {
      timer.current = window.setTimeout(
        () => setHushed(false),
        Math.max(0, SHORTEST_HUSH - heldMs)
      )
    }
  )
  const silent = hushed || volume === 0
  const Icon = silent ? VolumeX : Volume2

  return (
    <div className="flex flex-1 flex-col justify-end gap-3">
      <div className="rounded-[12px] border border-border bg-background p-4">
        <div className="flex items-center gap-3.5">
          <span
            aria-hidden="true"
            className="desktop size-12 flex-none rounded-[8px]"
          />
          <div className="min-w-0 flex-1">
            <p className="truncate text-[14.5px] font-medium">
              Lo-fi beats to yap to
            </p>
            <p className="truncate text-[13px] text-muted-foreground">
              {hushed ? "Shh, you're talking" : "DJ Backspace"}
            </p>
          </div>
          <span aria-hidden="true" data-muted={silent} className="music-bars">
            {[0, -0.35, -0.8, -0.15, -0.6].map((delay) => (
              <span key={delay} style={{ animationDelay: `${delay}s` }} />
            ))}
          </span>
        </div>
        <div className="mt-4 flex items-center gap-3">
          <Icon
            aria-hidden="true"
            className="size-4 flex-none text-muted-foreground"
            strokeWidth={2}
          />
          <Slider
            value={hushed ? 0 : volume}
            onValueChange={(value) => setVolume(value)}
            disabled={hushed}
            data-talking={hushed || undefined}
            className="music-volume"
          >
            <SliderControl>
              <SliderTrack>
                <SliderIndicator />
                <span
                  aria-hidden="true"
                  className="music-mark"
                  style={{ left: `${volume}%` }}
                />
                <SliderThumb aria-label="Music volume" />
              </SliderTrack>
            </SliderControl>
          </Slider>
          <span className="tabular w-8 flex-none text-right text-[13px] text-muted-foreground">
            {hushed ? 0 : volume}
          </span>
        </div>
      </div>
      <button
        type="button"
        {...press}
        data-down={hushed || undefined}
        data-live={hushed || undefined}
        className="yap-key yap-key-small"
      >
        <span className="yap-key-cap">Hold to talk</span>
      </button>
    </div>
  )
}
