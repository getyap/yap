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
    "border-transparent bg-primary text-primary-foreground hover:bg-[#dedede]",
  outline:
    "border-white/14 bg-transparent text-foreground hover:border-white/28 hover:bg-white/[0.06]",
}

export function Cta({
  href,
  children,
  variant = "primary",
  icon = variant === "primary" ? (
    <Download
      className="size-4 transition-transform duration-150 ease-out group-hover:translate-y-0.5"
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
        "group inline-flex h-10 items-center justify-center gap-2 rounded-[9px] border px-3.5 text-[14.5px] leading-none font-medium tracking-[-0.01em] whitespace-nowrap select-none",
        "transition-[scale,background-color,border-color] duration-150 ease-out active:scale-[0.96]",
        icon && "pl-3",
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
