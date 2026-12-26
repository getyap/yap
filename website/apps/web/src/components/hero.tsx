import { useRef } from "react"

import { AppleLogo, WindowsLogo } from "@/components/brand-logos"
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
      <div className="site-container flex flex-col items-center pt-10 text-center">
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
        <p ref={line} className="hero-description mt-11 text-muted-foreground">
          <span className="sr-only">
            Hold {hold.join(" + ")} and talk. Yap does the typing.
          </span>
          <span aria-hidden="true">
            <ComboKeys paused={!onScreen} reduced={reduced} />
          </span>
        </p>

        <div className="mt-10 flex w-full flex-wrap items-center justify-center gap-2.5">
          {detected ? (
            <Cta
              href={PLATFORMS[detected].downloadUrl}
              icon={
                {
                  macos: <AppleLogo className="-mt-0.5 size-4" />,
                  windows: <WindowsLogo className="size-[15px]" />,
                  linux: undefined,
                }[detected]
              }
              download
            >
              Download for {PLATFORMS[detected].label}
            </Cta>
          ) : (
            <Cta href="#install">Download Yap</Cta>
          )}
          <Cta
            href={REPO_URL}
            variant="outline"
            icon={
              <img src="/logos/github_dark.svg" alt="" width={16} height={16} />
            }
          >
            <span>
              <span className="sr-only sm:not-sr-only">View on </span>GitHub
            </span>
          </Cta>
        </div>
      </div>

      <div className="site-container mt-10">
        <HeroDemo platform={platform} />
      </div>
    </section>
  )
}
