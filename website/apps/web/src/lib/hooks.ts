import {
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type RefObject,
} from "react"

const REDUCED = "(prefers-reduced-motion: reduce)"

export function useReducedMotion() {
  return useSyncExternalStore(
    (notify) => {
      const query = window.matchMedia(REDUCED)
      query.addEventListener("change", notify)
      return () => query.removeEventListener("change", notify)
    },
    () => window.matchMedia(REDUCED).matches
  )
}

/** Whether enough of the element is in view. Demos only run while someone can see them. */
export function useOnScreen(ref: RefObject<Element | null>, threshold = 0.2) {
  const [onScreen, setOnScreen] = useState(false)
  useEffect(() => {
    const node = ref.current
    if (!node) return
    const io = new IntersectionObserver(
      (entries) => setOnScreen(entries.at(-1)!.isIntersecting),
      { threshold }
    )
    io.observe(node)
    return () => io.disconnect()
  }, [ref, threshold])
  return onScreen
}

/**
 * For demos that play once on arrival. They rest on their finished state until the
 * first pixel shows ("resting"), get ready while they're still too low to read
 * ("coming"), and start once they're properly in view ("here").
 */
export function useArrival(ref: RefObject<Element | null>, threshold = 0.4) {
  const [stage, setStage] = useState<"resting" | "coming" | "here">("resting")
  useEffect(() => {
    const node = ref.current
    if (!node || window.matchMedia(REDUCED).matches) return
    const io = new IntersectionObserver(
      (entries) => {
        const entry = entries.at(-1)!
        if (entry.intersectionRatio >= threshold) {
          setStage("here")
          io.disconnect()
        } else if (entry.isIntersecting) {
          setStage("coming")
        } else {
          setStage("resting")
        }
      },
      { threshold: [0, threshold] }
    )
    io.observe(node)
    return () => io.disconnect()
  }, [ref, threshold])
  return stage
}

/** A key you can hold with a mouse, a finger, Space or Enter, or just tap. */
export function usePress(onDown: () => void, onUp: (heldMs: number) => void) {
  const since = useRef<number | null>(null)

  const down = () => {
    if (since.current !== null) return
    since.current = performance.now()
    onDown()
  }
  const up = () => {
    if (since.current === null) return
    const held = performance.now() - since.current
    since.current = null
    onUp(held)
  }
  const isPressKey = (event: KeyboardEvent) =>
    event.key === " " || event.key === "Enter"

  return {
    onPointerDown: (event: PointerEvent<HTMLElement>) => {
      if (event.button !== 0) return
      event.currentTarget.setPointerCapture(event.pointerId)
      down()
    },
    onPointerUp: up,
    onPointerCancel: up,
    onLostPointerCapture: up,
    onKeyDown: (event: KeyboardEvent) => {
      if (!isPressKey(event)) return
      event.preventDefault()
      if (!event.repeat) down()
    },
    onKeyUp: (event: KeyboardEvent) => {
      if (!isPressKey(event)) return
      event.preventDefault()
      up()
    },
    onBlur: up,
    // Screen readers click without a pointer or a key.
    onClick: (event: MouseEvent) => {
      if (event.detail !== 0 || since.current !== null) return
      down()
      up()
    },
    // A long press on a phone is a hold, not a request for a menu.
    onContextMenu: (event: MouseEvent) => event.preventDefault(),
  }
}
