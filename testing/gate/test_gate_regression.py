"""Proves that the gate catches regressions: each test breaks one thing in a passing set of reports.

Runs evaluate_gate.py as CI does and checks its exit code and what it says is wrong.
"""
from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import report as reports  # noqa: E402

THRESHOLDS = reports.load(HERE / "thresholds.json")


def passing(platform: str, suite: str) -> dict:
    """A report whose numbers equal the platform's committed baseline."""
    report = {"platform": platform, "suite": suite, "mode": "headless_ci_native", "environment": {"os": "test"}}
    if suite == "bench":
        baseline = reports.load(HERE / "baselines" / f"{platform}.json")
        report.update({section: copy.deepcopy(baseline[section]) for section in ("whole_app", "components")})
    elif suite == "soak":
        report.update(
            profile="smoke", dictations=120, window_cycles=20, crashes=0, failed_dictations=0,
            samples=[{"dictations": n, "elapsed_s": n, "rss_mb": 50 + n % 3 / 10, "release_to_paste_ms": 300 + n % 7}
                     for n in range(5, 121, 5)],
        )
    else:
        ids = {"replay": reports.scenario_ids(), "faults": reports.FAULT_FAMILIES, "ui": ["navigates", "searches"]}
        report["results"] = [{"id": name, "status": "passed"} for name in ids[suite]]
        if suite == "replay":
            report["cloud_requests_during_local"] = 0
    return report


