/* The three apps on the hero's desktop. Each has a fixed height, and a line that has
   landed keeps its own element, so nothing already on screen ever shifts. */
import { useLayoutEffect, useRef, type ReactNode } from "react"
import { Hash, Minus, SendHorizontal, Square, X } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { SCRIPT } from "@/lib/demo-script"
import type { Platform } from "@/lib/release"

export type AppView = {
  platform: Platform
  /** Finished lines that have moved on, and the one still sitting at the cursor. */
  sent: number
  draft: string | null
  /** The draft arrived a moment ago. */
  fresh: boolean
  /** Blink only in the window you're looking at. */
  active: boolean
}

export function AppWindow({
  platform,
  title,
  dark = false,
  barClassName,
  className,
  children,
}: {
  platform: Platform
  title: string
  dark?: boolean
  barClassName?: string
  className?: string
  children: ReactNode
}) {
  const mac = platform === "macos"
  return (
    <div className={cn("app-window flex flex-col", className)}>
      <div
        className={cn(
          "relative flex h-9 flex-none items-center border-b text-[12.5px]",
          mac ? "px-3.5" : "justify-between pl-3.5",
          dark ? "border-white/[0.07]" : "border-black/[0.06]",
          barClassName
        )}
      >
        {mac ? (
          <>
            <span className="flex gap-2">
              <span className="size-3 rounded-full bg-[#ff5f57]" />
              <span className="size-3 rounded-full bg-[#febc2e]" />
              <span className="size-3 rounded-full bg-[#28c840]" />
            </span>
            <span className="absolute inset-x-16 truncate text-center font-medium">
              {title}
            </span>
          </>
        ) : (
          <>
            <span className="min-w-0 truncate">{title}</span>
            <span className="flex h-full flex-none">
              {[Minus, Square, X].map((Icon, i) => (
                <span
                  key={i}
                  className="grid w-8 place-items-center opacity-70 sm:w-11"
                >
                  <Icon
                    className={i === 1 ? "size-[10.5px]" : "size-[14px]"}
                    strokeWidth={i === 1 ? 2 : 1.6}
                  />
                </span>
              ))}
            </span>
          </>
        )}
      </div>
      {children}
    </div>
  )
}

/** Fills from the top, then scrolls once it's full, like the real thing. */
function Scrollback({
  className,
  children,
}: {
  className?: string
  children: ReactNode
}) {
  const pane = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    const node = pane.current
    if (node) node.scrollTop = node.scrollHeight
  })
  return (
    <div ref={pane} className={cn("min-h-0 flex-1 overflow-hidden", className)}>
      {children}
    </div>
  )
}

/** The line at the cursor. The caret waits in front of it and ends up behind it. */
function AtCursor({ draft, fresh, active }: AppView) {
  return (
    <>
      {draft && (
        <span
          className={cn(fresh && "just-landed", "[overflow-wrap:anywhere]")}
        >
          {draft}
        </span>
      )}
      {/* A new caret each time it jumps, because it isn't sliding there. */}
      <span
        key={draft ? "after" : "before"}
        className={cn("app-caret", active && "app-caret-blink")}
      />
    </>
  )
}

export function NotesWindow(view: AppView) {
  const item = "flex gap-2.5"
  const dash = <span className="text-[#a8a59d]">–</span>
  return (
    <AppWindow
      platform={view.platform}
      title={
        {
          macos: "Pizza night",
          windows: "pizza-night.txt – Notepad",
          linux: "pizza-night.txt – Kate",
        }[view.platform]
      }
      barClassName="bg-[#f3f1ec] text-[#4a4843]"
      className="bg-[#fdfcf9]"
    >
      <Scrollback className="px-5 py-4 text-[15px] leading-[1.55] text-[#2b2a27] sm:px-7 sm:py-5 sm:text-[16.5px] sm:leading-[1.72]">
        <p className="text-[20px] font-semibold tracking-[-0.01em] text-[#1d1c1a] sm:text-[22px]">
          Pizza night
        </p>
        <ul className="mt-1.5 space-y-0.5 sm:mt-2">
          {["Text the group chat", "Clean the kitchen, sort of"].map((line) => (
            <li key={line} className={item}>
              {dash}
              {line}
            </li>
          ))}
          {SCRIPT.notes.slice(0, view.sent + 1).map(({ typed }, i) => (
            <li key={typed} className={item}>
              {dash}
              <span>{i < view.sent ? typed : <AtCursor {...view} />}</span>
            </li>
          ))}
        </ul>
      </Scrollback>
    </AppWindow>
  )
}

