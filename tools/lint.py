"""Reject compiler warnings and new Clippy diagnostics across Cargo targets."""

import hashlib
import json
import subprocess
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REVIEW = ROOT / "quality" / "clippy.json"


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
    args = ["cargo", "clippy", "--locked", "--all-targets"]
    args.append("--message-format=json")
    run = subprocess.run(args, cwd=ROOT, stdout=subprocess.PIPE)
    locations = {}
    current = warnings(run.stdout.splitlines(), locations)
    if run.returncode:
        return run.returncode
    extra = compare(current, json.loads(REVIEW.read_text(encoding="utf-8")))
    for key, count in extra.items():
        path, code, _ = key
        rows = ", ".join(map(str, sorted(locations[key])))
        print(f"{path} lines {rows} {code} ({count} new)")
    print(f"{current.total()} diagnostics, {extra.total()} new")
    return int(bool(extra))


if __name__ == "__main__":
    sys.exit(main())
