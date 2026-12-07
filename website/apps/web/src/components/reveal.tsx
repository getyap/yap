import { useEffect, useRef, useState, type ReactNode } from "react"

import { cn } from "@workspace/ui/lib/utils"

type Props = {
  children: ReactNode
  className?: string
  id?: string
}

export function Reveal({ children, className, id }: Props) {
  const ref = useRef<HTMLDivElement>(null)
  const [visible, setVisible] = useState(
    () =>
      typeof window !== "undefined" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
  )

  useEffect(() => {
    const node = ref.current
    if (!node || visible) return
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          setVisible(true)
          io.disconnect()
        }
      },
      { rootMargin: "0px 0px -8% 0px", threshold: 0.05 }
    )
    io.observe(node)
    return () => io.disconnect()
  }, [visible])

  return (
    <div
      id={id}
      ref={ref}
      data-visible={visible ? "true" : "false"}
      className={cn("reveal", className)}
    >
      {children}
    </div>
  )
}
