"""The report format shared by the platform runners, the orchestrators and the release gate.

A runner writes one JSON object per suite to `--output`. Reports live in
`<results>/<platform>/<suite>.json`.

Every suite:
    platform      "macos" | "linux" | "windows"
    suite         "replay" | "bench" | "soak" | "faults" | "ui"
    mode          "live_native" | "headless_ci_native" | "simulated"  (see testing/README.md)
    environment   object describing the machine, such as os, cpu, display and audio
Optional extras, such as `ui_mode` and `audio_mode`, are kept and shown as they are.

replay, faults, ui:
    results       [{"id": ..., "status": "passed" | "failed" | "skipped", "mode": ..., "detail": ...,
                    "checks": [{"name": ..., "status": ..., "detail": ...}]}]
                  `mode` defaults to the report's. `detail` and `checks` are optional, but a check
                  that didn't pass fails its result. IDs come from scenarios.json for replay and
                  FAULT_FAMILIES for faults. More than one result may start with a fault family's
                  name, as in "network_outage.retry".
bench:
    whole_app, components    metrics named in thresholds.json. Latencies are objects with
                             median, p95 and p99; `null` means "couldn't measure" and fails the gate.
soak:
    dictations, window_cycles, crashes, failed_dictations    counts
    samples       [{"dictations": ..., "elapsed_s": ..., "rss_mb": ..., "release_to_paste_ms": ...}]
                  at least every 10 dictations, from one process that is never restarted.
    A runner should rewrite `--output` as it goes, with `"complete": false` until the last time, so
    that a long run that dies still leaves its samples behind.

`python3 testing/gate/report.py <file>` checks a file.
"""
from __future__ import annotations

import json
import math
import sys
from pathlib import Path
from statistics import median

PLATFORMS = ("macos", "linux", "windows")
SUITES = ("replay", "bench", "soak", "faults", "ui")
MODES = ("live_native", "headless_ci_native", "simulated")
STATUSES = ("passed", "failed", "skipped")
RESULT_SUITES = ("replay", "faults", "ui")
FAULT_FAMILIES = (
    "network_outage",
    "mic_disconnect",
    "permission_change",
    "model_failure",
    "clipboard_contention",
)
SCENARIOS = Path(__file__).resolve().parent.parent / "fixtures" / "scenarios.json"


def scenario_ids(path: Path = SCENARIOS) -> list[str]:
    ids = [scenario["id"] for scenario in json.loads(path.read_text(encoding="utf-8"))["scenarios"]]
    if not ids or len(set(ids)) != len(ids):
        raise ValueError(f"{path}: scenario IDs must be unique and not empty")
    return ids


def is_number(value: object) -> bool:
    """A finite number. JSON from Python can hold NaN, which compares false with every threshold."""
    return isinstance(value, (int, float)) and not isinstance(value, bool) and math.isfinite(value)


def metric(report: dict, section: str, name: str) -> object:
    """Looks up `a` or `a.median`. A bare `a` also accepts an object that has a median."""
    value: object = report.get(section)
    for key in name.split("."):
        value = value.get(key) if isinstance(value, dict) else None
    return value.get("median") if isinstance(value, dict) else value


def status_of(result: dict) -> str:
    """The result's status, or a worse one if any of its checks did worse."""
    statuses = [result.get("status")]
    statuses += [check.get("status") for check in result.get("checks") or []]
    if any(status not in ("passed", "skipped") for status in statuses):
        return "failed"
    return "skipped" if "skipped" in statuses else "passed"


def missing_ids(report: dict, suite: str) -> list[str]:
    """Required scenarios or fault families with no result."""
    found = [str(result.get("id")) for result in report.get("results") or []]
    if suite == "replay":
        return [wanted for wanted in scenario_ids() if wanted not in found]
    if suite == "faults":
        return [
            family
            for family in FAULT_FAMILIES
            if not any(name == family or name.startswith(family + ".") for name in found)
        ]
    return []


