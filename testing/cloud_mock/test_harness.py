"""Runs the suite scripts with a stand-in for the platform runner, which behaves or misbehaves as told."""
from __future__ import annotations

import json
import os
import signal
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
TESTING = HERE.parent
sys.path[:0] = [str(HERE), str(TESTING / "gate"), str(TESTING / "bench")]

import report as reports  # noqa: E402
import run_bench  # noqa: E402

FAKE_RUNNER = '''
import argparse, json, os, sys, time, urllib.request
sys.path[:0] = [HERE, GATE]
import report as reports
import test_server
how = os.environ.get("FAKE", "")
parser = argparse.ArgumentParser()
parser.add_argument("suite")
for name in ("output", "scenarios", "cloud-url", "control-url", "iterations", "binary", "label", "profile"):
    parser.add_argument("--" + name)
for name in ("dictations", "window-cycles", "duration-secs"):
    parser.add_argument("--" + name, type=int)
a = parser.parse_args()
def save(**extra):
    report = {"platform": "linux", "suite": a.suite, "mode": "simulated", "environment": {}, **extra}
    open(a.output, "w").write(json.dumps(report))
def configure(**settings):
    urllib.request.urlopen(a.control_url + "/__control/configure", json.dumps(settings).encode()).close()
if how == "silent": sys.exit(0)
if how == "hang":
    save(complete=False, results=[{"id": "x", "status": "passed"}]); print("hanging", flush=True); time.sleep(60)
if a.suite == "bench":
    base = json.load(open(os.path.join(GATE, "baselines", "linux.json")))
    if a.binary: base["whole_app"]["idle_rss_mb"] = 80
    if how == "unmeasured": base["components"]["hud_render_us"] = None
    save(whole_app=base["whole_app"], components=base["components"])
elif a.suite == "soak":
    samples = []
    for n in range(1, a.dictations + 1):
        if how != "lazy" or n < 5:
            test_server.Client(a.cloud_url).dictate(b"\\0\\0" * 400)
            # macOS allows 256 open files, which 60 dictations would use up.
            while test_server.OPEN_CONNECTIONS: test_server.OPEN_CONNECTIONS.pop().close()
        if n % 5 == 0:
            samples.append({"dictations": n, "rss_mb": 50, "release_to_paste_ms": 300})
            save(complete=False, dictations=n, samples=samples)
        if how == "dies" and n == 60: os._exit(9)
    save(dictations=a.dictations, window_cycles=a.window_cycles, crashes=0, failed_dictations=0, samples=samples)
else:
    ids = {"replay": reports.scenario_ids(), "faults": reports.FAULT_FAMILIES, "ui": ["tabs"]}[a.suite]
    if a.suite == "replay" and how != "unarmed":
        configure(tripwire=True)
        if how == "leak": test_server.Client(a.cloud_url).open()
        configure(tripwire=False)
    save(results=[{"id": i, "status": "passed"} for i in ids if not (how == "drops" and i == "silence_handling")])
if how == "crash": sys.exit(3)
'''


