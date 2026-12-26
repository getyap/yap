import { useEffect, useRef, type ReactNode } from "react"
import { Volume2, VolumeX } from "lucide-react"

import { cn } from "@workspace/ui/lib/utils"

import { Clipboard } from "@/components/powers/clipboard"
import { History } from "@/components/powers/history"
import { Music } from "@/components/powers/music"
import { Spacing } from "@/components/powers/spacing"
import { Stereo } from "@/components/powers/stereo"
import { Updates } from "@/components/powers/updates"
import { ReplayButton } from "@/components/replay-button"
import { useOnScreen } from "@/lib/hooks"
import { toggleMusic, useJukebox, warmUp } from "@/lib/jukebox"
import type { Platform } from "@/lib/release"

/** Both cards about sound share one player, and it's off until you ask. */
function Listen() {
  const { on } = useJukebox()
  return (
    <ReplayButton
      icon={on ? VolumeX : Volume2}
      onPointerEnter={warmUp}
      onFocus={warmUp}
      onClick={() => toggleMusic()}
      className="-my-1"
    >
      {on ? "Hush" : "Hear it"}
    </ReplayButton>
  )
}

function Power({
  title,
  body,
  action,
  className,
  children,
}: {
  title: string
  body: string
  action?: ReactNode
  className: string
  children: ReactNode
}) {
  return (
    <li className={cn("panel flex min-w-0 flex-col p-5 sm:p-6", className)}>
      <div className="flex items-start justify-between gap-4">
        <h3 className="card-title">{title}</h3>
        {action}
      </div>
      <p className="card-body mt-1.5 mb-6 max-w-[52ch]">{body}</p>
      {children}
    </li>
  )
}

export function Powers({ platform }: { platform: Platform }) {
  const section = useRef<HTMLElement>(null)
  const onScreen = useOnScreen(section, 0)

  // Music from a card you've scrolled past, or a tab you've left, is a mystery.
  useEffect(() => {
    if (!onScreen) toggleMusic(false)
    const leave = () => document.hidden && toggleMusic(false)
    document.addEventListener("visibilitychange", leave)
    return () => document.removeEventListener("visibilitychange", leave)
  }, [onScreen])

  return (
    <section id="features" ref={section} className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Voice to text, minus the drama.
          </h2>
          <p className="section-lede">
            All the fiddly little things, already handled. Go on, poke them.
          </p>
        </div>

        <ul className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-12">
          <Power
            title="Your AirPods stay in stereo"
            body="Bluetooth can't do hi-fi and a mic at once, so using the AirPods mic drops your music to phone-call quality (HFP). Set Yap to your Mac's mic, and you keep listening in full."
            action={<Listen />}
            className="lg:col-span-7"
          >
            <Stereo />
          </Power>
          <Power
            title="Your clipboard? Right where you left it."
            body="That link you copied ten minutes ago is still there after you dictate. Go ahead, check."
            className="lg:col-span-5"
          >
            <Clipboard platform={platform} />
          </Power>
          <Power
            title="The music takes a breath"
            body="Yap hushes your speakers while you talk, then puts the volume back exactly where you had it."
            action={<Listen />}
            className="lg:col-span-5"
          >
            <Music />
          </Power>
          <Power
            title="It joins the sentence you're in"
            body="Spaces and capitals fit whatever is around your cursor. Same words, any spot, no fixing up afterwards."
            className="lg:col-span-7"
          >
            <Spacing />
          </Power>
          <Power
            title="Everything you said, on the record"
            body="Every dictation is saved on your computer with its recording. Search it, spelling optional, and play it back."
            className="lg:col-span-7"
          >
            <History />
          </Power>
          <Power
            title="Updates without the ceremony"
            body="One nudge, one click, back to work. There's no web browser hiding inside, so there's not much to haul."
            className="lg:col-span-5"
          >
            <Updates />
          </Power>
        </ul>
      </div>
    </section>
  )
}
