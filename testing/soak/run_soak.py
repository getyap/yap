#!/usr/bin/env python3
"""Dictates and opens and closes the window many times, watching for crashes, leaks and slowdown.

    run_soak.py                                   smoke: 120 dictations, 20 window cycles
    run_soak.py --profile extended                3,000 dictations, 200 cycles, over 24 hours
    run_soak.py --profile extended --duration-secs 259200

Progress goes to <output>.checkpoint.json every --checkpoint-secs, so a run that is cut short still
shows how far it got and how memory was growing.
"""
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "cloud_mock"))
import harness  # noqa: E402

# dictations, window cycles, seconds. A duration of 0 means as fast as the app allows.
PROFILES = {"smoke": (120, 20, 0), "extended": (3_000, 200, 86_400)}


def main() -> int:
    parser = harness.arguments(__doc__)
    parser.add_argument("--profile", choices=PROFILES, default="smoke")
    parser.add_argument("--dictations", type=int)
    parser.add_argument("--window-cycles", type=int)
    parser.add_argument("--duration-secs", type=int)
    parser.add_argument("--checkpoint-secs", type=float, help="default: 30 for smoke, 300 for extended")
    args = parser.parse_args()
    dictations, cycles, duration = (
        default if given is None else given
        for given, default in zip(
            (args.dictations, args.window_cycles, args.duration_secs), PROFILES[args.profile]
        )
    )
    # 10 s for each dictation and cycle is several times what a slow CI machine needs.
    timeout = args.timeout_secs or max(duration, (dictations + cycles) * 10) + 600
    path = harness.output_path(args, "soak")
    checkpoint = path.with_name(path.name + ".checkpoint.json")
    checkpoint.unlink(missing_ok=True)
    harness.generate_fixtures.ensure()

    with harness.MockServer() as server:

        def save_checkpoint(elapsed: float) -> None:
            report = harness.read_report(path) or {}
            stats = server.state.stats()
            trends = harness.reports.soak_metrics(report.get("samples"))
            harness.write_json(checkpoint, {
                "saved_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
                "elapsed_s": round(elapsed),
                # Known even if the runner reports nothing until the end.
                "completed_speech_sessions": stats["total_completed_sessions"],
                "wanted_dictations": dictations,
                "trends": trends,
                "report_so_far": report,
            })
            print(f"[{elapsed:.0f} s] {stats['total_completed_sessions']} of {dictations} dictations, "
                  f"growth per 1,000: {trends['rss_growth_mb_per_1000_dictations']} MB", flush=True)

        options = ["--profile", args.profile, "--dictations", str(dictations),
                   "--window-cycles", str(cycles), "--duration-secs", str(duration),
                   "--cloud-url", server.base_url]
        report = harness.run_runner(
            args, "soak", options, path, timeout, save_checkpoint,
            args.checkpoint_secs or (30 if args.profile == "smoke" else 300),
        )
        served = server.state.stats()["total_completed_sessions"]

    report["profile"] = args.profile
    report["requested"] = {"dictations": dictations, "window_cycles": cycles, "duration_secs": duration}
    report["cloud_mock"] = {"total_completed_sessions": served}
    report["metrics"] = harness.reports.soak_metrics(report.get("samples"))

    failures = []
    for name, wanted in (("dictations", dictations), ("window_cycles", cycles)):
        done = report.get(name)
        if harness.reports.is_number(done) and done < wanted:
            failures.append(f"{name}: {done} of {wanted}")
    if harness.reports.is_number(report.get("dictations")) and served < report["dictations"]:
        failures.append(f"the runner claims {report['dictations']} dictations, but the server answered {served}")
    for name in ("crashes", "failed_dictations"):
        if report.get(name):
            failures.append(f"{name}: {report[name]}")
    for name, value in report["metrics"].items():
        print(f"  {name}: {value}")
        if value is None:
            failures.append(f"{name}: not enough samples to tell")
    return harness.finish(path, report, failures)


if __name__ == "__main__":
    harness.main(main)