class ScriptTest(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.runner = self.folder / "runner.py"
        self.runner.write_text(f"HERE = {str(HERE)!r}\nGATE = {str(TESTING / 'gate')!r}\n{FAKE_RUNNER}")

    def command(self, script: str, *options: str) -> list[str]:
        return [sys.executable, str(TESTING / script), "--platform", "linux", "--runner", str(self.runner),
                "--output", str(self.folder / "out.json"), *options]

    def run_script(self, script: str, *options: str, fake: str = "") -> tuple[int, dict, str]:
        done = subprocess.run(self.command(script, *options), env={**os.environ, "FAKE": fake},
                              capture_output=True, text=True, timeout=60)
        self.assertNotIn("Traceback", done.stderr)
        report = json.loads((self.folder / "out.json").read_text(encoding="utf-8"))
        self.assertEqual(report["verdict"]["passed"], done.returncode == 0)
        return done.returncode, report, done.stdout


class ResultSuites(ScriptTest):
    def test_good_runs_pass(self) -> None:
        for script in ("replay/run_replay.py", "replay/run_ui.py", "faults/run_faults.py"):
            with self.subTest(script):
                code, report, log = self.run_script(script)
                self.assertEqual(code, 0, log)
                self.assertIn("simulated", log)
                self.assertTrue(report["commit"])

    def test_bad_runs_fail_and_say_why(self) -> None:
        for fake, reason in (
            ("drops", "missing: silence_handling"),
            ("leak", "1 cloud requests while an on-device model was selected"),
            ("unarmed", "the tripwire was never armed"),
            ("crash", "the runner exited with code 3"),
            ("silent", "the runner wrote no readable report"),
        ):
            with self.subTest(fake):
                (self.folder / "out.json").write_text('{"left": "over"}')
                code, report, log = self.run_script("replay/run_replay.py", fake=fake)
                self.assertEqual(code, 1)
                self.assertIn(reason, log)
                self.assertNotIn("left", report)

    def test_a_missing_runner_fails(self) -> None:
        self.runner.unlink()
        code, _, log = self.run_script("faults/run_faults.py")
        self.assertEqual(code, 1)
        self.assertIn("does not exist", log)

    def test_a_hung_runner_is_stopped(self) -> None:
        start = time.monotonic()
        code, _, log = self.run_script("replay/run_replay.py", "--timeout-secs", "2", fake="hang")
        self.assertEqual(code, 1)
        self.assertIn("stopped after 2 s", log)
        self.assertLess(time.monotonic() - start, 15)

    @unittest.skipIf(os.name == "nt", "Windows has no SIGTERM")
    def test_cancelling_stops_the_runner(self) -> None:
        process = subprocess.Popen(self.command("replay/run_replay.py"), env={**os.environ, "FAKE": "hang"},
                                   stdout=subprocess.PIPE, text=True)
        self.addCleanup(process.stdout.close)
        while "hanging" not in process.stdout.readline():
            pass
        process.send_signal(signal.SIGTERM)
        self.assertEqual(process.wait(15), 130)
        # The pipe closes only once the runner, which inherited it, is gone too.
        process.stdout.read()


class Soak(ScriptTest):
    def test_smoke_passes_with_checkpoints(self) -> None:
        code, report, log = self.run_script("soak/run_soak.py", "--checkpoint-secs", "0.05")
        self.assertEqual(code, 0, log)
        self.assertEqual(report["metrics"]["rss_growth_mb_per_1000_dictations"], 0)
        self.assertEqual(report["cloud_mock"]["total_completed_sessions"], 120)
        checkpoint = json.loads((self.folder / "out.json.checkpoint.json").read_text())
        self.assertGreater(checkpoint["completed_speech_sessions"], 0)

    def test_a_runner_that_dies_leaves_its_samples(self) -> None:
        code, report, log = self.run_script("soak/run_soak.py", fake="dies")
        self.assertEqual(code, 1)
        self.assertEqual(len(report["samples"]), 12)
        self.assertIn("the run stopped before it finished", log)

    def test_dictations_that_never_reached_the_server_fail(self) -> None:
        code, _, log = self.run_script("soak/run_soak.py", fake="lazy")
        self.assertEqual(code, 1)
        self.assertIn("claims 120 dictations, but the server answered 4", log)


class Bench(ScriptTest):
    def test_comparison(self) -> None:
        code, report, log = self.run_script("bench/run_bench.py", "--compare-binary", sys.executable)
        self.assertEqual(code, 0, log)
        row = next(row for row in report["comparison"]["rows"] if row["metric"] == "idle_rss_mb")
        self.assertEqual((row["baseline"], row["current"], row["change_pct"]), (80, 60, -25.0))
        table = (self.folder / "out.md").read_text(encoding="utf-8")
        self.assertLess(table.index("## Whole app"), table.index("## Components"))
        self.assertIn("-25.0%", table)

    def test_an_unmeasured_metric_fails(self) -> None:
        code, _, log = self.run_script("bench/run_bench.py", fake="unmeasured")
        self.assertEqual(code, 1)
        self.assertIn("components.hud_render_us: not measured", log)

    def test_the_worktree_is_removed(self) -> None:
        with self.assertRaises(RuntimeError):
            with run_bench.Worktree("HEAD") as checkout:
                self.assertTrue((checkout / "crates/yap-core/Cargo.toml").exists())
                raise RuntimeError
        self.assertFalse(checkout.parent.exists())
        self.assertNotIn(str(checkout), run_bench.harness.git("worktree", "list"))


if __name__ == "__main__":
    unittest.main()
