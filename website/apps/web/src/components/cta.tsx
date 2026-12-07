import type { ReactNode } from "react"
import { ArrowUpRight, Download } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

type Props = {
  href: string
  children: ReactNode
  variant?: "primary" | "link"
  icon?: "download" | "external"
  size?: "sm" | "md"
  className?: string
  download?: boolean
}

export function Cta({
  href,
  children,
  variant = "primary",
  icon = "download",
  size = "md",
  className,
  download,
}: Props) {
  const md = size === "md"
  const isExternal = href.startsWith("http")

  if (variant === "link") {
    return (
      <a
        href={href}
        target={isExternal && !download ? "_blank" : undefined}
        rel={isExternal && !download ? "noreferrer" : undefined}
        className={cn(
          "group relative inline-flex items-center gap-1.5 rounded-full font-medium tracking-[-0.01em] whitespace-nowrap text-foreground/85 transition-colors hover:text-foreground",
          md ? "h-11 px-3 text-[15px]" : "h-9 px-2.5 text-[14px]",
          className
        )}
      >
        <span>{children}</span>
        <span
          aria-hidden
          className={cn(
            "absolute inset-x-3 h-px bg-white/20 transition-colors duration-200 group-hover:bg-white/65",
            md ? "bottom-[10px]" : "inset-x-2.5 bottom-[8px]"
          )}
        />
      </a>
    )
  }

  return (
    <a
      href={href}
      download={download}
      target={isExternal && !download ? "_blank" : undefined}
      rel={isExternal && !download ? "noreferrer" : undefined}
      className={cn(
        "cta-pill group inline-flex items-center rounded-full font-medium tracking-[-0.01em] whitespace-nowrap",
        md
          ? "h-12 gap-3 pr-2 pl-5 text-[15px]"
          : "h-10 gap-2.5 pr-1.5 pl-4 text-[14px]",
        className
      )}
    >
      <span>{children}</span>
      <span
        aria-hidden
        className={cn(
          "cta-chip inline-flex items-center justify-center rounded-full text-foreground",
          md ? "size-8" : "size-7"
        )}
      >
        {icon === "download" ? (
          <Download className="size-3.5" strokeWidth={2} />
        ) : (
          <ArrowUpRight className="size-3.5" strokeWidth={2} />
        )}
      </span>
    </a>
  )
}