def problems(report: object, platform: str | None = None, suite: str | None = None) -> list[str]:
    """What makes a report unusable. Failing results are not problems; the gate counts those."""
    if not isinstance(report, dict):
        return ["the report is not a JSON object"]
    found = []
    if report.get("platform") not in PLATFORMS or report["platform"] != (platform or report["platform"]):
        found.append(f"platform is {report.get('platform')!r}, expected {platform or PLATFORMS}")
    if report.get("suite") not in SUITES or report["suite"] != (suite or report["suite"]):
        found.append(f"suite is {report.get('suite')!r}, expected {suite or SUITES}")
        return found
    if report.get("mode") not in MODES:
        found.append(f"mode is {report.get('mode')!r}, expected one of {MODES}")
    if report.get("complete") is False:
        found.append("the run stopped before it finished")
    if report.get("error"):
        found.append(f"error: {report['error']}")

    if report["suite"] in RESULT_SUITES:
        results = report.get("results")
        if not isinstance(results, list) or not results:
            return found + ["results is empty"]
        seen = set()
        for result in results:
            if not isinstance(result, dict) or not isinstance(result.get("id"), str):
                found.append(f"result without an id: {result!r}"[:200])
                continue
            if result["id"] in seen:
                found.append(f"{result['id']}: reported twice")
            seen.add(result["id"])
            checks = result.get("checks") or []
            if not isinstance(checks, list) or not all(isinstance(check, dict) for check in checks):
                found.append(f"{result['id']}: checks must be a list of objects")
                result["checks"] = []
            if result.get("status") not in STATUSES:
                found.append(f"{result['id']}: status is {result.get('status')!r}")
            if result.get("mode", report.get("mode")) not in MODES:
                found.append(f"{result['id']}: mode is {result.get('mode')!r}")
    elif report["suite"] == "bench":
        for section in ("whole_app", "components"):
            if not isinstance(report.get(section), dict) or not report[section]:
                found.append(f"{section} is empty")
    else:
        for name in ("dictations", "window_cycles", "crashes", "failed_dictations"):
            if not is_number(report.get(name)):
                found.append(f"{name} is {report.get(name)!r}, expected a number")
    return found


def soak_metrics(samples: object) -> dict:
    """Memory and latency trends over a soak, or `None` for each that can't be told.

    The first fifth of the dictations is warm-up: caches and pools fill once. The memory slope is the
    median over all pairs of samples (Theil-Sen), so a single spike doesn't move it.
    """
    points = sorted(
        (
            (sample["dictations"], sample["rss_mb"], sample.get("release_to_paste_ms"))
            for sample in (samples if isinstance(samples, list) else [])
            if isinstance(sample, dict)
            and is_number(sample.get("dictations"))
            and is_number(sample.get("rss_mb"))
        ),
        key=lambda point: point[0],
    )
    empty = {"rss_growth_mb_per_1000_dictations": None, "latency_drift_ms": None, "peak_rss_mb": None}
    if not points:
        return empty
    points = [point for point in points if point[0] >= points[-1][0] / 5]
    peak = max(point[1] for point in points)
    if len(points) < 8:
        return {**empty, "peak_rss_mb": peak}
    # At most 400 points, as the pairs grow with the square.
    step = -(-len(points) // 400)
    few = points[::step]
    slopes = [
        (b[1] - a[1]) / (b[0] - a[0]) for i, a in enumerate(few) for b in few[i + 1 :] if b[0] > a[0]
    ]
    latencies = [point[2] for point in points if is_number(point[2])]
    quarter = len(latencies) // 4
    return {
        "rss_growth_mb_per_1000_dictations": round(median(slopes) * 1000, 3) if slopes else None,
        "latency_drift_ms": round(median(latencies[-quarter:]) - median(latencies[:quarter]), 2)
        if quarter >= 2
        else None,
        "peak_rss_mb": peak,
    }


def load(path: Path) -> object:
    return json.loads(path.read_text(encoding="utf-8-sig"))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: report.py <file>")
    checked = load(Path(sys.argv[1]))
    wrong = problems(checked)
    if not wrong and checked["suite"] in RESULT_SUITES:
        wrong = [f"missing: {name}" for name in missing_ids(checked, checked["suite"])]
    print("\n".join(wrong) or "ok")
    sys.exit(1 if wrong else 0)
