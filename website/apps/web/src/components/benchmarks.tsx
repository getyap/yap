type BarMetric = {
  label: string
  ratio: string
  wisprLabel: string
  fishprLabel: string
  fishprPct: number
}

const KPI_CARDS = [
  { num: "177×", title: "Smaller app bundle", sub: "3.5 MB vs 616.3 MB" },
  { num: "36×", title: "Less physical RAM", sub: "24 MB vs 871 MB" },
  { num: "11.3×", title: "Faster cold launch", sub: "158 ms vs 1,782 ms" },
  { num: "37×", title: "Fewer OS threads", sub: "6 vs 221 threads" },
]

const BAR_METRICS: BarMetric[] = [
  {
    label: "App bundle size (/Applications)",
    ratio: "177× smaller",
    wisprLabel: "616.3 MB",
    fishprLabel: "3.5 MB",
    fishprPct: 0.6,
  },
  {
    label: "Total disk footprint (app + support + cache)",
    ratio: "130× smaller",
    wisprLabel: "872.5 MB",
    fishprLabel: "6.7 MB",
    fishprPct: 0.8,
  },
  {
    label: "Physical memory (steady-state footprint)",
    ratio: "36× less RAM",
    wisprLabel: "871 MB",
    fishprLabel: "24 MB",
    fishprPct: 2.8,
  },
  {
    label: "Resident memory (RSS, all processes)",
    ratio: "16.8× less RSS",
    wisprLabel: "1,391 MB",
    fishprLabel: "83 MB",
    fishprPct: 6.0,
  },
  {
    label: "Cold launch to ready",
    ratio: "11.3× faster",
    wisprLabel: "1,782 ms",
    fishprLabel: "158 ms",
    fishprPct: 8.9,
  },
  {
    label: "Idle CPU (5 s avg, 15 s after launch)",
    ratio: "79× lower",
    wisprLabel: "15.7%",
    fishprLabel: "0.2%",
    fishprPct: 1.3,
  },
]

const BREAKDOWN_ROWS = [
  {
    metric: "Runtime stack",
    wispr: "Electron + Chromium",
    fishpr: "Native Swift / AppKit",
    delta: "Zero Chromium",
  },
  {
    metric: "Files inside .app",
    wispr: "1,145",
    fishpr: "7",
    delta: "164× fewer",
  },
  {
    metric: "Frameworks / Resources",
    wispr: "278 MB / 338 MB",
    fishpr: "0 MB / 2.3 MB",
    delta: "1.1 MB binary",
  },
  {
    metric: "Running processes",
    wispr: "12 (5 renderers, 4 helpers)",
    fishpr: "1",
    delta: "12× fewer",
  },
  {
    metric: "OS threads",
    wispr: "221",
    fishpr: "6",
    delta: "37× fewer",
  },
  {
    metric: "App Support data",
    wispr: "256.0 MB (580 files)",
    fishpr: "3.2 MB (26 files)",
    delta: "80× smaller",
  },
]

