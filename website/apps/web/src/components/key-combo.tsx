import { Fragment } from "react"

import { WindowsLogo } from "@/components/brand-logos"

/** Keep the side of a shortcut explicit without printing it on the keycap. */
export function KeyCombo({ keys }: { keys: string[] }) {
  return (
    <>
      {keys.map((key, i) => (
        <Fragment key={key}>
          {i > 0 && (
            <span aria-hidden="true" className="text-xs text-muted-foreground">
              +
            </span>
          )}
          {key.startsWith("Right ") && (
            <span className="text-xs text-muted-foreground">Right</span>
          )}
          <kbd className="kbd">
            {key === "Meta" ? (
              <>
                <WindowsLogo className="size-3" />
                <span className="sr-only">Windows</span>
              </>
            ) : (
              key.replace(/^Right /, "")
            )}
          </kbd>
        </Fragment>
      ))}
    </>
  )
}
