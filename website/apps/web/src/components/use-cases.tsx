import type { ReactNode } from "react"

import { cn } from "@workspace/ui/lib/utils"

/** Where Yap leaves the cursor after pasting. */
function Caret() {
  return <span aria-hidden="true" className="sample-caret" />
}

/** Text already on screen before you hold the key. */
function Typed({ children }: { children: ReactNode }) {
  return <span className="text-muted-foreground">{children}</span>
}

const USE_CASES: {
  title: string
  body: string
  where: string
  logos: string[]
  className: string
  sample: ReactNode
}[] = [
  {
    title: "Prompts with the detail left in",
    body: "Say the constraints, the edge cases and what not to touch. You'd skip half of it if you had to type it.",
    where: "Claude Code, Cursor, any terminal",
    logos: ["claude-code", "cursor_dark"],
    className: "lg:col-span-7",
    sample: (
      <p className="font-mono text-[13px] leading-[1.7]">
        <Typed>&gt; </Typed>
        The history list jumps when I delete a row. Keep the scroll position,
        add a test that deletes from the middle of a long list, and don't touch
        the search code.
        <Caret />
      </p>
    ),
  },
  {
    title: "Replies that pick up mid-sentence",
    body: "Yap reads the text around your cursor, then gets the space and the lowercase right.",
    where: "Slack, Teams, email",
    logos: ["slack", "microsoft-teams", "gmail"],
    className: "lg:col-span-5",
    sample: (
      <p className="text-[14.5px] leading-[1.65]">
        <Typed>Thanks Priya, </Typed>
        that works for me. I'll send the notes tonight.
        <Caret />
      </p>
    ),
  },
  {
    title: "Long thoughts, hands free",
    body: "Lock recording on, lean back and think out loud. It lands as punctuated text.",
    where: "Notion, Obsidian, Google Docs, Markdown",
    logos: ["notion", "obsidian"],
    className: "lg:col-span-5",
    sample: (
      <div className="text-[14.5px] leading-[1.65]">
        <p>
          <Typed># Onboarding</Typed>
        </p>
        <p className="mt-1.5">
          People quit at the permissions screen. We ask for two things before
          showing why. Let them try it once, then ask.
          <Caret />
        </p>
      </div>
    ),
  },
  {
    title: "Reviews people can act on",
    body: "Explain the problem and the fix, instead of leaving “handle 401?”.",
    where: "Pull requests, issues, bug reports",
    logos: ["github_dark", "linear"],
    className: "lg:col-span-7",
    sample: (
      <p className="text-[14.5px] leading-[1.65]">
        This retries on every error, including a 401, so someone who's signed
        out waits through three attempts for nothing. Can we stop on auth errors
        and only retry timeouts?
        <Caret />
      </p>
    ),
  },
]

export function UseCases() {
  return (
    <section id="use-cases" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            For everything you'd rather say than type.
          </h2>
          <p className="section-lede">
            If you can type there, you can talk there.
          </p>
        </div>

        <ul className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-12">
          {USE_CASES.map((item) => (
            <li
              key={item.title}
              className={cn("panel flex flex-col p-5 sm:p-6", item.className)}
            >
              <h3 className="text-[16.5px] font-medium tracking-[-0.01em] text-foreground">
                {item.title}
              </h3>
              <p className="mt-1.5 max-w-[56ch] text-[14px] leading-[1.6] text-muted-foreground">
                {item.body}
              </p>
              <div className="mt-5 flex flex-1 items-center rounded-lg border border-border bg-background px-4 py-4 text-foreground sm:px-5">
                {item.sample}
              </div>
              <div className="mt-4 flex items-center gap-3">
                <div aria-hidden="true" className="flex flex-none gap-2">
                  {item.logos.map((logo) => (
                    <img
                      key={logo}
                      src={`/logos/${logo}.svg`}
                      alt=""
                      width={16}
                      height={16}
                      className="size-4 object-contain"
                    />
                  ))}
                </div>
                <p className="text-[13px] text-muted-foreground">
                  {item.where}
                </p>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </section>
  )
}
