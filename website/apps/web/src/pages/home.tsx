import { AsciiPipeline } from "@/components/ascii-pipeline"
import { Benchmarks } from "@/components/benchmarks"
import { Cta } from "@/components/cta"
import { HudDemo } from "@/components/hud-demo"
import { InstallSection } from "@/components/install-section"
import { Reveal } from "@/components/reveal"
import { SiteFooter } from "@/components/site-footer"
import { SiteHeader } from "@/components/site-header"

const DMG_URL =
  "https://github.com/mohiwalla/yap/releases/download/v0.3.1/yap-v0.3.1.dmg"
const REPO_URL = "https://github.com/mohiwalla/yap"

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

          <div className="site-container flex flex-1 flex-col justify-between pt-16 sm:pt-24">
            <div className="hero-enter max-w-[820px]">
              <h1 className="display-heading text-[38px] leading-[1.06] text-balance text-foreground sm:text-[52px] lg:text-[62px]">
                Voice dictation for macOS, minus the bloat.
              </h1>
              <p className="mt-6 max-w-[520px] text-[16.5px] leading-[1.6] text-foreground/72 sm:text-[18px]">
                Hold a key to speak, release to paste at your cursor—without
                touching your clipboard.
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
            <div className="hero-enter-delay mt-16 flex flex-wrap items-center gap-x-8 gap-y-2 border-t border-white/[0.08] py-6 text-[13px] leading-4 text-muted-foreground sm:py-7">
              <span>3.5 MB download</span>
              <span>24 MB memory</span>
              <span>macOS 14+ · Apple Silicon</span>
              <span>Free &amp; open source</span>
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
