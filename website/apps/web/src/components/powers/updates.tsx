import { useEffect, useState } from "react"
import { ArrowDownToLine, Check, RotateCcw } from "lucide-react"

import { ReplayButton } from "@/components/replay-button"
import { VERSION } from "@/lib/release"

const PREVIOUS = "v0.8.0"

type State = "old" | "busy" | "new"

/** The whole update experience, start to finish. */
export function Updates() {
  const [state, setState] = useState<State>("old")
  useEffect(() => {
    if (state !== "busy") return
    const timer = window.setTimeout(() => setState("new"), 1300)
    return () => window.clearTimeout(timer)
  }, [state])

  return (
    <div className="flex flex-1 flex-col items-center justify-center rounded-[12px] border border-border bg-background px-5 py-7 text-center">
      <img
        src="/icon.png"
        alt=""
        width={72}
        height={72}
        data-state={state}
        className="update-icon size-[72px] object-contain"
      />
      <p className="mt-3 text-[17px] font-medium">Yap</p>
      <p
        role="status"
        className="mt-0.5 flex h-5 items-center gap-1.5 text-[13.5px] text-muted-foreground"
      >
        {state === "new" && (
          <Check
            aria-hidden="true"
            className="size-3.5 text-yap"
            strokeWidth={2.6}
          />
        )}
        {state === "old" && `${PREVIOUS}, feeling its age`}
        {state === "busy" && "Updating…"}
        {state === "new" && `${VERSION}, and that was it`}
      </p>
      <div className="relative mt-4 h-1 w-40 overflow-hidden rounded-full bg-white/8">
        <span data-state={state} className="update-progress" />
      </div>
      <ReplayButton
        icon={state === "new" ? RotateCcw : ArrowDownToLine}
        className="mt-4"
        disabled={state === "busy"}
        onClick={() => setState(state === "new" ? "old" : "busy")}
      >
        {state === "new" ? "Again, that was fun" : `Update to ${VERSION}`}
      </ReplayButton>
    </div>
  )
}
