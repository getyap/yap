import { ArrowRight } from "lucide-react"

type Example = {
  heard: { text: string; cut?: boolean }[]
  pasted: string
}

/* Every pair is real output from CleanupTagger v3.1. Rerun the model before
   changing one: it leaves some corrections alone, so a plausible pair can be false. */
const EXAMPLES: Example[] = [
  {
    heard: [
      { text: "Let's meet on " },
      { text: "Tuesday, sorry,", cut: true },
      { text: " Wednesday." },
    ],
    pasted: "Let's meet on Wednesday.",
  },
  {
    heard: [
      { text: "Hey, can we meet tomorrow at " },
      { text: "5 pm? No,", cut: true },
      { text: " 6 pm." },
    ],
    pasted: "Hey, can we meet tomorrow at 6 pm.",
  },
  {
    heard: [
      { text: "Um,", cut: true },
      { text: " deploy to " },
      { text: "staging, actually no,", cut: true },
      { text: " production." },
    ],
    pasted: "Deploy to production.",
  },
  {
    heard: [{ text: "Keep --port 8080 and --port 9090." }],
    pasted: "Keep --port 8080 and --port 9090.",
  },
]

const FACTS = [
  {
    title: "Off until you want it",
    body: "A 27–30 MB download you turn on in Models, and can remove there too.",
  },
  {
    title: "Runs on your computer",
    body: "Hex CleanupTagger v3.1, on Core ML for macOS and ONNX Runtime for Windows and Linux.",
  },
  {
    title: "Careful by design",
    body: "Negations, flags and numbers stay put. If cleanup is unsure, you get your original words.",
  },
]

export function CleanupSection() {
  return (
    <section
      id="cleanup"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-balance text-foreground sm:text-[38px]">
            Change your mind mid-sentence.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Yap drops the “um” and keeps the correction you meant. Built for
            English, and it can miss one.
          </p>
        </div>

        <div className="mt-10 overflow-hidden rounded-[16px] border border-white/[0.09] bg-[#090b10]">
          <div
            aria-hidden="true"
            className="hidden grid-cols-[1fr_20px_1fr] gap-6 border-b border-white/[0.07] px-7 py-3 text-[12.5px] text-muted-foreground md:grid"
          >
            <span>You say</span>
            <span />
            <span>Yap pastes</span>
          </div>
          <ul className="divide-y divide-white/[0.07]">
            {EXAMPLES.map((example) => (
              <li
                key={example.pasted}
                className="grid grid-cols-1 gap-2 px-5 py-5 sm:px-7 md:grid-cols-[1fr_20px_1fr] md:items-center md:gap-6"
              >
                <p className="text-[15.5px] leading-[1.6] text-muted-foreground">
                  <span className="sr-only">You say: </span>
                  {example.heard.map((part) =>
                    part.cut ? (
                      <del key={part.text} className="cleanup-cut">
                        {part.text}
                      </del>
                    ) : (
                      <span key={part.text}>{part.text}</span>
                    )
                  )}
                </p>
                <ArrowRight
                  className="hidden size-4 text-white/30 md:block"
                  strokeWidth={1.5}
                  aria-hidden="true"
                />
                <p className="text-[15.5px] leading-[1.6] text-foreground">
                  <span className="sr-only">Yap pastes: </span>
                  {example.pasted}
                </p>
              </li>
            ))}
          </ul>
        </div>

        <dl className="mt-8 grid grid-cols-1 gap-x-8 gap-y-6 md:grid-cols-3">
          {FACTS.map((fact) => (
            <div key={fact.title}>
              <dt className="text-[14.5px] font-medium text-foreground">
                {fact.title}
              </dt>
              <dd className="mt-1.5 text-[14px] leading-[1.6] text-muted-foreground">
                {fact.body}
              </dd>
            </div>
          ))}
        </dl>
      </div>
    </section>
  )
}
