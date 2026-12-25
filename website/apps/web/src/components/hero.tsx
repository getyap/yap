import { useRef } from "react"

import { Cta } from "@/components/cta"
import { HeroDemo } from "@/components/hero-demo"
import { ComboKeys } from "@/components/hero-keys"
import { YapWord } from "@/components/yap-word"
import { useOnScreen, useReducedMotion } from "@/lib/hooks"
import { PLATFORMS, REPO_URL, type Platform } from "@/lib/release"

export function Hero({
  platform,
  detected,
}: {
  platform: Platform
  detected: Platform | null
}) {
  const line = useRef<HTMLParagraphElement>(null)
  const onScreen = useOnScreen(line, 0)
  const reduced = useReducedMotion()
  const { hold } = PLATFORMS[platform].workflow

  return (
    <section className="hero-v2">
      <div className="site-container flex flex-col items-center pt-12 text-center sm:pt-14">
        <h1 className="display-heading hero-title text-foreground">
          Just{" "}
          <YapWord
            aria-describedby="yap-hint"
            className="hero-yap"
            popsClassName="top-[0.1em] left-1/2"
          >
            yap.
          </YapWord>
        </h1>
        <span id="yap-hint" hidden>
          Plays a silly sound
        </span>
        <p ref={line} className="hero-description mt-6 text-muted-foreground">
          <span className="sr-only">
            Hold {hold.join(" + ")} and talk. Yap does the typing.
          </span>
          <span aria-hidden="true">
            <ComboKeys paused={!onScreen} reduced={reduced} />
          </span>
        </p>

        <div className="mt-8 flex w-full flex-wrap items-center justify-center gap-3">
          {detected ? (
            <Cta href={PLATFORMS[detected].downloadUrl} download>
              Download for {PLATFORMS[detected].label}
            </Cta>
          ) : (
            <Cta href="#install">Download Yap</Cta>
          )}
          <Cta
            href={REPO_URL}
            variant="outline"
            icon={
              <img src="/logos/github_dark.svg" alt="" width={18} height={18} />
            }
          >
            View on GitHub
          </Cta>
        </div>
      </div>

      <div className="site-container mt-10 sm:mt-12">
        <HeroDemo platform={platform} />
      </div>
    </section>
  )
}
