import { ChartPanel } from "@/components/chart-panel"
import { CHARTS, MACHINE, NOTES } from "@/lib/benchmarks"

export function Benchmarks() {
  return (
    <section id="benchmarks" className="section">
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading section-title">
            Tiny next to the rest.
          </h2>
          <p className="section-lede">
            Yap runs all day, so it should barely be there. Here it is beside
            the others on the same Mac. Shorter is better.
          </p>
        </div>

        <div className="mt-10 grid grid-cols-1 gap-4 lg:grid-cols-2">
          {CHARTS.map((chart) => (
            <ChartPanel key={chart.title} chart={chart} />
          ))}
        </div>

        <div className="footnote mt-5! grid gap-1.5">
          <p>
            <span className="text-foreground/85">{MACHINE}.</span> {NOTES[0]}
          </p>
          <p>{NOTES[1]}</p>
        </div>
      </div>
    </section>
  )
}
