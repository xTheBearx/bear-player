"""Reject compiler warnings and Clippy diagnostics across Cargo targets."""

import hashlib
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REVIEW = ROOT / "data" / "baselines" / "clippy.json"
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
    """Identify a warning by the receiving source line and lint."""
    spans = [span for span in message["spans"] if span["is_primary"]]
    if not spans or not message.get("code"):
        raise ValueError(message["message"])
    span = spans[0]
    name = span["file_name"].replace("\\", "/")
    text = " ".join(row["text"].strip() for row in span["text"])
    anchor = hashlib.sha256(text.encode("utf-8")).hexdigest()
    key = (name, message["code"]["code"], anchor)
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


def compare(current, records):
    accepted = Counter()
    for path, code, anchor in records:
        if not code.startswith("clippy::"):
            raise ValueError("Compiler diagnostics cannot be baselined")
        accepted[(path, code, anchor)] += 1
    return current - accepted


def main():
    args = command()
    if args is None:
        print(f"Clippy {CLIPPY} required. Run {INSTALL}", file=sys.stderr)
        return 2
    print(f"Checking with Clippy {CLIPPY}", flush=True)
    args.extend(["--locked", "--all-targets", "--message-format=json"])
    if "--compare" not in sys.argv or "--raw" in sys.argv:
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
    if "--compare" not in sys.argv or "--raw" in sys.argv:
        extra = current
    else:
        extra = compare(current, json.loads(REVIEW.read_text(encoding="utf-8")))
    for key, count in extra.items():
        path, code, _ = key
        rows = ", ".join(map(str, sorted(locations[key])))
        print(f"{path} lines {rows} {code} ({count} blocking)")
    print(f"{current.total()} diagnostics, {extra.total()} blocking")
    return int(bool(extra))


if __name__ == "__main__":
    sys.exit(main())
