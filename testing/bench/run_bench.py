#!/usr/bin/env python3
"""Measures the app, optionally against an older version on the same machine.

    run_bench.py                                    this checkout
    run_bench.py --compare-ref main                 build main in a temporary worktree and compare
    run_bench.py --compare-binary old/yap           compare with a binary you already have
    run_bench.py --write-baseline                   also save the result as testing/gate/baselines

The older version is measured first, then this one, with the same runner, fixtures and server.
Whole-app and component results are kept apart: a faster component doesn't make a faster app.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "cloud_mock"))
import harness  # noqa: E402

SECTIONS = {"whole_app": "Whole app", "components": "Components"}
THRESHOLDS = harness.TESTING / "gate" / "thresholds.json"
BASELINES = harness.TESTING / "gate" / "baselines"
# How to build each platform, and where the binary ends up.
BUILDS = {
    "linux": (["cargo", "build", "--release", "--locked", "--manifest-path", "linux/Cargo.toml"],
              "linux/target/release/yap"),
    "windows": (["cargo", "build", "--release", "--locked", "--manifest-path", "windows/Cargo.toml"],
                "windows/target/release/yap.exe"),
    "macos": (["bash", "scripts/build-app.sh"], "dist/Yap.app/Contents/MacOS/yap"),
}


class Worktree:
    """A checkout of `ref` in a temporary folder, removed on exit along with everything built in it."""

    def __init__(self, ref: str) -> None:
        self.ref = ref

    def __enter__(self) -> Path:
        commit = harness.git("rev-parse", "--verify", f"{self.ref}^{{commit}}")
        if not commit:
            raise SystemExit(f"{self.ref} is not a commit here; in CI, check out with fetch-depth: 0")
        self.commit = commit
        self.folder = Path(tempfile.mkdtemp(prefix="yap-baseline-"))
        try:
            subprocess.run(["git", "worktree", "add", "--quiet", "--detach", str(self.folder / "yap"), commit],
                           cwd=harness.ROOT, check=True)
        except BaseException:
            self.__exit__()
            raise
        return self.folder / "yap"

    def __exit__(self, *_: object) -> None:
        subprocess.run(["git", "worktree", "remove", "--force", str(self.folder / "yap")],
                       cwd=harness.ROOT, capture_output=True)
        shutil.rmtree(self.folder, ignore_errors=True)


def build(platform: str, checkout: Path) -> Path:
    command, binary = BUILDS[platform]
    env = dict(os.environ)
    if platform == "linux" and "QMAKE" not in env and Path("/usr/bin/qmake6").exists():
        env["QMAKE"] = "/usr/bin/qmake6"
    # Otherwise it could overwrite the build it is being compared with.
    env.pop("CARGO_TARGET_DIR", None)
    print("+", subprocess.list2cmdline(command), f"(in {checkout})", flush=True)
    subprocess.run(command, cwd=checkout, env=env, check=True)
    return checkout / binary


def measure(args, label: str, binary: Path | None, output: Path) -> dict:
    options = ["--iterations", str(args.iterations), "--label", label]
    if binary:
        options += ["--binary", str(binary.resolve())]
    with harness.MockServer() as server:
        return harness.run_runner(
            args, "bench", [*options, "--cloud-url", server.base_url], output, args.timeout_secs or 1_800
        )


def metric_rows(report: dict, baseline: dict | None) -> list[dict]:
    rules = json.loads(THRESHOLDS.read_text(encoding="utf-8"))
    rows = []
    for section in SECTIONS:
        for name, rule in rules[section].items():
            now = harness.reports.metric(report, section, name)
            old = harness.reports.metric(baseline or {}, section, name)
            both = harness.reports.is_number(now) and harness.reports.is_number(old)
            rows.append({
                "section": section, "metric": name, "unit": rule["unit"], "baseline": old, "current": now,
                "change_pct": round((now - old) / abs(old) * 100, 1) if both and old else None,
            })
    return rows


def markdown(rows: list[dict], old_label: str | None, label: str) -> str:
    def cell(value: object) -> str:
        return f"{value:,.4g}" if harness.reports.is_number(value) and value < 1_000 else (
            f"{value:,.0f}" if harness.reports.is_number(value) else "not measured")

    lines = []
    for section, title in SECTIONS.items():
        head = ["Metric", *([old_label] if old_label else []), label, *(["Change"] if old_label else [])]
        lines += [f"## {title}", "", f"| {' | '.join(head)} |", "|" + "---|" * len(head)]
        for row in rows:
            if row["section"] != section:
                continue
            cells = [f"{row['metric']} ({row['unit']})", cell(row["current"])]
            if old_label:
                cells.insert(1, cell(row["baseline"]))
                cells.append("" if row["change_pct"] is None else f"{row['change_pct']:+.1f}%")
            lines.append(f"| {' | '.join(cells)} |")
        lines.append("")
    return "\n".join(lines)


def write_baseline(platform: str, report: dict) -> Path:
    path = BASELINES / f"{platform}.json"
    old = json.loads(path.read_text(encoding="utf-8"))
    dirty = " with uncommitted changes" if report["uncommitted_changes"] else ""
    harness.write_json(path, {
        "platform": platform, "status": "measured", "baseline_ref": report["commit"] + dirty,
        "measured_at": time.strftime("%Y-%m-%d"), "environment": report.get("environment"),
        "mode": report.get("mode"),
        **{section: report[section] for section in SECTIONS},
        # Soaks are measured by run_soak.py, so theirs stay as they are.
        "soak": old.get("soak"),
    })
    return path


def main() -> int:
    parser = harness.arguments(__doc__)
    parser.add_argument("--iterations", type=int, default=20)
    parser.add_argument("--binary", type=Path, help="measure this build instead of the checkout's")
    older = parser.add_mutually_exclusive_group()
    older.add_argument("--compare-ref", metavar="REF")
    older.add_argument("--compare-binary", type=Path, metavar="PATH")
    parser.add_argument("--write-baseline", action="store_true")
    args = parser.parse_args()
    path = harness.output_path(args, "bench")
    harness.generate_fixtures.ensure()

    old = old_label = old_commit = None
    old_path = path.with_name("bench.baseline.json")
    if args.compare_ref:
        old_label = args.compare_ref
        worktree = Worktree(args.compare_ref)
        with worktree as checkout:
            old_commit = worktree.commit
            old = measure(args, old_label, build(args.platform, checkout), old_path)
    elif args.compare_binary:
        old_label = args.compare_binary.name
        old = measure(args, old_label, args.compare_binary, old_path)

    report = measure(args, "HEAD", args.binary, path)
    rows = metric_rows(report, old)
    failures = [f"{row['section']}.{row['metric']}: not measured" for row in rows
                if not harness.reports.is_number(row["current"])]
    if old:
        report["comparison"] = {
            "baseline_ref": old_label, "baseline_commit": old_commit, "baseline_error": old.get("error"),
            "baseline": {section: old.get(section) for section in SECTIONS}, "rows": rows,
        }
        if old.get("error"):
            failures.append(f"{old_label} couldn't be measured: {old['error']}")
    table = markdown(rows, old_label, "HEAD" if not args.binary else args.binary.name)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.with_suffix(".md").write_text(table, encoding="utf-8")
    print(table)
    code = harness.finish(path, report, failures)
    if args.write_baseline:
        if code:
            print("The baseline was not changed, because this run failed.")
        else:
            print(f"Saved {write_baseline(args.platform, report)}")
    return code


if __name__ == "__main__":
    harness.main(main)
