"""Check the code map and enforce the reviewed Bear Design limits."""

import argparse
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

from code_map import ROOT, check

RUST_WIDTH = 100
LEVELS = {"required", "recommended", "advisory"}

def token_values(section):
    """Strip descriptive prose from each section of the upstream guide."""
    if isinstance(section.get("about"), str):
        del section["about"]
    return section


def check_tokens(design, snapshot=ROOT / "data/design/tokens.json"):
    """Fail if even a single live color, metric or timing has drifted."""
    source = (design / "tokens.json").read_text(encoding="utf-8")
    expected = json.loads(source, object_hook=token_values)
    if json.loads(snapshot.read_text(encoding="utf-8")) != expected:
        raise ValueError("Bundled tokens differ from Bear Design")


def source_report(design):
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
    run = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, check=False)
    if run.returncode not in (0, 1):
        raise RuntimeError("Bear Design did not complete")
    report = json.loads(run.stdout)
    if report.get("passed") is not (run.returncode == 0):
        raise RuntimeError("Inconsistent Bear Design exit status")
    if report.get("baseline_matches", 0):
        raise RuntimeError("Bear Design applied an unexpected baseline")
    return report


def within_rust_width(entry):
    return (
        entry["level"] == "recommended"
        and entry["rule"] == "line_length"
        and entry["path"].endswith(".rs")
        and 80 < entry["value"] <= RUST_WIDTH
    )


def player_report(report):
    """Apply the Rust width rule only after verifying the complete report."""
    entries = report["findings"]
    counts = report["counts"]
    actual = Counter(e["level"] for e in entries)
    if set(counts) != LEVELS or actual != Counter(counts):
        raise RuntimeError("Inconsistent Bear Design finding counts")
    if report["passed"] != (not entries):
        raise RuntimeError("Inconsistent Bear Design result")
    remaining = [e for e in entries if not within_rust_width(e)]
    accepted = len(entries) - len(remaining)
    return {
        **report,
        "rust_width": accepted,
        "findings": remaining,
        "counts": {**counts, "recommended": counts["recommended"] - accepted},
        "passed": not remaining,
    }


def summarize(report):
    print(f"Scanned {report['files']} files")
    print(f"Matched {report['baseline_matches']} reviewed measurements")
    print(f"Repeated lines {report['duplication']['percent']:.3f}%")
    if "rust_width" in report:
        print(f"Rust lines within {RUST_WIDTH} columns: {report['rust_width']}")
    for level, count in report["counts"].items():
        print(f"{level} {count}")
    for entry in report["findings"]:
        print(f"{entry['path']}:{entry['line']} {entry['message']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("design", type=Path, help="Bear Design checkout")
    parser.add_argument("--raw", action="store_true", help="Show all findings")
    parser.add_argument(
        "--upstream", action="store_true", help="Use 80 columns for Rust too"
    )
    args = parser.parse_args()
    try:
        check()
        check_tokens(args.design)
        report = source_report(args.design.resolve())
        adjusted = player_report(report)
        if not args.upstream:
            report = adjusted
    except (KeyError, TypeError, OSError, ValueError, RuntimeError) as exc:
        parser.error(str(exc))
    summarize(report)
    return int(not report["passed"])


if __name__ == "__main__":
    sys.exit(main())
