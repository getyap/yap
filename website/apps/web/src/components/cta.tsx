import type { ReactNode } from "react"
import { ArrowRight, Download } from "lucide-react"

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
        rel={isExternal && !download ? "noopener noreferrer" : undefined}
        className={cn(
          "group relative inline-flex items-center rounded-full font-medium tracking-[-0.01em] whitespace-nowrap text-foreground",
          md ? "h-11 px-1.5 text-[15px] sm:px-3" : "h-9 px-2.5 text-[14px]",
          className
        )}
      >
        {children}
        <span
          aria-hidden
          className={cn(
            "absolute h-px bg-white/25 transition-colors duration-200 group-hover:bg-white/70",
            md
              ? "inset-x-1.5 bottom-[11px] sm:inset-x-3"
              : "inset-x-2.5 bottom-[9px]"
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
      data-cta=""
      className={cn(
        "group relative isolate inline-flex items-center rounded-full bg-(image:--cta) font-medium tracking-[-0.01em] whitespace-nowrap text-white",
        "shadow-[inset_0_1px_0_var(--cta-hi),inset_0_0_0_1px_var(--cta-rim)]",
        md
          ? "h-11 gap-3 pr-[5px] pl-5 text-[15px]"
          : "h-9 gap-2.5 pr-1 pl-3.5 text-[14px]",
        className
      )}
    >
      {/* gradients can't transition, so the hover fill fades in as an overlay */}
      <span
        aria-hidden
        data-cta-hover=""
        className="absolute inset-0 -z-10 rounded-full bg-(image:--cta-hover) opacity-0 shadow-[inset_0_1px_0_var(--cta-hi-hover),inset_0_0_0_1px_var(--cta-rim-hover)] transition-opacity duration-200 group-hover:opacity-100"
      />
      {children}
      <span
        aria-hidden
        data-cta-chip=""
        className={cn(
          "grid flex-none place-items-center rounded-full bg-cta-chip-bg text-cta-ink",
          "transition-transform duration-[250ms] ease-[cubic-bezier(.23,1,.32,1)]",
          icon === "external" && "group-hover:-rotate-45",
          md ? "size-[34px]" : "size-7"
        )}
      >
        {icon === "download" ? (
          <Download
            className={cn(
              md ? "size-4" : "size-3.5",
              "transition-transform duration-[250ms] ease-[cubic-bezier(.23,1,.32,1)] group-hover:translate-y-[1.5px]"
            )}
            strokeWidth={2}
          />
        ) : (
          <ArrowRight className={md ? "size-4" : "size-3.5"} strokeWidth={2} />
        )}
      </span>
    </a>
  )
}
