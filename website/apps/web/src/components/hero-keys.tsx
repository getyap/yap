import { useEffect, useLayoutEffect, useRef, useState } from "react"
import type { CSSProperties } from "react"
import { Globe } from "lucide-react"
import { animate } from "motion/react"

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
      ) : name !== "Space" ? (
        <span className="key-label">{name}</span>
      ) : null}
    </span>
  )
}

const GAP = 5

/* Arrives in about 200 ms, passes its mark by under 4% and is still by 320. */
const SPRING = {
  type: "spring",
  stiffness: 520,
  damping: 34,
  mass: 1,
} as const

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
  } as CSSProperties

  // No Motion components here, so MotionConfig would have nothing to gate:
  // `reduced` keeps the first shortcut on screen and never starts a spring.
  const line = useRef<HTMLSpanElement>(null)
  useLayoutEffect(() => {
    const node = line.current
    if (!node) return
    const set = (p: number) => node.style.setProperty("--p", String(p))
    if (!swapping) return set(1)
    set(0)
    const spring = animate(0, 1, { ...SPRING, onUpdate: set })
    return () => spring.stop()
  }, [step, swapping])

  return (
    <span ref={line} className="combo-phrase" style={style}>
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
