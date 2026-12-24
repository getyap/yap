"""What the suite scripts share: fixtures, a mock server, one run of the platform's runner, a report.

A suite never passes by accident. If the runner is missing, crashes, hangs or writes an unusable
report, the report on disk says so and the script exits 1.
"""
from __future__ import annotations

import argparse
import json
import os
import platform
import signal
import subprocess
import sys
import time
import traceback
from pathlib import Path
from typing import Callable

TESTING = Path(__file__).resolve().parent.parent
ROOT = TESTING.parent
sys.path[:0] = [str(TESTING / folder) for folder in ("cloud_mock", "fixtures", "gate")]

import generate_fixtures  # noqa: E402
import report as reports  # noqa: E402
from server import MockServer  # noqa: E402

RESULTS = ROOT / "build" / "test-results"
PLATFORM = {"Darwin": "macos", "Windows": "windows"}.get(platform.system(), "linux")


def arguments(description: str) -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=description, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--platform", choices=reports.PLATFORMS, default=PLATFORM)
    parser.add_argument("--output", type=Path, help="default: build/test-results/<platform>/<suite>.json")
    parser.add_argument("--timeout-secs", type=float, help="stop the runner after this long")
    parser.add_argument("--runner", type=Path, help="default: testing/runners/<platform>_runner.py")
    return parser


def output_path(args: argparse.Namespace, suite: str) -> Path:
    return (args.output or RESULTS / args.platform / f"{suite}.json").resolve()


def git(*args: str) -> str:
    done = subprocess.run(["git", *args], cwd=ROOT, capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else ""


def write_json(path: Path, value: object) -> None:
    """Replaces the file in one step, so nobody reads half a report."""
    path.parent.mkdir(parents=True, exist_ok=True)
    partial = path.with_name(path.name + ".part")
    partial.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    partial.replace(path)


def read_report(path: Path) -> dict | None:
    """The runner's report, or `None` while it is missing or half written."""
    try:
        report = reports.load(path)
    except (OSError, ValueError):
        return None
    return report if isinstance(report, dict) else None


def stop(process: subprocess.Popen) -> None:
    """Stops the runner and the apps it started."""
    if process.poll() is not None:
        return
    if os.name == "nt":
        subprocess.run(["taskkill", "/T", "/F", "/PID", str(process.pid)], capture_output=True)
    else:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(10)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
    process.wait(10)


def run_runner(
    args: argparse.Namespace,
    suite: str,
    options: list[str],
    raw: Path,
    timeout: float,
    on_tick: Callable[[float], None] | None = None,
    tick_seconds: float = 30,
) -> dict:
    """Runs one suite of the platform's runner and returns its report.

    A failure of the runner itself becomes `error` in the report.
    """
    runner = args.runner or TESTING / "runners" / f"{args.platform}_runner.py"
    raw.parent.mkdir(parents=True, exist_ok=True)
    raw.unlink(missing_ok=True)  # Never mistake an old report for this run's.
    started = time.monotonic()
    error = None
    if not runner.exists():
        error = f"{runner} does not exist"
    else:
        command = [sys.executable, str(runner), suite, *options, "--output", str(raw)]
        print("+", subprocess.list2cmdline(command), flush=True)
        process = subprocess.Popen(command, cwd=ROOT, start_new_session=os.name != "nt")
        try:
            next_tick = started + tick_seconds
            while True:
                left = started + timeout - time.monotonic()
                if left <= 0:
                    error = f"the runner was stopped after {timeout:.0f} s"
                    break
                try:
                    code = process.wait(max(0.01, min(left, next_tick - time.monotonic())))
                except subprocess.TimeoutExpired:
                    if time.monotonic() >= next_tick:
                        next_tick += tick_seconds
                        if on_tick:
                            on_tick(time.monotonic() - started)
                    continue
                if code:
                    error = f"the runner exited with code {code}"
                break
        finally:
            stop(process)

    report = read_report(raw)
    if report is None:
        report = {"mode": None}
        error = error or "the runner wrote no readable report"
    if error and not report.get("error"):
        report["error"] = error
    report.setdefault("platform", args.platform)
    report.setdefault("suite", suite)
    report["elapsed_s"] = round(time.monotonic() - started, 1)
    report["commit"] = git("rev-parse", "HEAD")
    report["uncommitted_changes"] = bool(git("status", "--porcelain"))
    return report


def urls(server: MockServer) -> list[str]:
    return ["--cloud-url", server.base_url, "--control-url", server.base_url]


def print_results(report: dict) -> None:
    """One line per result, with what each failing check said."""
    results = [result for result in report.get("results") or [] if isinstance(result, dict)]
    width = max([len(str(result.get("id"))) for result in results] + [8])
    for result in results:
        mode = result.get("mode", report.get("mode"))
        detail = str(result.get("detail") or "")
        print(f"  {reports.status_of(result):8} {str(result.get('id')):{width}}  {str(mode):19} {detail}".rstrip())
        for check in result.get("checks") or []:
            if check.get("status") != "passed":
                print(f"           - {check.get('name')}: {check.get('status')}: {check.get('detail', '')}")


def finish(path: Path, report: dict, failures: list[str]) -> int:
    """Writes the report, prints the verdict and returns the exit code."""
    failures = reports.problems(report, suite=report.get("suite")) + failures
    report["verdict"] = {"passed": not failures, "failures": failures}
    write_json(path, report)
    print(f"\n{'PASSED' if not failures else 'FAILED'}: {report.get('platform')} {report.get('suite')}")
    for failure in failures:
        print(f"  - {failure}")
    print(f"  {path}", flush=True)
    return 1 if failures else 0


def result_failures(report: dict, suite: str) -> list[str]:
    """Missing, failed and skipped results. All of them fail the suite."""
    failures = [f"missing: {name}" for name in reports.missing_ids(report, suite)]
    for result in report.get("results") or []:
        status = reports.status_of(result) if isinstance(result, dict) else "failed"
        if status != "passed":
            failures.append(f"{status}: {result.get('id') if isinstance(result, dict) else result}")
    return failures


def run_result_suite(args: argparse.Namespace, suite: str, options: list[str], timeout: float) -> int:
    """replay, faults and ui: run the suite, then require every result to be there and to pass."""
    generate_fixtures.ensure()
    path = output_path(args, suite)
    with MockServer() as server:
        report = run_runner(
            args, suite, [*options, *urls(server)], path, args.timeout_secs or timeout
        )
        stats = server.state.stats()
    report["cloud_mock"] = {key: stats[key] for key in ("total_speech_requests", "tripwire", "protocol_errors")}
    failures = result_failures(report, suite)
    if suite == "replay":
        # The server's own count, not the runner's.
        tripwire = stats["tripwire"]
        report["cloud_requests_during_local"] = tripwire["violations"] if tripwire["armed"] else None
        if not tripwire["armed"]:
            failures.append(
                "the tripwire was never armed, so nothing shows that on-device mode stayed off the "
                'network; post {"tripwire": true} to /__control/configure'
            )
        elif tripwire["violations"]:
            failures.append(f"{tripwire['violations']} cloud requests while an on-device model was selected")
    print_results(report)
    return finish(path, report, failures)


def main(run: Callable[[], int]) -> None:
    def interrupt(*_: object) -> None:
        raise KeyboardInterrupt

    # CI cancels jobs with SIGTERM. Unwind instead, so the runner stops and worktrees are removed.
    signal.signal(signal.SIGTERM, interrupt)
    try:
        sys.exit(run())
    except KeyboardInterrupt:
        sys.exit(130)
    except Exception:
        traceback.print_exc()
        sys.exit(1)
