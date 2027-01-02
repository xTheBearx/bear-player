"""Compare software and hardware decode with native pixel readback."""

import argparse
import json
import os
import platform
from pathlib import Path
from statistics import median

import graphics
from graphics_report import complete, rate


def probe(tool):
    status, out, _ = graphics.run([tool], 120)
    if status != 0:
        raise ValueError(f"Device query failed ({status})")
    devices = json.loads(out)["devices"]
    if not isinstance(devices, list):
        raise ValueError("Invalid device list")
    return devices


def validate(row, device):
    if "error" in row:
        raise ValueError(row["error"])
    if row.get("differing") != 0 or row.get("largest_difference") != 0:
        raise ValueError("Native pictures did not match the processor")
    if not complete(row):
        raise ValueError("Missing or partial hardware decoding")
    if row.get("timed_device") != device:
        raise ValueError("Unexpected decoder device or outdated example")
    if not rate(row, "card_ms") or not rate(row, "processor_ms"):
        raise ValueError("Missing timing data")


def compare(path, args, device):
    """Discard one warm-up and reject a failed run before reporting rates."""
    runs = []
    for _ in range(args.repeat + 1):
        row = graphics.decode(path, args.card, args.tool)
        try:
            validate(row, device)
        except ValueError as exc:
            raise ValueError(f"{path.name} failed validation ({exc})") from exc
        runs.append(row)
    first = runs.pop(0)
    pictures = first["pictures"]
    if any(r["pictures"] != pictures for r in runs):
        raise ValueError("Picture count changed between runs")
    return {
        "file": path.name,
        "device": device,
        "timed_pictures": pictures - 1,
        "runs": runs,
        "median_gpu_fps": median(rate(r, "card_ms") for r in runs),
        "median_cpu_fps": median(rate(r, "processor_ms") for r in runs),
    }


def measure(args):
    devices = probe(args.tool)
    result = {"system": platform.system(), "devices": devices, "videos": []}
    if args.card > len(devices):
        result["error"] = "Requested hardware decoder unavailable"
        return 2, result
    device = devices[args.card - 1]
    for path in args.files:
        result["videos"].append(compare(path, args, device))
    return 0, result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    target = Path(os.environ.get("CARGO_TARGET_DIR", graphics.ROOT / "target"))
    example = target / "release/examples" / graphics.TOOL.name
    parser.add_argument("--tool", type=Path, default=example)
    parser.add_argument("--card", type=int, default=1)
    parser.add_argument("--repeat", type=int, default=5)
    parser.add_argument("files", nargs="+", type=Path)
    args = parser.parse_args()
    if args.card < 1 or args.repeat < 1:
        parser.error("--card and --repeat must be positive")
    args.files = [p.resolve() for p in args.files]
    args.tool = args.tool.resolve()
    if not all(p.is_file() for p in [args.tool, *args.files]):
        parser.error("Missing hardware example or input file")
    try:
        status, result = measure(args)
    except (ValueError, TypeError, KeyError) as exc:
        status, result = 1, {"error": str(exc)}
    print(json.dumps(result, indent=2))
    return status


if __name__ == "__main__":
    raise SystemExit(main())
