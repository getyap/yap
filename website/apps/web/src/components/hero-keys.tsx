import { useEffect, useLayoutEffect, useRef, useState } from "react"
import type { CSSProperties } from "react"
import { Globe } from "lucide-react"
import { animate, time } from "motion/react"

import { WindowsLogo } from "@/components/brand-logos"

const widths = {
  fn: 42,
  option: 42,
  control: 46,
  command: 64,
  Ctrl: 52,
  Alt: 52,
  Meta: 52,
  Shift: 94,
  Space: 232,
}
type KeyName = keyof typeof widths
const symbols: Partial<Record<KeyName, string>> = {
  fn: "fn",
  option: "⌥",
  control: "⌃",
  command: "⌘",
}

// Alternate the total width, including the last → first swap. All visitors
// see the same examples. The installation guide still shows their OS defaults.
const shortcuts: KeyName[][] = [
  ["fn"],
  ["Ctrl", "Space"],
  ["control", "option"],
  ["command", "Space"],
  ["Ctrl"],
  ["Ctrl", "Shift"],
  ["option"],
  ["Alt", "Space"],
  ["Ctrl", "Alt"],
  ["option", "Space"],
  ["command"],
  ["fn", "Space"],
  ["Alt"],
  ["Meta", "Space"],
]

function Key({ name }: { name: KeyName }) {
  const symbol = symbols[name]
  return (
    <span
      className="key"
      data-size={widths[name]}
      data-key={name}
      style={{ width: name === "Space" ? "var(--space)" : widths[name] }}
    >
      {symbol && <span className="key-symbol">{symbol}</span>}
      {name === "fn" ? (
        <Globe className="key-globe" strokeWidth={1.6} />
      ) : name === "Meta" ? (
        <WindowsLogo className="key-windows" />
      ) : name !== "Space" ? (
        <span className="key-label">{name}</span>
      ) : null}
    </span>
  )
}

const GAP = 5
/** How far apart two rows of caps sit on the drum. `--pitch` in styles.css reads it. */
const PITCH = 48

/* Arrives in about 200 ms, passes its mark by under 4% and is still by 320. */
const SPRING = {
  type: "spring",
  stiffness: 520,
  damping: 34,
  mass: 1,
} as const

/* The smear a 60 fps camera would catch. During one frame a cap covers `v / 60` px,
   and a streak of that length blurs like a Gaussian of streak / √12. The spring peaks
   near 484 px/s, so the caps soften by about 2.2 px and are sharp again well before
   they stop: below SHARP there is no blur left, so the tiny overshoot stays crisp. */
const SHUTTER = 1 / 60
const SHARP = 0.15
const smear = (pxPerSecond: number) =>
  Math.max(0, (Math.abs(pxPerSecond) * SHUTTER) / Math.sqrt(12) - SHARP)

const combos = shortcuts.map((keys) => {
  const fixed = keys.reduce(
    (w, key) => w + (key === "Space" ? 0 : widths[key]),
    (keys.length - 1) * GAP
  )
  const space = keys.includes("Space")
  return {
    keys,
    width: space ? `calc(${fixed}px + var(--space))` : `${fixed}px`,
  }
})

export function ComboKeys({
  paused,
  reduced,
}: {
  paused: boolean
  reduced: boolean
}) {
  const [step, setStep] = useState(0)
  useEffect(() => {
    if (paused || reduced) return
    const timer = window.setInterval(() => {
      if (!document.hidden) setStep((i) => i + 1)
    }, 3000)
    return () => window.clearInterval(timer)
  }, [paused, reduced])

  const current = reduced ? 0 : step % combos.length
  const previous = (current + combos.length - 1) % combos.length
  const swapping = step > 0 && !reduced
  // The grid always reserves Command + Space. Move just the adjacent words
  // inward to meet the active caps without reflowing anything below the line.
  const inset = (i: number) =>
    `(var(--space) + ${widths.command + GAP}px - ${combos[i].width}) / 2`
  const style = {
    "--from": `calc(${inset(swapping ? previous : current)})`,
    "--to": `calc(${inset(current)})`,
    "--key-gap": `${GAP}px`,
    "--pitch": `${PITCH}px`,
  } as CSSProperties

  // No Motion components here, so MotionConfig would have nothing to gate:
  // `reduced` keeps the first shortcut on screen and never starts a spring.
  const line = useRef<HTMLSpanElement>(null)
  const blur = useRef<SVGFEGaussianBlurElement>(null)
  useLayoutEffect(() => {
    const node = line.current
    const lens = blur.current
    if (!node || !lens) return
    const [enter, exit] = [current, previous].map(
      (i) => node.querySelectorAll<HTMLElement>(".combo-row")[i]
    )
    const [to, from] = [enter.offsetWidth, exit.offsetWidth]
    // Nothing crops the caps, so a row that is wider than the gap between the words
    // shrinks to fit it. That keeps every cap whole and off the text on every frame.
    const set = (p: number) => {
      const gap = from + (to - from) * p
      node.style.setProperty("--p", String(p))
      enter.style.setProperty("--fit", String(Math.min(1, gap / to)))
      exit.style.setProperty("--fit", String(Math.min(1, gap / from)))
    }
    // Only the vertical axis ever blurs, so the sides of the caps stay sharp. At rest
    // the filter comes off entirely instead of running with nothing to do.
    const focus = (y: number) => {
      lens.setStdDeviation(0, y)
      node.toggleAttribute("data-smear", y > 0)
    }
    focus(0)
    if (!swapping) return node.style.setProperty("--p", "1")
    set(0)
    let last = 0
    let at = time.now()
    const spring = animate(0, 1, {
      ...SPRING,
      onUpdate: (p) => {
        const now = time.now()
        // Two updates in one frame have no time between them to measure.
        if (now > at) focus(smear(((p - last) * PITCH * 1000) / (now - at)))
        last = p
        at = now
        set(p)
      },
      onComplete: () => focus(0),
    })
    return () => {
      spring.stop()
      focus(0)
    }
  }, [step, swapping, current, previous])

  return (
    <span ref={line} className="combo-phrase" style={style}>
      <svg aria-hidden="true" className="absolute size-0">
        {/* Room for three times the widest smear above and below a 40px cap. */}
        <filter
          id="key-motion-blur"
          x="-5%"
          y="-50%"
          width="110%"
          height="200%"
          colorInterpolationFilters="sRGB"
        >
          <feGaussianBlur ref={blur} stdDeviation="0 0" />
        </filter>
      </svg>
      <span className="combo-start">Hold</span>
      <span className="combo">
        {combos.map(({ keys }, i) => (
          <span
            key={keys.join("-")}
            className="combo-row"
            data-current={i === current || undefined}
            data-enter={(swapping && i === current) || undefined}
            data-exit={(swapping && i === previous) || undefined}
          >
            {keys.map((name) => (
              <Key key={name} name={name} />
            ))}
          </span>
        ))}
      </span>
      <span className="combo-end">
        and talk.<span className="hidden sm:inline"> Yap does the typing.</span>
      </span>
      <span className="col-span-3 mt-2 sm:hidden">Yap does the typing.</span>
    </span>
  )
}
