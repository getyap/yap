import type { ComponentProps } from "react"
import { RotateCcw, type LucideIcon } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

/** The one small button every demo card uses. */
export function ReplayButton({
  icon: Icon = RotateCcw,
  className,
  children,
  ...props
}: ComponentProps<"button"> & { icon?: LucideIcon }) {
  return (
    <button
      type="button"
      className={cn(
        "inline-flex h-8 flex-none cursor-pointer items-center gap-1.5 rounded-[8px] border border-white/12 bg-white/[0.04] pr-3 pl-2.5 text-[13px] font-medium whitespace-nowrap text-foreground select-none",
        "transition-[scale,background-color,border-color,opacity] duration-150 ease-out hover:border-white/20 hover:bg-white/[0.09] enabled:active:scale-[0.96] disabled:cursor-default disabled:opacity-45",
        className
      )}
      {...props}
    >
      <Icon aria-hidden="true" className="size-3.5" strokeWidth={2.2} />
      {children}
    </button>
  )
}
