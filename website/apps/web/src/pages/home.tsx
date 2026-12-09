import { useState } from "react"

import { AsciiPipeline } from "@/components/ascii-pipeline"
import { Benchmarks } from "@/components/benchmarks"
import { Cta } from "@/components/cta"
import { HudDemo } from "@/components/hud-demo"
import { InstallSection } from "@/components/install-section"
import { Reveal } from "@/components/reveal"
import { SiteFooter } from "@/components/site-footer"
import { SiteHeader } from "@/components/site-header"
import {
  PLATFORMS,
  REPO_URL,
  detectPlatform,
  type Platform,
} from "@/lib/release"

export function HomePage() {
  const [detected] = useState(detectPlatform)
  const [platform, setPlatform] = useState<Platform>(detected ?? "macos")
  const heroInfo = detected ? PLATFORMS[detected] : null

  return (
    <div id="top" className="min-h-screen bg-background text-foreground">
      <a
        href="#main-content"
        className="sr-only focus:not-sr-only focus:fixed focus:top-3 focus:left-3 focus:z-50 focus:rounded-full focus:border focus:border-border focus:bg-card focus:px-4 focus:py-2 focus:text-sm focus:font-medium focus:text-foreground"
      >
        Skip to content
      </a>

      <SiteHeader />

      <main id="main-content">
        {/* Full-viewport atmospheric hero */}
        <section className="hero">
          <img
            src="/hero-scene.jpg"
            alt=""
            aria-hidden="true"
            className="hero-scene"
          />
          <div className="hero-scrim" aria-hidden="true" />

          <div className="site-container flex flex-1 flex-col justify-between pt-16 sm:pt-24">
            <div className="hero-enter max-w-[820px]">
              <h1 className="display-heading text-[38px] leading-[1.06] text-balance text-foreground sm:text-[52px] lg:text-[62px]">
                Voice dictation for Mac, Windows &amp; Linux, minus the bloat.
              </h1>
              <p className="mt-6 max-w-[520px] text-[16.5px] leading-[1.6] text-foreground/72 sm:text-[18px]">
                Hold a key to speak, release to paste at your cursor—without
                touching your clipboard.
              </p>

              <div className="hero-enter-delay mt-9 flex flex-wrap items-center gap-3.5">
                {heroInfo ? (
                  <Cta href={heroInfo.downloadUrl} icon="download" download>
                    Download for {heroInfo.label}
                  </Cta>
                ) : (
                  <Cta href="#install" icon="download">
                    Download Yap
                  </Cta>
                )}
                <Cta href={REPO_URL} variant="link">
                  View on GitHub
                </Cta>
              </div>
            </div>

            {/* Quiet bottom metadata strip */}
            <div className="hero-enter-delay mt-16 flex flex-wrap items-center gap-x-8 gap-y-2 border-t border-white/[0.08] py-6 text-[13px] leading-4 text-muted-foreground sm:py-7">
              <span>macOS 14+</span>
              <span>Windows 10/11</span>
              <span>KDE Plasma 6 Wayland</span>
              <span>22–36 MB memory</span>
              <span>Free &amp; open source</span>
            </div>
          </div>
        </section>

        <Reveal>
          <HudDemo platform={platform} />
        </Reveal>

        <Reveal>
          <Benchmarks />
        </Reveal>

        <Reveal>
          <AsciiPipeline />
        </Reveal>

        <Reveal>
          <InstallSection
            platform={platform}
            detected={detected}
            onPlatformChange={setPlatform}
          />
        </Reveal>
      </main>

      <SiteFooter />
    </div>
  )
}
