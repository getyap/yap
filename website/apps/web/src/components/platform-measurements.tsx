import { PlatformPanel } from "@/components/chart-panel"
import { PLATFORM_CHARTS, PLATFORM_ROWS } from "@/lib/benchmarks"
import { PLATFORMS, PLATFORM_ORDER } from "@/lib/release"

export function PlatformMeasurements() {
  return (
    <div className="mt-14">
      <h3 className="section-heading text-[22px] leading-[1.25] text-foreground sm:text-[26px]">
        Measured on all three.
      </h3>
      <p className="mt-2 max-w-2xl text-[15px] leading-[1.6] text-muted-foreground">
        A release ships only after 120 automated checks pass across macOS,
        Windows and Linux: replayed dictations, injected faults, native UI, soak
        tests and performance limits.
      </p>

      <div className="mt-6 grid grid-cols-1 gap-4 lg:grid-cols-2">
        {PLATFORM_CHARTS.map((chart) => (
          <PlatformPanel key={chart.title} chart={chart} />
        ))}
      </div>

      <div className="panel mt-4 overflow-hidden">
        <table className="w-full table-fixed border-collapse text-left">
          <caption className="sr-only">
            Yap v0.9.0 measurements on macOS, Windows and Linux
          </caption>
          <colgroup>
            <col className="w-[34%] sm:w-[37%]" />
            <col />
            <col />
            <col />
          </colgroup>
          <thead>
            <tr className="border-b border-border text-[13px] sm:text-[14px]">
              <td className="py-3.5 pl-4 sm:pl-6" />
              {PLATFORM_ORDER.map((id) => (
                <th
                  key={id}
                  scope="col"
                  className="py-3.5 pr-3 font-medium text-foreground sm:pr-6"
                >
                  {PLATFORMS[id].label}
                </th>
              ))}
            </tr>
          </thead>
          <tbody className="divide-y divide-border">
            {PLATFORM_ROWS.map((row) => (
              <tr key={row.label}>
                <th
                  scope="row"
                  className="py-3 pr-3 pl-4 text-[12.5px] leading-[1.45] font-normal text-muted-foreground sm:pl-6 sm:text-[14px]"
                >
                  {row.label}
                </th>
                {PLATFORM_ORDER.map((id) => (
                  <td
                    key={id}
                    className="tabular py-3 pr-3 text-[13px] text-foreground sm:pr-6 sm:text-[14.5px]"
                  >
                    {row.values[id]}
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <p className="footnote">
        v0.9.0 medians from CI machines, idle with no window open. Release to
        paste uses a local test server, so it leaves out network and speech
        recognition. Audio is AAC on macOS (about 10× smaller than WAV) and IMA
        ADPCM on Windows and Linux (4× smaller).
      </p>
    </div>
  )
}
