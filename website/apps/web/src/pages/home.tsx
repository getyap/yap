import { useState } from "react"

import { Benchmarks } from "@/components/benchmarks"
import { CleanupSection } from "@/components/cleanup-section"
import { FlowSection } from "@/components/flow-section"
import { Hero } from "@/components/hero"
import { InstallSection } from "@/components/install-section"
import { ModelsSection } from "@/components/models-section"
import { Powers } from "@/components/powers"
import { Reveal } from "@/components/reveal"
import { SiteFooter } from "@/components/site-footer"
import { SiteHeader } from "@/components/site-header"
import { UseCases } from "@/components/use-cases"
import { detectPlatform, type Platform } from "@/lib/release"

export function HomePage() {
  const [detected] = useState(detectPlatform)
  const [platform, setPlatform] = useState<Platform>(detected ?? "macos")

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
        <Hero platform={detected ?? "macos"} detected={detected} />

        <Reveal>
          <UseCases />
        </Reveal>

        <Reveal>
          <FlowSection platform={platform} />
        </Reveal>

        <Reveal>
          <CleanupSection />
        </Reveal>

        <Reveal>
          <ModelsSection platform={platform} onPlatformChange={setPlatform} />
        </Reveal>

        <Reveal>
          <Benchmarks platform={platform} />
        </Reveal>

        <Reveal>
          <Powers platform={platform} />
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
