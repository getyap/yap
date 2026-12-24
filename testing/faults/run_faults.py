#!/usr/bin/env python3
"""Injects each fault family into the real app and checks that it recovers.

    run_faults.py [--platform linux] [--output report.json]
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "cloud_mock"))
import harness  # noqa: E402


def main() -> int:
    args = harness.arguments(__doc__).parse_args()
    return harness.run_result_suite(args, "faults", [], timeout=900)


if __name__ == "__main__":
    harness.main(main)
