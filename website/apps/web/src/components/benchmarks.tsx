import { AppPanel } from "@/components/chart-panel"
import { PlatformMeasurements } from "@/components/platform-measurements"
import { FOOTPRINT, RUNTIME } from "@/lib/benchmarks"

export function Benchmarks() {
  return (
    <section id="benchmarks" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Tiny next to the rest.
          </h2>
          <p className="section-lede">
            Dictation sits in your menu bar all day, so it should barely be
            there. Here's Yap beside Superwhisper, Hex, MacWhisper and Wispr
            Flow on macOS. Shorter is better.
          </p>
        </div>

        <div className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-2">
          {FOOTPRINT.map((chart) => (
            <AppPanel key={chart.title} chart={chart} />
          ))}
        </div>
        <p className="footnote">
          Download sizes measured on 25 December 2026 from official releases.
          Installed sizes are unpacked .app bundles (Yap's 5.5 MB and Wispr
          Flow's 616.3 MB are live macOS readings from the v0.6.0 M4 benchmark).
          Optional downloaded speech models aren't counted.
        </p>

        <h3 className="section-heading mt-14 text-[22px] leading-[1.25] text-foreground sm:text-[26px]">
          Running beside Wispr Flow.
        </h3>
        <p className="mt-2 max-w-2xl text-[15px] leading-[1.6] text-muted-foreground">
          Both apps idle on the same Apple M4 MacBook.
        </p>
        <div className="mt-6 grid grid-cols-1 gap-4 lg:grid-cols-2">
          {RUNTIME.map((chart) => (
            <AppPanel key={chart.title} chart={chart} />
          ))}
        </div>
        <p className="footnote">
          Yap v0.6.0 with Yap Cloud, 16 GB of RAM, after 15 seconds at idle.
          Memory is the physical footprint Activity Monitor shows. Yap runs 1
          process, Wispr Flow runs 12. Total disk is the app, cache and support
          files; Yap's is estimated from an earlier reading plus the growth in
          app size.
        </p>

        <PlatformMeasurements />
      </div>
    </section>
  )
}
