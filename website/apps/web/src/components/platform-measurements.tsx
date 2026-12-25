import { PLATFORMS, PLATFORM_ORDER, type Platform } from "@/lib/release"

/* From the bench.json files CI saved for commit bb7a339 (v0.9.0's test gate).
   Release to paste runs against a mock speech server that answers instantly. */
const ROWS: { label: string; values: Record<Platform, string> }[] = [
  {
    label: "Idle memory (RSS)",
    values: { macos: "68 MB", windows: "17 MB", linux: "43 MB" },
  },
  {
    label: "Idle CPU",
    values: { macos: "0%", windows: "0%", linux: "0%" },
  },
  {
    label: "Idle wakeups",
    values: { macos: "0/s", windows: "0/s", linux: "0/s" },
  },
  {
    label: "Threads",
    values: { macos: "5", windows: "10", linux: "4" },
  },
  {
    label: "Release to paste, Yap's share",
    values: { macos: "101 ms", windows: "38 ms", linux: "105 ms" },
  },
  {
    label: "10 s of saved audio",
    values: { macos: "35 KB", windows: "81 KB", linux: "81 KB" },
  },
]

export function PlatformMeasurements() {
  return (
    <div className="mt-14">
      <h3 className="section-heading text-[21px] leading-[1.25] text-foreground sm:text-[24px]">
        Measured on all three.
      </h3>
      <p className="mt-2 max-w-2xl text-[14.5px] leading-[1.6] text-muted-foreground">
        A release ships only after 120 automated checks pass across macOS,
        Windows and Linux: replayed dictations, injected faults, native UI, soak
        tests and performance limits.
      </p>

      <div className="mt-6 overflow-hidden rounded-[16px] border border-white/[0.09] bg-[#090b10]">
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
            <tr className="border-b border-white/[0.07] text-[13px] sm:text-[14px]">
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
          <tbody className="divide-y divide-white/[0.07]">
            {ROWS.map((row) => (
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

      <p className="mt-4 max-w-3xl text-[12.5px] leading-[1.55] text-muted-foreground">
        v0.9.0 medians from CI machines, idle with no window open. Release to
        paste uses a local test server, so it leaves out network and speech
        recognition. Audio is AAC on macOS (about 10× smaller than WAV) and IMA
        ADPCM on Windows and Linux (4× smaller).
      </p>
    </div>
  )
}
