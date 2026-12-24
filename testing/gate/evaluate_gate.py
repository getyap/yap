#!/usr/bin/env python3
"""Decides whether test results are good enough to release. Exits 0 only if every check passes.

    evaluate_gate.py --results-dir build/test-results
    evaluate_gate.py --results-dir r --require-platforms linux --require-suites replay,bench

Expects one report per required platform and suite at <results-dir>/<platform>/<suite>.json, as
described in report.py. A report, result or metric that isn't there is a failure, never a pass.

Metrics are compared with a baseline from the same machine if the bench report has one
(run_bench.py --compare-ref), and with baselines/<platform>.json otherwise.
"""
from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import report as reports  # noqa: E402


class Gate:
    def __init__(self, results: Path, thresholds: dict, baselines: Path, need_measured: bool) -> None:
        self.results = results
        self.thresholds = thresholds
        self.baselines = baselines
        self.need_measured = need_measured
        self.checks: list[dict] = []
        self.warnings: list[str] = []

    def check(self, platform: str, suite: str, name: str, ok: bool, value: object = None,
              limit: str = "", detail: str = "") -> None:
        self.checks.append(
            {"platform": platform, "suite": suite, "check": name, "passed": bool(ok),
             "value": value, "limit": limit, "detail": detail}
        )

    # Behavior

    def count(self, platform: str, suite: str, name: str, value: object, detail: str = "") -> None:
        """A count that must not exceed its limit in `behavior`."""
        limit = self.thresholds["behavior"][name]["max"]
        ok = reports.is_number(value) and value <= limit
        if value is None:
            detail = detail or "not measured"
        self.check(platform, suite, name, ok, value, f"≤ {limit}", detail if not ok else "")

    def results_of(self, platform: str, suite: str, report: dict) -> None:
        """replay, faults and ui."""
        results = report["results"]
        named = {"failed": [], "skipped": [], "passed": []}
        for result in results:
            named[reports.status_of(result)].append(str(result.get("id")))
        # A runner's own summary may count something that its results leave out.
        summary = report.get("summary") if isinstance(report.get("summary"), dict) else {}
        for status in ("failed", "skipped"):
            told = summary.get(status, 0)
            value = max(len(named[status]), told) if reports.is_number(told) else None
            name = {"ui": "ui_failed", "faults": "faults_failed"}.get(suite, "failed") if status == "failed" else status
            self.count(platform, suite, name, value, ", ".join(named[status]))
        if suite != "ui":
            missing = reports.missing_ids(report, suite)
            self.count(platform, suite, "missing_scenarios", len(missing), ", ".join(missing))
        if suite == "replay":
            self.count(
                platform, suite, "cloud_requests_during_local", report.get("cloud_requests_during_local"),
                "audio left the computer with an on-device model selected"
                if report.get("cloud_requests_during_local")
                else "the tripwire was never armed",
            )
        modes = [result.get("mode", report["mode"]) for result in results]
        simulated = [str(result.get("id")) for result, mode in zip(results, modes) if mode == "simulated"]
        self.check(
            platform, suite, "native_results", len(simulated) < len(results), len(results) - len(simulated), "≥ 1",
            "" if len(simulated) < len(results) else "everything was simulated, so the app itself wasn't tested",
        )
        if simulated:
            self.warnings.append(f"{platform} {suite}: simulated, not run natively: {', '.join(simulated)}")

    # Performance

    def metric(self, platform: str, suite: str, name: str, value: object, rule: dict,
               baseline: object, source: str) -> None:
        """Missing, above the ceiling, below the floor, or worse than the baseline."""
        most, least = rule["max"][platform], rule.get("min", {}).get(platform)
        unit = rule["unit"]
        reasons, limits = [], []
        if not reports.is_number(value):
            self.check(platform, suite, name, False, None, f"≤ {most:g} {unit}", f"not measured: {value!r}")
            return
        limits.append(f"≤ {most:g} {unit}")
        if value > most:
            reasons.append(f"{value:g} {unit} is over the limit of {most:g}")
        if least is not None and value < least:
            reasons.append(f"{value:g} {unit} is under the minimum of {least:g}, so the measurement is wrong")
        if not reports.is_number(baseline):
            reasons.append(f"no baseline in {source}")
        else:
            allowed = max(abs(baseline) * rule["max_regression_pct"] / 100, rule["noise"])
            limits.append(f"≤ {baseline + allowed:g} (baseline {baseline:g})")
            if value - baseline > allowed:
                change = f"{(value - baseline) / abs(baseline):+.0%}" if baseline else f"{value - baseline:+g} {unit}"
                reasons.append(
                    f"{change} against {baseline:g} {unit} in {source}; "
                    f"up to {rule['max_regression_pct']:g}% or {rule['noise']:g} {unit} is allowed"
                )
        self.check(platform, suite, name, not reasons, value, ", ".join(limits), "; ".join(reasons))

    def baseline(self, platform: str) -> dict:
        path = self.baselines / f"{platform}.json"
        try:
            baseline = reports.load(path)
        except (OSError, ValueError) as error:
            baseline = None
            self.check(platform, "bench", "baseline", False, None, "", f"{path}: {error}")
        if not isinstance(baseline, dict):
            return {}
        if baseline.get("status") != "measured" or not baseline.get("baseline_ref") or not baseline.get("measured_at"):
            message = f"{path.name} holds estimates, not measurements"
            self.warnings.append(f"{platform}: {message}, so comparisons with it are weak")
            if self.need_measured:
                self.check(platform, "bench", "baseline", False, baseline.get("status"), "measured", message)
        return baseline

    def bench(self, platform: str, report: dict, stored: dict) -> None:
        same_host = report.get("comparison") if isinstance(report.get("comparison"), dict) else {}
        for section in ("whole_app", "components"):
            for name, rule in self.thresholds[section].items():
                old = reports.metric(same_host.get("baseline") or {}, section, name)
                source = f"{same_host.get('baseline_ref')} on the same machine"
                if not reports.is_number(old):
                    # Builds from before the test hooks can't report everything.
                    old, source = reports.metric(stored, section, name), f"baselines/{platform}.json"
                self.metric(platform, "bench", f"{section}.{name}", reports.metric(report, section, name), rule, old, source)
        self.count(platform, "bench", "skipped", report.get("skipped", 0))

    def soak(self, platform: str, report: dict, stored: dict) -> None:
        self.count(platform, "soak", "soak_crashes", report["crashes"])
        self.count(platform, "soak", "soak_failed_dictations", report["failed_dictations"])
        self.count(platform, "soak", "skipped", report.get("skipped", 0))
        profile = report.get("profile")
        if profile not in self.thresholds["soak_minimums"]:
            self.check(platform, "soak", "profile", False, profile, "smoke or extended")
            return
        for name, least in self.thresholds["soak_minimums"][profile].items():
            if name != "rationale":
                self.check(platform, "soak", name, report[name] >= least, report[name], f"≥ {least}",
                           "" if report[name] >= least else f"too short for a {profile} soak")
        measured = reports.soak_metrics(report.get("samples"))
        old = (stored.get("soak") or {}).get(profile) or {}
        for name, rule in self.thresholds["soak"][profile].items():
            self.metric(platform, "soak", name, measured[name], rule, old.get(name), f"baselines/{platform}.json")

    # Everything

    def evaluate(self, platforms: list[str], suites: list[str]) -> bool:
        for platform in platforms:
            stored = self.baseline(platform) if {"bench", "soak"} & set(suites) else {}
            for suite in suites:
                path = self.results / platform / f"{suite}.json"
                try:
                    report = reports.load(path)
                except FileNotFoundError:
                    self.check(platform, suite, "report", False, None, "present", f"{path} is missing; the suite didn't run")
                    continue
                except (OSError, ValueError) as error:
                    self.check(platform, suite, "report", False, None, "readable", f"{path}: {error}")
                    continue
                problems = reports.problems(report, platform, suite)
                verdict = report.get("verdict") if isinstance(report, dict) else None
                if isinstance(verdict, dict) and verdict.get("passed") is not True:
                    problems += [f"run_{suite}.py failed it: {reason}" for reason in verdict.get("failures") or ["no reason given"]]
                self.check(platform, suite, "report", not problems, None, "complete", "; ".join(dict.fromkeys(problems)))
                try:
                    if suite in reports.RESULT_SUITES:
                        self.results_of(platform, suite, report)
                    else:
                        (self.bench if suite == "bench" else self.soak)(platform, report, stored)
                except (AttributeError, KeyError, TypeError) as error:
                    # Only a report that is already failing for its format can end up here.
                    self.check(platform, suite, "contents", False, None, "", f"couldn't be read: {error!r}")
        return bool(self.checks) and all(check["passed"] for check in self.checks)

    def failures(self) -> list[dict]:
        return [check for check in self.checks if not check["passed"]]

    def markdown(self, passed: bool) -> str:
        def cell(value: object) -> str:
            text = "" if value is None else f"{value:g}" if reports.is_number(value) else str(value)
            return text.replace("|", "\\|").replace("\n", " ")

        lines = [f"# Release gate: {'passed' if passed else 'FAILED'}", ""]
        failures = self.failures()
        lines.append(f"{len(self.checks) - len(failures)} of {len(self.checks)} checks passed.")
        if failures:
            lines += ["", "## Failures", "", "| Platform | Suite | Check | Value | Why |", "|---|---|---|---|---|"]
            lines += [
                f"| {f['platform']} | {f['suite']} | `{f['check']}` | {cell(f['value'])} | {cell(f['detail'] or 'needs ' + f['limit'])} |"
                for f in failures
            ]
        if self.warnings:
            lines += ["", "## Warnings", "", *(f"- {warning}" for warning in self.warnings)]
        for title, belongs in (
            ("Behavior", lambda c: c["suite"] not in ("bench", "soak")),
            ("Whole app", lambda c: c["suite"] in ("bench", "soak") and not c["check"].startswith("components.")),
            ("Components", lambda c: c["check"].startswith("components.")),
        ):
            rows = [check for check in self.checks if belongs(check)]
            if rows:
                lines += ["", f"## {title}", "", "| | Platform | Suite | Check | Value | Limit |", "|---|---|---|---|---|---|"]
                lines += [
                    f"| {'✅' if c['passed'] else '❌'} | {c['platform']} | {c['suite']} | `{c['check']}` | {cell(c['value'])} | {cell(c['limit'])} |"
                    for c in rows
                ]
        return "\n".join(lines) + "\n"


