import {
  useEffect,
  useRef,
  useState,
  type ComponentProps,
  type CSSProperties,
  type ReactNode,
} from "react"
import { animate, motionValue } from "motion/react"

import { cn } from "@workspace/ui/lib/utils"

import { useReducedMotion } from "@/lib/hooks"
import { playYap } from "@/lib/sounds"

type Pop = { id: number; word: string }

const POP_MS = 1150
/** Fanned out in ems of the word, so mashing it throws words every which way. */
const THROWS = [
  { x: 0.22, y: -0.3, tilt: 8 },
  { x: -0.74, y: -0.14, tilt: -14 },
  { x: 0.94, y: -0.1, tilt: 15 },
  { x: -0.34, y: -0.36, tilt: -6 },
  { x: 0.68, y: -0.38, tilt: 11 },
]

/** Plays the next silly sound, throws a word in the air and squashes the element. */
function useYap(squash = 0.13) {
  const target = useRef<HTMLSpanElement>(null)
  const reduced = useReducedMotion()
  const [pops, setPops] = useState<Pop[]>([])
  const count = useRef(0)
  // Above zero is tall and thin, below is short and wide. The area never changes.
  const [stretch] = useState(() => motionValue(0))

  useEffect(
    () =>
      stretch.on("change", (q) => {
        const node = target.current
        if (node) node.style.scale = q ? `${1 / (1 + q)} ${1 + q}` : ""
      }),
    [stretch]
  )

  const press = () => {
    if (reduced) return
    animate(stretch, -squash, { type: "spring", stiffness: 1100, damping: 46 })
  }
  const release = () => {
    animate(stretch, 0, { type: "spring", stiffness: 460, damping: 13 })
  }
  const yap = () => {
    const word = playYap()
    const id = count.current++
    setPops((all) => [...all.slice(-5), { id, word }])
    window.setTimeout(
      () => setPops((all) => all.filter((pop) => pop.id !== id)),
      POP_MS
    )
    if (reduced) return
    // A key press or a very quick tap never got its squash, so it gets one now.
    if (stretch.get() > -squash * 0.6) stretch.jump(-squash)
    release()
  }

  return { target, pops, press, release, yap }
}

function Pops({ pops, className }: { pops: Pop[]; className?: string }) {
  return (
    <span
      aria-hidden="true"
      className={cn("pointer-events-none absolute", className)}
    >
      {pops.map(({ id, word }) => {
        const { x, y, tilt } = THROWS[id % THROWS.length]
        return (
          <span
            key={id}
            className="yap-pop"
            style={
              {
                "--throw-x": x,
                "--throw-y": y,
                "--tilt": `${tilt}deg`,
              } as CSSProperties
            }
          >
            <span className="yap-sticker" data-side={x < 0 ? "left" : "right"}>
              {word}
            </span>
          </span>
        )
      })}
    </span>
  )
}

/** A word that yaps back. It reads as plain text and works as a real button. */
export function YapWord({
  children,
  className,
  popsClassName,
  squash,
  ...props
}: {
  children: ReactNode
  className?: string
  popsClassName?: string
  squash?: number
} & Omit<ComponentProps<"button">, "children" | "className">) {
  const { target, pops, press, release, yap } = useYap(squash)
  return (
    <button
      type="button"
      {...props}
      onPointerDown={(event) => event.button === 0 && press()}
      onPointerCancel={release}
      onPointerLeave={release}
      onClick={yap}
      className={cn("yap-word", className)}
    >
      <span ref={target} className="yap-word-body">
        {children}
      </span>
      <Pops pops={pops} className={popsClassName} />
    </button>
  )
}
