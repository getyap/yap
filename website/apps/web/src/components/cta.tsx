import type { ReactNode } from "react"
import { Download } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

type Props = {
  href: string
  children: ReactNode
  variant?: "primary" | "outline"
  /** Defaults to the download arrow on primary and nothing on outline. */
  icon?: ReactNode
  className?: string
  download?: boolean
}

const VARIANTS = {
  primary:
    "border-white border-b-[#b8b8b8] bg-primary text-primary-foreground hover:bg-[#e4e4e4]",
  outline:
    "border-white/15 bg-white/[0.03] text-foreground hover:border-white/25 hover:bg-white/[0.08]",
}

export function Cta({
  href,
  children,
  variant = "primary",
  icon = variant === "primary" ? (
    <Download
      className="size-[17px] transition-transform duration-150 ease-out group-hover:translate-y-0.5"
      strokeWidth={2.25}
    />
  ) : undefined,
  className,
  download,
}: Props) {
  const newTab = href.startsWith("http") && !download

  return (
    <a
      href={href}
      download={download}
      target={newTab ? "_blank" : undefined}
      rel={newTab ? "noopener noreferrer" : undefined}
      data-cta={variant}
      className={cn(
        "group inline-flex h-11 items-center justify-center gap-2.5 rounded-[10px] border px-[18px] text-[15px] font-medium tracking-[-0.01em] whitespace-nowrap select-none max-sm:flex-1",
        "transition-[scale,background-color,border-color] duration-150 ease-out active:scale-[0.96]",
        icon && "pl-4",
        VARIANTS[variant],
        className
      )}
    >
      {icon && (
        <span aria-hidden="true" className="flex-none">
          {icon}
        </span>
      )}
      {children}
    </a>
  )
}
