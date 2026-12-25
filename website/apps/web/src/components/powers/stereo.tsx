import { useEffect, useRef } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { Headphones } from "lucide-react"

import { useReducedMotion } from "@/lib/hooks"
import { readBands, setCrisp, useJukebox } from "@/lib/jukebox"

const COUNT = 22

/** Two different-looking channels, because that's the whole point of stereo. */
const channel = (seed: number) =>
  Array.from({ length: COUNT }, (_, i) => {
    const wave =
      Math.abs(Math.sin(i * 0.83 + seed) * Math.cos(i * 0.31 + seed * 2)) *
        0.75 +
      0.25 * Math.abs(Math.sin(i * 2.3 + seed))
    return {
      height: Math.round((0.2 + 0.8 * wave) * 100),
      delay: -((i * 7 + seed * 5) % 13) / 10,
    }
  })
const CHANNELS = [channel(0.6), channel(2.2)]

/** Bluetooth headphones drop to call quality while their own mic is in use. */
export function Stereo() {
  const bars = useRef<HTMLDivElement>(null)
  const reduced = useReducedMotion()
  const { on, crisp } = useJukebox()

  // With the music on, the bars stop pretending and show each ear what it's getting.
  useEffect(() => {
    const node = bars.current
    if (!on || reduced || !node) return
    const sides = [...node.querySelectorAll(".stereo-channel")].map(
      (side) => [...side.children] as HTMLElement[]
    )
    const bands = new Float32Array(COUNT)
    let frame = 0
    const tick = () => {
      sides.forEach((side, ear) => {
        if (!readBands(ear as 0 | 1, bands)) return
        side.forEach((bar, i) => {
          // Low notes sit next to your head.
          const band = bands[ear === 0 ? COUNT - 1 - i : i]
          bar.style.transform = `scaleY(${0.05 + band * 0.95})`
        })
      })
      frame = requestAnimationFrame(tick)
    }
    frame = requestAnimationFrame(tick)
    return () => {
      cancelAnimationFrame(frame)
      sides.flat().forEach((bar) => (bar.style.transform = ""))
    }
  }, [on, reduced])

  return (
    <div className="flex flex-1 flex-col justify-between gap-5">
      <div
        ref={bars}
        aria-hidden="true"
        data-crisp={crisp}
        data-live={(on && !reduced) || undefined}
        className="stereo my-auto"
      >
        {CHANNELS.map((side, i) => (
          <div key={i} className="stereo-channel">
            {side.map((bar, j) => (
              <span
                key={j}
                style={{
                  height: `${bar.height}%`,
                  animationDelay: `${bar.delay}s`,
                }}
              />
            ))}
          </div>
        ))}
        <span className="stereo-phones">
          <Headphones className="size-10" strokeWidth={1.4} />
        </span>
      </div>
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
        <SegmentedControl
          aria-label="Which mic Yap uses"
          value={crisp ? "laptop" : "airpods"}
          onValueChange={(value) => value && setCrisp(value === "laptop")}
        >
          <SegmentedControlIndicator />
          <SegmentedControlItem value="laptop">Laptop mic</SegmentedControlItem>
          <SegmentedControlItem value="airpods">
            AirPods mic
          </SegmentedControlItem>
        </SegmentedControl>
        <p role="status" className="text-[13.5px] text-muted-foreground">
          {crisp
            ? "Full stereo. Chef's kiss."
            : "Call mode. Hello? Are you in a tunnel?"}
        </p>
      </div>
    </div>
  )
}
