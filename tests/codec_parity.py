"""Check byte-for-byte parity with a previous build across codec changes."""

import argparse
import hashlib
import json
import subprocess
import tempfile
from pathlib import Path

import compat

CASES = (
    "aac.aac", "aac-51.m4a", "aac-tns-is.m4a", "aac-main-like.mka",
    "h264-slices.mp4", "h264-baseline.mp4", "h264-interlaced.mp4",
    "h264-opengop.mkv", "h264-hi10.mkv", "h264-opus.mkv", "h264-51.mkv",
    "h264-default.ts", "h264-fragmented.mp4", "vp9-default.webm",
    "hevc-default.mkv", "hevc-main10.mkv",
    "ac3.ac3", "eac3.eac3", "opus.opus", "opus-51.opus", "opus-voip.opus",
    "opus-60ms.opus", "mpeg1.m1v", "mpeg2.m2v", "mpeg2-interlaced.mpg",
    "mpeg2-dvd.vob", "mpeg4-asp.mp4", "dts.dts", "dts-51.dts",
    "av1-aom.mkv", "av1-aom-444.mkv", "av1-aom-mono.mkv",
)


def variants(original):
    """Keep each encoder output fixed for both decoders."""
    yield original
    raw = original.read_bytes()
    if len(raw) < 128:
        raise ValueError(f"Unexpected short reference {original.name}")
    inputs = {
        "header": raw[:12],
        "truncated": raw[:len(raw) // 3 + 1],
        "damaged": raw[:64] + bytes(16) + raw[80:],
    }
    for label, data in inputs.items():
        path = original.with_name(f"{label}-{original.name}")
        path.write_bytes(data)
        yield path


def fingerprint(path):
    if not path.is_file():
        return None
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def decode(program, path):
    with tempfile.TemporaryDirectory() as folder:
        rgb = Path(folder) / "pixels"
        pcm = Path(folder) / "samples"
        answer = subprocess.run(
            [program, path, rgb, pcm], check=True, capture_output=True,
            timeout=120,
        )
        return json.loads(answer.stdout), fingerprint(rgb), fingerprint(pcm)


def compare(previous, current, case, root):
    path = root / case["name"]
    reason = compat.generate(case, path)
    if reason:
        raise RuntimeError(f"Cannot generate {path.name}: {reason}")
    count = 0
    for sample in variants(path):
        baseline = decode(previous, sample)
        if sample == path and baseline[0].get("error"):
            raise ValueError(f"Baseline rejected {sample.name}")
        if baseline != decode(current, sample):
            raise ValueError(f"Different output or refusal for {sample.name}")
        count += 1
    print(f"{path.name} · {count} identical results", flush=True)
    return count


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("--current", type=Path, default=compat.EXE)
    args = parser.parse_args()
    previous, current = args.previous.resolve(), args.current.resolve()
    if previous.samefile(current):
        parser.error("Provide separate previous and current survey binaries")
    cases = {case["name"]: case for case in compat.CASES}
    with tempfile.TemporaryDirectory() as folder:
        count = sum(
            compare(previous, current, cases[name], Path(folder))
            for name in CASES
        )
    print(f"{count} matching results across {len(CASES)} encodes")


if __name__ == "__main__":
    main()