function SlackMessage({
  name,
  time,
  color,
  children,
}: {
  name: string
  time: string
  color: string
  children: ReactNode
}) {
  return (
    <div className="flex gap-2.5">
      <span
        className={cn(
          "mt-0.5 grid size-8 flex-none place-items-center rounded-[7px] text-[13px] font-semibold text-white",
          color
        )}
      >
        {name[0]}
      </span>
      <div className="min-w-0">
        <p className="leading-[1.35]">
          <span className="font-semibold text-[#1d1c1d]">{name}</span>{" "}
          <span className="text-[11.5px] text-[#616061]">{time}</span>
        </p>
        {children}
      </div>
    </div>
  )
}

export function SlackWindow(view: AppView) {
  const lines = SCRIPT.slack.slice(0, view.sent).map((line) => line.typed)
  return (
    <AppWindow
      platform={view.platform}
      title="Slack"
      dark
      barClassName="bg-[#350d36] text-[#e8dfe8]"
      className="bg-white"
    >
      <div className="grid min-h-0 flex-1 text-[14px] leading-[1.45] text-[#1d1c1d] sm:grid-cols-[152px_1fr] sm:text-[14.5px]">
        <div className="hidden bg-[#3f0e40] px-2.5 py-3 text-[13px] text-[#cbbacb] sm:block">
          <p className="px-2 font-semibold text-white">Very Good Co.</p>
          <ul className="mt-2.5 space-y-px">
            {["general", "launch-day", "cat-photos"].map((channel) => (
              <li
                key={channel}
                className={cn(
                  "flex items-center gap-1.5 rounded-[6px] px-2 py-[3px]",
                  channel === "launch-day" && "bg-[#1164a3] text-white"
                )}
              >
                <Hash className="size-3.5 flex-none opacity-75" />
                {channel}
              </li>
            ))}
          </ul>
        </div>
        <div className="flex min-h-0 min-w-0 flex-col">
          <p className="hidden h-10 flex-none items-center gap-1 border-b border-black/[0.09] px-4 font-semibold sm:flex">
            <Hash className="size-4 flex-none" strokeWidth={2.4} />
            launch-day
          </p>
          <Scrollback className="space-y-2.5 px-4 py-3">
            <SlackMessage name="Sam" time="10:41" color="bg-[#e8912d]">
              Are you joining? We're all staring at your empty square.
            </SlackMessage>
            {lines.length > 0 && (
              <SlackMessage name="You" time="10:42" color="bg-[#2b8a6e]">
                {lines.map((line) => (
                  <p key={line}>{line}</p>
                ))}
              </SlackMessage>
            )}
          </Scrollback>
          <div className="mx-3 mb-3 flex min-h-[62px] flex-none items-end gap-2 rounded-[9px] border border-[#1d1c1d]/30 px-3 py-2 max-[359px]:min-h-[80px]">
            <p className="min-w-0 flex-1 self-start">
              <AtCursor {...view} />
              {!view.draft && (
                <span className="text-[#1d1c1d]/45">Message #launch-day</span>
              )}
            </p>
            <span
              className={cn(
                "grid size-7 flex-none place-items-center rounded-[6px] transition-colors duration-150",
                view.draft ? "bg-[#007a5a] text-white" : "text-[#1d1c1d]/30"
              )}
            >
              <SendHorizontal className="size-4" strokeWidth={2} />
            </span>
          </div>
        </div>
      </div>
    </AppWindow>
  )
}

export function ClaudeWindow(view: AppView) {
  const lines = SCRIPT.claude.slice(0, view.sent)
  return (
    <AppWindow
      platform={view.platform}
      title="claude — pizza-tracker"
      dark
      barClassName="bg-[#1b1b1b] text-[#b9b9b9]"
      className="bg-[#0e0e0e] [--flash:rgb(96_146_255/58%)]"
    >
      <Scrollback className="space-y-3 px-4 py-4 font-mono text-[12.5px] leading-[1.6] text-[#ededed] sm:px-5 sm:text-[13.5px]">
        <div className="mb-4 flex items-center gap-3">
          <img
            src="/logos/claude-code.svg"
            alt=""
            width={36}
            height={36}
            className="size-9 object-contain"
          />
          <p>
            <span className="font-semibold">Claude Code</span>
            <br />
            <span className="text-[#8d8d8d]">~/pizza-tracker</span>
          </p>
        </div>
        {lines.map((line) => (
          <div key={line.typed}>
            <p className="flex gap-2 text-[#9a9a9a]">
              <span>&gt;</span>
              <span>{line.typed}</span>
            </p>
            {line.reply && (
              <p className="mt-0.5 flex gap-2">
                <span className="text-[#d97757]">●</span>
                <span>{line.reply}</span>
              </p>
            )}
          </div>
        ))}
        {/* A fresh prompt every time, below the last answer. */}
        <div
          key={`prompt-${view.sent}`}
          className="flex min-h-[38px] gap-2 border-y border-white/20 py-2"
        >
          <span className="text-[#8d8d8d]">&gt;</span>
          <p className="min-w-0">
            <AtCursor {...view} />
          </p>
        </div>
      </Scrollback>
    </AppWindow>
  )
}
