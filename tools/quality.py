"""Check the code map and enforce the reviewed Bear Design limits."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

from code_map import ROOT, check

REVIEW = ROOT / "data" / "baselines" / "bear.json"


def check_tokens(design, snapshot=ROOT / "data/design/tokens.json"):
    """Fail if even a single live color, metric or timing has drifted."""
    expected = json.loads((design / "tokens.json").read_text(encoding="utf-8"))
    expected.pop("about", None)
    if json.loads(snapshot.read_text(encoding="utf-8")) != expected:
        raise ValueError("Bundled tokens differ from Bear Design")


def source_report(design, baseline=REVIEW):
    """Run the external checker and preserve failures and incomplete scans."""
    cmd = [
        sys.executable,
        str(design / "tools" / "check_standard.py"),
        ".",
        "--parsers",
        "--fail-on",
        "advisory",
        "--json",
    ]
    if baseline:
        cmd.extend(["--baseline", str(baseline)])
    run = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, check=False)
    if run.returncode not in (0, 1):
        raise RuntimeError("Bear Design did not complete")
    report = json.loads(run.stdout)
    if report.get("passed") is not (run.returncode == 0):
        raise RuntimeError("Inconsistent Bear Design exit status")
    return report


def summarize(report):
    print(f"Scanned {report['files']} files")
    print(f"Matched {report['baseline_matches']} reviewed measurements")
    print(f"Repeated lines {report['duplication']['percent']:.3f}%")
    for level, count in report["counts"].items():
        print(f"{level} {count}")
    for entry in report["findings"]:
        print(f"{entry['path']}:{entry['line']} {entry['message']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("design", type=Path, help="Bear Design checkout")
    parser.add_argument("--raw", action="store_true", help="Ignore baseline")
    parser.add_argument(
        "--compare", action="store_true", help="Compare to historical findings"
    )
    args = parser.parse_args()
    try:
        check()
        check_tokens(args.design)
        baseline = REVIEW if args.compare and not args.raw else None
        report = source_report(args.design.resolve(), baseline)
    except (OSError, ValueError, RuntimeError) as exc:
        parser.error(str(exc))
    summarize(report)
    return int(not report["passed"])


if __name__ == "__main__":
    sys.exit(main())
