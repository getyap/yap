import { cn } from "@workspace/ui/lib/utils"

/** Fades between lines of text that share one spot, so nothing around them moves. */
export function Swap({
  lines,
  shown,
  className,
}: {
  lines: string[]
  shown: number
  className?: string
}) {
  return (
    <span aria-hidden="true" className={cn("swap", className)}>
      {lines.map((line, i) => (
        <span key={line} data-shown={i === shown}>
          {line}
        </span>
      ))}
    </span>
  )
}
