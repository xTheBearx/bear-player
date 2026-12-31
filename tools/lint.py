"""Reject compiler warnings and Clippy diagnostics across Cargo targets."""

import argparse
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TOOLCHAIN = "1.101.0"
CLIPPY = "0.1.101"
INSTALL = f"rustup toolchain install {TOOLCHAIN} --profile minimal -c clippy"


def command():
    """Use the reviewed Clippy without switching the default compiler."""
    for prefix in (["rustup", "run", TOOLCHAIN], []):
        args = [*prefix, "cargo", "clippy"]
        try:
            version = subprocess.run(
                [*args, "--version"], cwd=ROOT, capture_output=True, text=True
            )
        except FileNotFoundError:
            continue
        banner = version.stdout.split()[:2]
        if version.returncode == 0 and banner == ["clippy", CLIPPY]:
            return args
    return None


def diagnostic(message):
    """Identify each warning by lint, path and source coordinates."""
    spans = [span for span in message["spans"] if span["is_primary"]]
    if not spans or not message.get("code"):
        raise ValueError(message["message"])
    span = spans[0]
    name = span["file_name"].replace("\\", "/")
    key = (name, message["code"]["code"])
    return key, span["line_start"], span["column_start"]


def warnings(lines, locations=None):
    """Count repeated lines separately but collapse repeated target output."""
    seen = set()
    for line in lines:
        record = json.loads(line)
        if record["reason"] != "compiler-message":
            continue
        message = record["message"]
        if message["level"] == "warning":
            key, row, col = diagnostic(message)
            seen.add((key, row, col))
            if locations is not None:
                locations.setdefault(key, set()).add(row)
        elif message["level"] == "error":
            print(message["rendered"], file=sys.stderr)
    return Counter(item[0] for item in seen)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--raw", action="store_true", help="Show all warnings")
    parser.parse_args(argv)
    args = command()
    if args is None:
        print(f"Clippy {CLIPPY} required. Run {INSTALL}", file=sys.stderr)
        return 2
    print(f"Checking with Clippy {CLIPPY}", flush=True)
    args.extend(["--locked", "--all-targets", "--message-format=json"])
    args.extend([
        "--",
        "--force-warn", "clippy::too_many_arguments",
        "--force-warn", "clippy::let_unit_value",
        "--force-warn", "clippy::manual_clamp",
    ])
    run = subprocess.run(args, cwd=ROOT, stdout=subprocess.PIPE)
    locations = {}
    current = warnings(run.stdout.splitlines(), locations)
    if run.returncode:
        return run.returncode
    for key, count in current.items():
        path, code = key
        rows = ", ".join(map(str, sorted(locations[key])))
        print(f"{path} lines {rows} {code} ({count} blocking)")
    print(f"{current.total()} diagnostics, {current.total()} blocking")
    return int(bool(current))


if __name__ == "__main__":
    sys.exit(main())
