import { useState } from "react"
import {
  Clipboard as ClipboardIcon,
  ClipboardPaste,
  Link,
  Mic,
} from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { ReplayButton } from "@/components/replay-button"
import { Swap } from "@/components/swap"
import type { Platform } from "@/lib/release"

const COPIED = "example.com/cat-hats"
const SAID = "You have to see this right now."

/** Copy, dictate, paste: the thing you copied first is still what comes out. */
export function Clipboard({ platform }: { platform: Platform }) {
  const [step, setStep] = useState<0 | 1 | 2>(0)
  // Yapping again starts a fresh message, so it fades in like the first one did.
  const [take, setTake] = useState(0)
  const pasteKeys = platform === "macos" ? "⌘V" : "Ctrl V"

  return (
    <div className="flex flex-1 flex-col gap-3">
      <div className="flex items-center gap-2.5 rounded-[10px] border border-dashed border-white/20 px-3.5 py-2.5 text-[13.5px]">
        <ClipboardIcon
          aria-hidden="true"
          className="size-4 flex-none text-muted-foreground"
          strokeWidth={1.8}
        />
        <span className="sr-only">In your clipboard: </span>
        <span className="flex min-w-0 items-center gap-1.5 font-medium">
          <Link aria-hidden="true" className="size-3.5 flex-none text-yap" />
          <span className="truncate">{COPIED}</span>
        </span>
        <Swap
          lines={["copied", "still there"]}
          shown={step === 2 ? 1 : 0}
          className="ml-auto flex-none text-right text-[12.5px] text-muted-foreground"
        />
      </div>

      <p className="min-h-[92px] flex-1 rounded-[10px] border border-border bg-background px-3.5 py-3 text-[14.5px] leading-[1.6]">
        {step > 0 && (
          <span key={take} className="just-landed-dark">
            {SAID}
          </span>
        )}
        {step > 1 && (
          <>
            {" "}
            <span className="just-landed-dark text-yap underline underline-offset-3">
              {COPIED}
            </span>
          </>
        )}
        <span
          className={cn(
            "app-caret bg-yap!",
            step > 0 && "ml-0.5",
            step < 2 && "app-caret-blink"
          )}
        />
        {step === 0 && <span className="ml-1 text-white/40">Message Jo</span>}
      </p>

      <div className="flex gap-2">
        <ReplayButton
          icon={Mic}
          className="flex-1 justify-center"
          onClick={() => {
            setStep(1)
            setTake(take + 1)
          }}
        >
          Yap a message
        </ReplayButton>
        <ReplayButton
          icon={ClipboardPaste}
          className="flex-1 justify-center"
          disabled={step !== 1}
          onClick={() => setStep(2)}
        >
          Paste
          <span
            aria-hidden="true"
            className="text-muted-foreground max-[359px]:hidden"
          >
            {pasteKeys}
          </span>
        </ReplayButton>
      </div>
    </div>
  )
}