export function Benchmarks() {
  return (
    <section
      id="benchmarks"
      className="border-t border-white/[0.06] py-24 sm:py-28"
    >
      <div className="site-container">
        <div className="max-w-2xl">
          <h2 className="section-heading text-[30px] leading-[1.15] text-foreground sm:text-[38px]">
            Benchmarked against Wispr Flow on the same Mac.
          </h2>
          <p className="mt-3 text-[15.5px] leading-[1.6] text-muted-foreground">
            Dictation sits in your menu bar all day. It should cost 24 MB in one
            native process, not a gigabyte across twelve Chromium helpers.
          </p>
        </div>

        {/* 4 Summary Tiles */}
        <div className="mt-10 grid grid-cols-2 gap-3 sm:gap-4 lg:grid-cols-4">
          {KPI_CARDS.map((card) => (
            <div
              key={card.title}
              className="rounded-[12px] border border-white/[0.09] bg-[#0b0d12] p-5"
            >
              <div className="tabular font-heading text-[28px] font-medium tracking-[-0.03em] text-[#5eead4] sm:text-[32px]">
                {card.num}
              </div>
              <div className="mt-1.5 text-[14px] font-medium text-foreground">
                {card.title}
              </div>
              <div className="tabular mt-1 font-mono text-[12px] text-muted-foreground">
                {card.sub}
              </div>
            </div>
          ))}
        </div>

        {/* Horizontal Bars + Breakdown Table */}
        <div className="mt-4 grid grid-cols-1 gap-4 lg:grid-cols-12">
          <div className="rounded-[12px] border border-white/[0.09] bg-[#0b0d12] p-5 sm:p-6 lg:col-span-7">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h3 className="text-[14px] font-medium text-foreground">
                Size and runtime footprint (lower is better)
              </h3>
              <div className="flex items-center gap-4 text-[12px] text-muted-foreground">
                <span className="inline-flex items-center gap-1.5">
                  <span className="inline-block size-2.5 rounded-[3px] bg-[#5b7bb2]" />
                  Wispr Flow
                </span>
                <span className="inline-flex items-center gap-1.5">
                  <span className="inline-block size-2.5 rounded-[3px] bg-[#5eead4]" />
                  fishpr v0.2.0
                </span>
              </div>
            </div>

            <div className="mt-6 space-y-5">
              {BAR_METRICS.map((m) => (
                <div key={m.label} className="space-y-1.5">
                  <div className="flex items-baseline justify-between gap-2">
                    <span className="text-[13px] text-foreground/90">
                      {m.label}
                    </span>
                    <span className="tabular font-mono text-[11.5px] font-medium text-[#5eead4]">
                      {m.ratio}
                    </span>
                  </div>
                  <div className="space-y-1.5">
                    <div className="grid grid-cols-[72px_minmax(0,1fr)_74px] items-center gap-3">
                      <span className="text-[12px] text-muted-foreground">
                        Wispr Flow
                      </span>
                      <div className="h-[11px] overflow-hidden rounded-[3px] bg-white/[0.06]">
                        <div className="h-full w-full rounded-[3px] bg-[#5b7bb2]" />
                      </div>
                      <span className="tabular text-right font-mono text-[12px] text-foreground/90">
                        {m.wisprLabel}
                      </span>
                    </div>
                    <div className="grid grid-cols-[72px_minmax(0,1fr)_74px] items-center gap-3">
                      <span className="text-[12px] text-muted-foreground">
                        fishpr
                      </span>
                      <div className="h-[11px] overflow-hidden rounded-[3px] bg-white/[0.06]">
                        <div
                          className="h-full min-w-[4px] rounded-[3px] bg-[#5eead4]"
                          style={{ width: `${m.fishprPct}%` }}
                        />
                      </div>
                      <span className="tabular text-right font-mono text-[12px] text-[#5eead4]">
                        {m.fishprLabel}
                      </span>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          </div>

          <div className="flex flex-col justify-between rounded-[12px] border border-white/[0.09] bg-[#0b0d12] p-5 sm:p-6 lg:col-span-5">
            <div>
              <h3 className="text-[14px] font-medium text-foreground">
                Process and bundle breakdown
              </h3>
              <div className="mt-4 divide-y divide-white/[0.07]">
                {BREAKDOWN_ROWS.map((row) => (
                  <div
                    key={row.metric}
                    className="flex flex-col gap-1 py-3 first:pt-1 last:pb-0"
                  >
                    <div className="flex items-baseline justify-between gap-2">
                      <span className="text-[13px] text-foreground/90">
                        {row.metric}
                      </span>
                      <span className="tabular font-mono text-[11.5px] font-medium text-[#5eead4]">
                        {row.delta}
                      </span>
                    </div>
                    <div className="tabular flex items-baseline justify-between gap-2 font-mono text-[12px] text-muted-foreground">
                      <span>Wispr: {row.wispr}</span>
                      <span className="text-foreground/85">{row.fishpr}</span>
                    </div>
                  </div>
                ))}
              </div>
            </div>

            <p className="mt-6 border-t border-white/[0.07] pt-4 text-[12px] leading-[1.55] text-muted-foreground">
              Measured live on Apple M4 (16 GB unified memory, macOS 27.3) with{" "}
              <code className="font-mono text-foreground/80">du -sk</code>,{" "}
              <code className="font-mono text-foreground/80">footprint</code>{" "}
              (Activity Monitor physical memory), and{" "}
              <code className="font-mono text-foreground/80">ps -M</code> after
              15 s steady-state idle.
            </p>
          </div>
        </div>
      </div>
    </section>
  )
}
