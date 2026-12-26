import { useState } from "react"
import { Mic } from "lucide-react"

import { Swap } from "@/components/swap"
import { fitToContext } from "@/lib/text-context"

const SAID = "That ramen place"
const TEXT = [
  "",
  " is open late. Honestly, I'd move next door to",
  " if I could. Dinner idea (",
  "), anyone?",
]
const SPOTS = ["at the start", "after “next door to”", "in the brackets"]
const WHY = [
  "Capital T, because it starts the sentence.",
  "Small t, plus the space nobody typed.",
  "No stray spaces inside the brackets.",
]

/** The same three words, dropped anywhere, run through the rules the app uses. */
function fitted(slot: number) {
  return fitToContext(
    SAID,
    TEXT.slice(0, slot + 1).join(""),
    TEXT.slice(slot + 1).join("")
  )
}

export function Spacing() {
  const [slot, setSlot] = useState(1)

  return (
    <div className="flex flex-1 flex-col gap-3">
      <p className="flex items-center gap-2 text-[13.5px] text-muted-foreground">
        <Mic
          aria-hidden="true"
          className="size-3.5 text-yap"
          strokeWidth={2.2}
        />
        You say “{SAID}”. Pick a spot:
      </p>
      <div className="grid flex-1 items-center rounded-[12px] border border-border bg-background px-4 py-4 text-[17px] leading-[1.75] sm:px-6 sm:py-5 sm:text-[20px]">
        {/* All three sentences share the spot and fade into each other, so nothing
            jumps when the words move and the text around them wraps differently. */}
        <div className="swap">
          {WHY.map((_, filled) => (
            <span
              key={filled}
              data-shown={filled === slot}
              aria-hidden={filled !== slot}
              inert={filled !== slot}
            >
              {TEXT.map((text, i) => (
                <span key={i}>
                  <span className="text-muted-foreground">{text}</span>
                  {i < WHY.length &&
                    (i === filled ? (
                      <span className="whitespace-pre-wrap">{fitted(i)}</span>
                    ) : (
                      <button
                        type="button"
                        aria-label={`Put it ${SPOTS[i]}`}
                        onClick={() => setSlot(i)}
                        className="spacing-slot"
                      />
                    ))}
                </span>
              ))}
            </span>
          ))}
        </div>
      </div>
      <Swap
        lines={WHY}
        shown={slot}
        className="text-[13.5px] text-muted-foreground"
      />
      <p role="status" className="sr-only">
        {WHY[slot]}
      </p>
    </div>
  )
}