class GateTest(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.reports = {(p, s): passing(p, s) for p in reports.PLATFORMS for s in reports.SUITES}

    def run_gate(self, *options: str) -> tuple[int, dict, str]:
        results = self.folder / "results"
        for (platform, suite), report in self.reports.items():
            path = results / platform / f"{suite}.json"
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(report if isinstance(report, str) else json.dumps(report), encoding="utf-8")
        done = subprocess.run(
            [sys.executable, str(HERE / "evaluate_gate.py"), "--results-dir", str(results),
             "--output-json", str(self.folder / "gate.json"), "--output-md", str(self.folder / "gate.md"), *options],
            capture_output=True, text=True,
        )
        self.assertIn(done.returncode, (0, 1), done.stderr)
        self.assertEqual(done.stderr, "")
        outcome = json.loads((self.folder / "gate.json").read_text(encoding="utf-8"))
        self.assertEqual(outcome["passed"], done.returncode == 0)
        return done.returncode, outcome, done.stdout

    def assert_blocked_by(self, platform: str, suite: str, *checks: str, options: tuple = (), says: str = "") -> None:
        """The gate fails for exactly these reasons, and names them in the log and the summary."""
        code, outcome, log = self.run_gate(*options)
        self.assertEqual(code, 1, "the gate let it through")
        self.assertEqual({(f["platform"], f["suite"], f["check"]) for f in outcome["failures"]},
                         {(platform, suite, check) for check in checks})
        summary = (self.folder / "gate.md").read_text(encoding="utf-8")
        for check in checks:
            self.assertIn(f"FAIL {platform}/{suite} {check}: ", log)
            self.assertIn(f"`{check}`", summary)
        self.assertIn(says, log)

    def bench(self, platform: str, section: str = "whole_app") -> dict:
        return self.reports[platform, "bench"][section]


class Passes(GateTest):
    def test_clean_reports_pass(self) -> None:
        code, outcome, log = self.run_gate()
        self.assertEqual((code, outcome["failures"]), (0, []), log)
        # Three platforms, with every threshold looked at on each.
        metrics = {c["check"] for c in outcome["checks"] if c["platform"] == "windows" and c["suite"] == "bench"}
        for section in ("whole_app", "components"):
            self.assertLessEqual({f"{section}.{name}" for name in THRESHOLDS[section]}, metrics)

    def test_small_changes_within_noise_pass(self) -> None:
        self.bench("linux")["release_to_paste_ms"]["median"] += 30
        self.bench("linux")["idle_threads"] += 1
        self.bench("macos")["leak_growth_mb_per_100_cycles"] = -1.5
        self.assertEqual(self.run_gate()[0], 0)

    def test_one_platform_can_be_checked_alone(self) -> None:
        self.reports = {key: report for key, report in self.reports.items() if key[0] == "linux"}
        self.assertEqual(self.run_gate("--require-platforms", "linux")[0], 0)
        self.assertEqual(self.run_gate()[0], 1)


class Performance(GateTest):
    def test_release_to_paste(self) -> None:
        for percentile, worse in (("median", 600), ("p95", 1_100), ("p99", 2_200)):
            with self.subTest(percentile):
                self.setUp()
                self.bench("macos")["release_to_paste_ms"][percentile] = worse
                self.assert_blocked_by("macos", "bench", f"whole_app.release_to_paste_ms.{percentile}")

    def test_idle_memory(self) -> None:
        self.bench("linux")["idle_rss_mb"] *= 1.25
        self.assert_blocked_by("linux", "bench", "whole_app.idle_rss_mb", says="+25% against")

    def test_leak(self) -> None:
        self.bench("macos")["leak_growth_mb_per_100_cycles"] = 17
        self.assert_blocked_by("macos", "bench", "whole_app.leak_growth_mb_per_100_cycles")

    def test_soak_leak(self) -> None:
        # What the URLCache leak did: about 0.17 MB for each dictation.
        for sample in self.reports["macos", "soak"]["samples"]:
            sample["rss_mb"] += sample["dictations"] * 0.17
        self.assert_blocked_by("macos", "soak", "rss_growth_mb_per_1000_dictations")

    def test_soak_slowdown(self) -> None:
        for sample in self.reports["windows", "soak"]["samples"]:
            sample["release_to_paste_ms"] += sample["dictations"] * 2
        self.assert_blocked_by("windows", "soak", "latency_drift_ms")

    def test_a_single_memory_spike_is_not_a_leak(self) -> None:
        self.reports["macos", "soak"]["samples"][-1]["rss_mb"] += 40
        self.assertEqual(self.run_gate()[0], 0)

    def test_hud_redrawn_at_60_hz_while_idle(self) -> None:
        self.bench("linux").update(idle_cpu_pct=17.6, idle_wakeups_per_sec=61)
        self.assert_blocked_by("linux", "bench", "whole_app.idle_cpu_pct", "whole_app.idle_wakeups_per_sec")

    def test_recordings_saved_uncompressed(self) -> None:
        for platform in reports.PLATFORMS:
            with self.subTest(platform):
                self.setUp()
                self.bench(platform)["recording_storage_bytes_per_10s"] = 320_044
                self.assert_blocked_by(platform, "bench", "whole_app.recording_storage_bytes_per_10s")

    def test_recordings_cut_short(self) -> None:
        self.bench("linux")["recording_storage_bytes_per_10s"] = 9_000
        self.assert_blocked_by("linux", "bench", "whole_app.recording_storage_bytes_per_10s", says="under the minimum")

    def test_every_metric_is_enforced(self) -> None:
        """Each one, on each platform, both when it regresses and when it isn't measured."""
        for section in ("whole_app", "components"):
            for name, rule in THRESHOLDS[section].items():
                self.assertTrue(rule["rationale"])
                for broken in ("regressed", "null", "absent"):
                    with self.subTest(metric=name, broken=broken):
                        self.setUp()
                        *path, last = name.split(".")
                        for platform in reports.PLATFORMS:
                            holder = self.bench(platform, section)
                            for key in path:
                                holder = holder[key]
                            if broken == "absent":
                                del holder[last]
                            else:
                                # Below the ceiling where there is room, so only the baseline catches it.
                                allowed = max(holder[last] * rule["max_regression_pct"] / 100, rule["noise"])
                                holder[last] = None if broken == "null" else holder[last] + allowed * 1.05
                        code, outcome, _ = self.run_gate()
                        self.assertEqual(code, 1)
                        self.assertEqual({(f["platform"], f["check"]) for f in outcome["failures"]},
                                         {(platform, f"{section}.{name}") for platform in reports.PLATFORMS})

    def test_not_a_number_is_not_a_pass(self) -> None:
        self.bench("linux")["idle_rss_mb"] = float("nan")
        self.assert_blocked_by("linux", "bench", "whole_app.idle_rss_mb", says="not measured")

    def test_components(self) -> None:
        self.bench("windows", "components")["fuzzy_search_1500_ms"] = 14
        self.bench("windows", "components")["history_list_ms"] = 90
        self.assert_blocked_by("windows", "bench", "components.fuzzy_search_1500_ms", "components.history_list_ms")

    def test_a_baseline_from_the_same_machine_comes_first(self) -> None:
        report = self.reports["linux", "bench"]
        report["comparison"] = {"baseline_ref": "main", "baseline": copy.deepcopy(
            {section: report[section] for section in ("whole_app", "components")})}
        report["comparison"]["baseline"]["whole_app"]["cold_startup_ms"]["median"] = 400
        self.assert_blocked_by("linux", "bench", "whole_app.cold_startup_ms.median", says="in main on the same machine")
        # An old build that couldn't measure something doesn't excuse this one.
        report["comparison"]["baseline"]["whole_app"]["cold_startup_ms"] = None
        report["whole_app"]["cold_startup_ms"]["median"] = 1_300
        self.assert_blocked_by("linux", "bench", "whole_app.cold_startup_ms.median", says="in baselines/linux.json")

    def test_estimated_baselines_can_be_refused(self) -> None:
        folder = self.folder / "baselines"
        folder.mkdir()
        for platform in reports.PLATFORMS:
            baseline = reports.load(HERE / "baselines" / f"{platform}.json")
            baseline.update(status="measured", baseline_ref="abc", measured_at="2026-12-25")
            if platform == "macos":
                baseline["status"] = "provisional"
            (folder / f"{platform}.json").write_text(json.dumps(baseline))
        options = ("--baselines-dir", str(folder))
        self.assertEqual(self.run_gate(*options)[0], 0)
        self.assert_blocked_by("macos", "bench", "baseline", options=(*options, "--require-measured-baselines"))


class MissingRuns(GateTest):
    def test_missing_platform(self) -> None:
        for platform in reports.PLATFORMS:
            with self.subTest(platform):
                self.setUp()
                self.reports = {key: report for key, report in self.reports.items() if key[0] != platform}
                code, outcome, log = self.run_gate()
                self.assertEqual(code, 1)
                self.assertEqual({(f["platform"], f["suite"]) for f in outcome["failures"]},
                                 {(platform, suite) for suite in reports.SUITES})
                self.assertIn("the suite didn't run", log)

    def test_missing_suite(self) -> None:
        for suite in reports.SUITES:
            with self.subTest(suite):
                self.setUp()
                del self.reports["linux", suite]
                self.assert_blocked_by("linux", suite, "report", says="is missing")

    def test_unreadable_or_empty_report(self) -> None:
        for content in ("", "{", "[]", "null", "{}"):
            with self.subTest(content):
                self.setUp()
                self.reports["windows", "ui"] = content
                code, outcome, _ = self.run_gate()
                self.assertEqual(code, 1)
                self.assertIn("report", {f["check"] for f in outcome["failures"]})

    def test_empty_suite(self) -> None:
        for suite in reports.RESULT_SUITES:
            with self.subTest(suite):
                self.setUp()
                self.reports["linux", suite]["results"] = []
                code, _, log = self.run_gate()
                self.assertEqual(code, 1)
                self.assertIn(f"FAIL linux/{suite} report: results is empty", log)

    def test_report_from_another_platform(self) -> None:
        self.reports["windows", "replay"] = self.reports["linux", "replay"]
        self.assert_blocked_by("windows", "replay", "report", says="expected windows")

    def test_missing_scenario(self) -> None:
        self.reports["macos", "replay"]["results"].pop()
        self.assert_blocked_by("macos", "replay", "missing_scenarios", says="restart_persistence")

    def test_missing_fault_family(self) -> None:
        results = self.reports["linux", "faults"]["results"]
        results[0]["id"] = "network_outage.retry"
        self.assertEqual(self.run_gate()[0], 0, "a family may be split into several results")
        del results[1]
        self.assert_blocked_by("linux", "faults", "missing_scenarios", says="mic_disconnect")

    def test_unfinished_or_failed_run(self) -> None:
        for broken in ({"complete": False}, {"error": "the runner exited with code 3"},
                       {"verdict": {"passed": False, "failures": ["the server answered 3"]}}):
            with self.subTest(broken):
                self.setUp()
                self.reports["linux", "soak"].update(broken)
                self.assert_blocked_by("linux", "soak", "report")

    def test_soak_too_short(self) -> None:
        self.reports["linux", "soak"].update(dictations=12, window_cycles=2)
        self.assert_blocked_by("linux", "soak", "dictations", "window_cycles", says="too short")

    def test_soak_without_samples(self) -> None:
        self.reports["linux", "soak"]["samples"] = []
        self.assert_blocked_by("linux", "soak", "rss_growth_mb_per_1000_dictations", "latency_drift_ms")


class Behavior(GateTest):
    def test_skipped(self) -> None:
        for suite in reports.RESULT_SUITES:
            with self.subTest(suite):
                self.setUp()
                self.reports["windows", suite]["results"][0]["status"] = "skipped"
                self.assert_blocked_by("windows", suite, "skipped")

    def test_skipped_only_in_the_summary(self) -> None:
        self.reports["linux", "ui"]["summary"] = {"skipped": 2}
        self.assert_blocked_by("linux", "ui", "skipped")

    def test_failures(self) -> None:
        for suite, check in (("replay", "failed"), ("ui", "ui_failed"), ("faults", "faults_failed")):
            with self.subTest(suite):
                self.setUp()
                self.reports["linux", suite]["results"][0]["status"] = "failed"
                self.assert_blocked_by("linux", suite, check)

    def test_a_failed_check_inside_a_passed_result(self) -> None:
        self.reports["linux", "replay"]["results"][3]["checks"] = [{"name": "clipboard_after", "status": "failed"}]
        self.assert_blocked_by("linux", "replay", "failed", says="clipboard_preservation")

    def test_privacy_leak(self) -> None:
        self.reports["windows", "replay"]["cloud_requests_during_local"] = 1
        self.assert_blocked_by("windows", "replay", "cloud_requests_during_local", says="audio left the computer")

    def test_privacy_not_proven(self) -> None:
        self.reports["windows", "replay"]["cloud_requests_during_local"] = None
        self.assert_blocked_by("windows", "replay", "cloud_requests_during_local")

    def test_soak_crash(self) -> None:
        self.reports["macos", "soak"].update(crashes=1, failed_dictations=2)
        self.assert_blocked_by("macos", "soak", "soak_crashes", "soak_failed_dictations")

    def test_everything_simulated(self) -> None:
        results = self.reports["windows", "replay"]["results"]
        results[0]["mode"] = "simulated"
        code, outcome, _ = self.run_gate()
        self.assertEqual(code, 0)
        self.assertTrue(any("simulated" in warning for warning in outcome["warnings"]))
        for result in results:
            result["mode"] = "simulated"
        self.assert_blocked_by("windows", "replay", "native_results")


class SoakMetrics(unittest.TestCase):
    def test_slope(self) -> None:
        samples = [{"dictations": n, "rss_mb": 40 + (20 if n < 100 else 0) + n * 0.003} for n in range(0, 3_000, 10)]
        metrics = reports.soak_metrics(samples)
        self.assertAlmostEqual(metrics["rss_growth_mb_per_1000_dictations"], 3, places=2)
        self.assertIsNone(metrics["latency_drift_ms"])
        for bad in (None, [], [{}], samples[:5], "text"):
            self.assertIsNone(reports.soak_metrics(bad)["rss_growth_mb_per_1000_dictations"])


if __name__ == "__main__":
    unittest.main()
