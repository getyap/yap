#!/usr/bin/env python3
"""Drives the real windows through the platform's accessibility API.

    run_ui.py [--platform linux] [--output report.json]
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "cloud_mock"))
import harness  # noqa: E402


def main() -> int:
    args = harness.arguments(__doc__).parse_args()
    return harness.run_result_suite(args, "ui", [], timeout=900)


if __name__ == "__main__":
    harness.main(main)
