export type AppId = "notes" | "slack" | "claude"

/** `cut` words are the ones you took back. Cleanup drops them. */
export type Said = { text: string; cut?: boolean }[]

export type Line = {
  said: Said
  typed: string
  /** What shows up under your message once you've sent it. */
  reply?: string
}

/* Every line with a `cut` is real output from the cleanup model: they come from the
   golden pairs in crates/yap-core/src/cleanup/mod.rs and Tests/cleanup.tsv, plus the
   deploy line from #cleanup. Rerun the model before inventing a new one. */
export const SCRIPT: Record<AppId, Line[]> = {
  notes: [
    {
      said: [
        { text: "We need " },
        { text: "12, sorry, like", cut: true },
        { text: " 15 boxes." },
      ],
      typed: "We need 15 boxes.",
    },
    {
      said: [{ text: "Ask Priya to bring the karaoke machine." }],
      typed: "Ask Priya to bring the karaoke machine.",
    },
    {
      said: [{ text: "Hide the karaoke machine before Dave gets here." }],
      typed: "Hide the karaoke machine before Dave gets here.",
    },
  ],
  slack: [
    {
      said: [
        { text: "Give me " },
        { text: "five minutes, no, like", cut: true },
        { text: " ten minutes." },
      ],
      typed: "Give me ten minutes.",
    },
    {
      said: [
        { text: "The cat fell asleep on my keyboard, so I'm saying this." },
      ],
      typed: "The cat fell asleep on my keyboard, so I'm saying this.",
    },
    {
      said: [{ text: "Start without me. I'll bring snacks and opinions." }],
      typed: "Start without me. I'll bring snacks and opinions.",
    },
  ],
  claude: [
    {
      said: [
        {
          text: "Fix the login bug, add a test, and please don't touch anything else.",
        },
      ],
      typed:
        "Fix the login bug, add a test, and please don't touch anything else.",
      reply: "Fixed, tested, and hands off the rest.",
    },
    {
      said: [
        { text: "Um,", cut: true },
        { text: " deploy to " },
        { text: "staging, actually no,", cut: true },
        { text: " production." },
      ],
      typed: "Deploy to production.",
      reply: "Deploying. Deep breaths.",
    },
    {
      said: [{ text: "Now explain what you changed like I'm five." }],
      typed: "Now explain what you changed like I'm five.",
    },
  ],
}

export const APP_ORDER: AppId[] = ["notes", "slack", "claude"]

export type SpokenWord = { text: string; part: number }

/** The words in the order you say them, each remembering which part it came from. */
export function wordsOf(said: Said): SpokenWord[] {
  return said.flatMap(({ text }, part) =>
    text
      .trim()
      .split(" ")
      .map((word) => ({ text: word, part }))
  )
}

/** Longer words take longer to say, and commas breathe. About twice as fast as anyone
    really talks, so a whole dictation is over in a second or so. */
export function msToSay(word: string) {
  return 44 + word.length * 7 + (/[,.?]$/.test(word) ? 45 : 0)
}

/** Long words are loud, commas dip, and once you've run out of words it goes quiet. */
export function loudnessOf(word: string | undefined) {
  if (!word) return 0
  return /[,.?]$/.test(word) ? 0.45 : Math.min(1, 0.55 + word.length * 0.075)
}
