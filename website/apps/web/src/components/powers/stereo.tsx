import { useEffect, useRef } from "react"
import {
  SegmentedControl,
  SegmentedControlIndicator,
  SegmentedControlItem,
} from "@ui-sdk/react/segmented-control"
import { Headphones } from "lucide-react"

import { Swap } from "@/components/swap"
import { useOnScreen, useReducedMotion } from "@/lib/hooks"
import { readBands, setCrisp, useJukebox } from "@/lib/jukebox"

const COUNT = 22
const LINES = [
  "Your AirPods stay in full stereo.",
  "Bluetooth drops the music to call quality.",
]

/** Two different-looking channels, because that's the whole point of stereo. */
const channel = (seed: number) =>
  Array.from({ length: COUNT }, (_, i) => {
    const wave =
      Math.abs(Math.sin(i * 0.83 + seed) * Math.cos(i * 0.31 + seed * 2)) *
        0.75 +
      0.25 * Math.abs(Math.sin(i * 2.3 + seed))
    return { height: 0.2 + 0.8 * wave, phase: (i * 7 + seed * 5) % 13 }
  })
const CHANNELS = [channel(0.6), channel(2.2)]

/** How tall a bar stands with no music on: lively in stereo, nearly flat on a call. */
function resting(ear: number, i: number, crisp: boolean, t: number) {
  const { height, phase } = CHANNELS[ear][i]
  const sway = 0.5 + 0.5 * Math.sin(t * 4.4 + phase)
  return crisp ? height * (0.45 + 0.55 * sway) : 0.08 + 0.12 * height * sway
}

/** Cropped rather than scaled, so the ends stay round at every height. */
const crop = (level: number) =>
  `inset(${((1 - level) * 50).toFixed(2)}% 0 round 4px)`

/** AirPods can play in stereo or listen, not both. Yap can listen somewhere else. */
export function Stereo() {
  const bars = useRef<HTMLDivElement>(null)
  const onScreen = useOnScreen(bars, 0)
  const reduced = useReducedMotion()
  const { on, crisp } = useJukebox()
  const levels = useRef(
    CHANNELS.map((side, ear) => side.map((_, i) => resting(ear, i, true, 0)))
  )

  // One loop for every state. Each bar chases its target, so a new mic, the music
  // starting and the music stopping are all the same smooth move.
  useEffect(() => {
    const node = bars.current
    if (!node) return
    const sides = [...node.querySelectorAll(".stereo-channel")].map(
      (side) => [...side.children] as HTMLElement[]
    )
    const bands = new Float32Array(COUNT)
    const draw = (t: number, ease: number) =>
      sides.forEach((side, ear) => {
        const live = on && !reduced && readBands(ear as 0 | 1, bands)
        side.forEach((bar, i) => {
          // Low notes sit next to your head.
          const target = live
            ? 0.05 + bands[ear === 0 ? COUNT - 1 - i : i] * 0.95
            : resting(ear, i, crisp, t)
          const level = levels.current[ear][i]
          levels.current[ear][i] = level + (target - level) * ease
          bar.style.clipPath = crop(levels.current[ear][i])
        })
      })
    if (reduced) return draw(0, 1)
    if (!onScreen) return
    let last = performance.now()
    let frame = requestAnimationFrame(function tick(now) {
      // The same speed on a 60 Hz and a 120 Hz screen.
      draw(now / 1000, 1 - Math.exp(-Math.max(0, now - last) / (on ? 45 : 110)))
      last = now
      frame = requestAnimationFrame(tick)
    })
    return () => cancelAnimationFrame(frame)
  }, [on, crisp, reduced, onScreen])

  return (
    <div className="flex flex-1 flex-col justify-between gap-5">
      <div
        ref={bars}
        aria-hidden="true"
        data-crisp={crisp}
        className="stereo my-auto"
      >
        {CHANNELS.map((side, ear) => (
          <div key={ear} className="stereo-channel">
            {side.map((_, i) => (
              <span key={i} />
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
          value={crisp ? "mac" : "airpods"}
          onValueChange={(value) => value && setCrisp(value === "mac")}
        >
          <SegmentedControlIndicator />
          <SegmentedControlItem value="mac">Mac's mic</SegmentedControlItem>
          <SegmentedControlItem value="airpods">
            AirPods mic
          </SegmentedControlItem>
        </SegmentedControl>
        <Swap
          lines={LINES}
          shown={crisp ? 0 : 1}
          className="text-[13.5px] text-muted-foreground sm:text-right"
        />
        <p role="status" className="sr-only">
          {LINES[crisp ? 0 : 1]}
        </p>
      </div>
    </div>
  )
}
