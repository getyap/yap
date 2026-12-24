"""Writes results in the format of testing/gate/report.py."""
from __future__ import annotations

import json
import os
import platform
import sys
import time
import traceback
from datetime import datetime, timezone
from pathlib import Path

from session import Desktop


def environment(desktop: Desktop) -> dict:
    cpu = next((line.split(":", 1)[1].strip() for line in open("/proc/cpuinfo")
                if line.startswith("model name")), platform.machine())
    release = {}
    for line in Path("/etc/os-release").read_text().splitlines():
        name, _, value = line.partition("=")
        release[name] = value.strip('"')
    return {
        "os": release.get("PRETTY_NAME", "Linux"),
        "kernel": platform.release(),
        "cpu": cpu,
        "cores": os.cpu_count(),
        "ci": bool(os.environ.get("CI")),
        **desktop.describe,
    }


def new_report(suite: str, desktop: Desktop) -> dict:
    return {
        "platform": "linux",
        "suite": suite,
        "mode": desktop.report_mode,
        **{name: desktop.describe[name] for name in ("ui_mode", "audio_mode", "display_backend")},
        "environment": environment(desktop),
        "started_at": datetime.now(timezone.utc).isoformat(timespec="seconds"),
    }


class Result:
    """Collects the checks of one result. An exception fails it, and the suite goes on."""

    def __init__(self, suite: "Suite", name: str, mode: str | None) -> None:
        self.suite = suite
        self.entry = {"id": name, "status": "passed", "mode": mode or suite.report["mode"], "checks": []}
        self.details: list[str] = []
        self.started = time.monotonic()

    def _add(self, name: str, status: str, detail: str | None = None) -> None:
        check = {"name": name, "status": status}
        if detail:
            check["detail"] = detail
        self.entry["checks"].append(check)

    def equal(self, name: str, actual, expected) -> bool:
        same = actual == expected
        self._add(name, "passed" if same else "failed",
                  None if same else f"expected {expected!r}, got {actual!r}")
        return same

    def true(self, name: str, value, detail: str | None = None) -> bool:
        self._add(name, "passed" if value else "failed", detail if detail or value else "not so")
        return bool(value)

    def skip(self, name: str, why: str) -> None:
        self._add(name, "skipped", why)

    def note(self, text: str) -> None:
        self.details.append(text)

    def info(self, **values) -> None:
        self.entry.setdefault("info", {}).update(values)

    def simulated(self, why: str) -> None:
        self.entry["mode"] = "simulated"
        self.note(why)

    def __enter__(self) -> "Result":
        return self

    def __exit__(self, kind, error, trace) -> bool:
        if kind and issubclass(kind, Exception):
            where = traceback.extract_tb(trace)[-1]
            self._add("no error", "failed", f"{kind.__name__}: {error} ({Path(where.filename).name}:{where.lineno})")
        statuses = [check["status"] for check in self.entry["checks"]]
        for status in ("failed", "skipped"):
            if status in statuses:
                self.entry["status"] = status
                break
        if not statuses:
            self.entry["status"] = "failed"
            self.note("checked nothing")
        self.entry["duration_ms"] = round((time.monotonic() - self.started) * 1000)
        if self.details:
            self.entry["detail"] = "; ".join(self.details)
        self.suite.report["results"].append(self.entry)
        print(f"  {self.entry['status']:7} {self.entry['id']} ({self.entry['duration_ms']} ms)", file=sys.stderr)
        for check in self.entry["checks"]:
            if check["status"] != "passed":
                print(f"          {check['status']}: {check['name']}: {check.get('detail')}", file=sys.stderr)
        return kind is None or issubclass(kind, Exception)


class Suite:
    def __init__(self, name: str, desktop: Desktop) -> None:
        self.report = new_report(name, desktop) | {"results": []}
        self.started = time.monotonic()
        print(f"linux {name}: {self.report['ui_mode']}", file=sys.stderr)

    def __enter__(self) -> "Suite":
        return self

    def __exit__(self, kind, error, _trace) -> bool:
        self.report["duration_s"] = round(time.monotonic() - self.started, 1)
        if kind and issubclass(kind, Exception):
            self.report["error"] = f"{kind.__name__}: {error}"
            traceback.print_exc()
        return kind is None or issubclass(kind, Exception)

    def result(self, name: str, mode: str | None = None) -> Result:
        return Result(self, name, mode)


def write(report: dict, output: Path | None) -> None:
    text = json.dumps(report, indent=2, ensure_ascii=False) + "\n"
    if output is None:
        print(text)
        return
    output.parent.mkdir(parents=True, exist_ok=True)
    partial = output.with_name(f".{output.name}.part")
    partial.write_text(text, encoding="utf-8")
    partial.replace(output)


def finish(report: dict, output: Path | None) -> int:
    """Writes the report. 0 only if there are results and all of them passed."""
    write(report, output)
    results = report.get("results")
    passed = not report.get("error") and results and all(r["status"] == "passed" for r in results)
    return 0 if passed else 1