def names(allowed: tuple[str, ...]):
    def parse(text: str) -> list[str]:
        found = [name.strip() for name in text.split(",") if name.strip()]
        unknown = [name for name in found if name not in allowed]
        if unknown or not found:
            raise argparse.ArgumentTypeError(f"expected a comma-separated list of {', '.join(allowed)}")
        return found

    return parse


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--results-dir", type=Path, required=True)
    parser.add_argument("--require-platforms", type=names(reports.PLATFORMS), default=list(reports.PLATFORMS))
    parser.add_argument("--require-suites", type=names(reports.SUITES), default=list(reports.SUITES))
    parser.add_argument("--thresholds", type=Path, default=HERE / "thresholds.json")
    parser.add_argument("--baselines-dir", type=Path, default=HERE / "baselines")
    parser.add_argument("--require-measured-baselines", action="store_true", help="fail on estimated baselines")
    parser.add_argument("--output-md", type=Path)
    parser.add_argument("--output-json", type=Path)
    args = parser.parse_args()

    gate = Gate(args.results_dir, reports.load(args.thresholds), args.baselines_dir, args.require_measured_baselines)
    passed = gate.evaluate(args.require_platforms, args.require_suites)
    for path, text in (
        (args.output_md, gate.markdown(passed)),
        (args.output_json, json.dumps(
            {"passed": passed, "failures": gate.failures(), "warnings": gate.warnings, "checks": gate.checks},
            indent=2, ensure_ascii=False) + "\n"),
    ):
        if path:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
    # Windows consoles may not be UTF-8.
    sys.stdout.reconfigure(errors="replace")
    for warning in gate.warnings:
        print(f"warning: {warning}")
    for failure in gate.failures():
        print(f"FAIL {failure['platform']}/{failure['suite']} {failure['check']}: {failure['detail'] or 'needs ' + failure['limit']}")
    print(f"{'PASSED' if passed else 'FAILED'}: {len(gate.checks) - len(gate.failures())} of {len(gate.checks)} checks passed")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
