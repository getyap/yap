import { AsciiPipeline } from "@/components/ascii-pipeline"
import { Benchmarks } from "@/components/benchmarks"
import { Cta } from "@/components/cta"
import { HudDemo } from "@/components/hud-demo"
import { InstallSection } from "@/components/install-section"
import { Reveal } from "@/components/reveal"
import { SiteFooter } from "@/components/site-footer"
import { SiteHeader } from "@/components/site-header"

const DMG_URL =
  "https://github.com/mohiwalla/fishpr-mac/releases/download/v0.2.0/fishpr-v0.2.0.dmg"
const REPO_URL = "https://github.com/mohiwalla/fishpr-mac"

export function HomePage() {
  return (
    <div id="top" className="min-h-screen bg-[#050608] text-foreground">
      <SiteHeader />

      <main>
        {/* Full-viewport atmospheric hero */}
        <section className="hero">
          <img
            src="/hero-scene.jpg"
            alt=""
            aria-hidden
            className="hero-scene"
          />
          <div className="hero-scrim" aria-hidden />

          <div className="site-container flex flex-1 flex-col justify-between pt-20 pb-14 sm:pt-28 sm:pb-16">
            <div className="hero-enter max-w-[740px]">
              <h1 className="display-heading text-[42px] leading-[1.06] text-foreground sm:text-[60px] lg:text-[68px]">
                Voice dictation for macOS, minus the gigabyte of Chromium.
              </h1>
              <p className="mt-6 max-w-[560px] text-[16.5px] leading-[1.6] text-foreground/72 sm:text-[18px]">
                Hold a key to speak, tap to lock hands-free, and watch clean
                text land at your cursor without touching your clipboard. Built
                in pure Swift—3.5 MB on disk, 24 MB in memory.
              </p>

              <div className="hero-enter-delay mt-9 flex flex-wrap items-center gap-3.5">
                <Cta href={DMG_URL} icon="download" download>
                  Download for macOS
                </Cta>
                <Cta href={REPO_URL} variant="link">
                  View on GitHub
                </Cta>
              </div>
            </div>

            {/* Quiet bottom metadata strip */}
            <div className="hero-enter-delay mt-16 flex flex-wrap items-center gap-x-8 gap-y-2 border-t border-white/[0.08] pt-5 font-mono text-[12px] text-muted-foreground">
              <span>3.5 MB native arm64 app</span>
              <span>24 MB steady RAM</span>
              <span>macOS 14+ · Liquid Glass ready</span>
              <span>Open source · MIT</span>
            </div>
          </div>
        </section>

        <Reveal>
          <HudDemo />
        </Reveal>

        <Reveal>
          <Benchmarks />
        </Reveal>

        <Reveal>
          <AsciiPipeline />
        </Reveal>

        <Reveal>
          <InstallSection />
        </Reveal>
      </main>

      <SiteFooter />
    </div>
  )
}
