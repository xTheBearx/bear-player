"""Compare seeded PCM vectors with exact, independently scaled sample pairs."""

import json
import os
import random
import statistics
import struct
import subprocess
import tempfile
import time
import wave
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REFERENCE = ROOT / "data" / "baselines" / "pcm.json"
LENGTHS = (1, 2, 31, 257, 2047, 2048, 2049, 65537)


def make_wave(path, frames, rng):
    """Exercise both rails and all stereo positions around packet boundaries."""
    pairs = [(-32768, 32767), (0, -1)]
    for _ in range(2, frames):
        pairs.append(tuple(rng.randrange(-32768, 32768) for _ in range(2)))
    samples = pairs[:frames]
    with wave.open(str(path), "wb") as output:
        output.setparams((2, 2, 44100, frames, "NONE", ""))
        output.writeframes(b"".join(struct.pack("<hh", *s) for s in samples))
    return b"".join(
        struct.pack("<ff", left / 32768, right / 32768)
        for left, right in samples
    )


def validate(expected, measured):
    for metric in ("cases", "frames"):
        if measured[metric] != expected[metric]:
            raise ValueError(f"Review changed reference count for {metric}")
    if measured["differences"] > expected["differences"]:
        raise ValueError("PCM samples differ from the reference")
    if measured["seconds"] > expected["max_seconds"]:
        raise ValueError("PCM comparison exceeded its time budget")


def compare(player, inputs, timeout):
    start = time.monotonic()
    differences = 0
    frames = 0
    for path, expected in inputs:
        actual = subprocess.check_output([player, path], timeout=timeout)
        differences += int(actual != expected)
        frames += len(actual) // 8
    return {
        "cases": len(inputs),
        "frames": frames,
        "differences": differences,
        "seconds": time.monotonic() - start,
    }


def main():
    expected = json.loads(REFERENCE.read_text(encoding="utf-8"))
    rng = random.Random(expected["seed"])
    player = ROOT / "target/release/examples" / (
        "pcm.exe" if os.name == "nt" else "pcm"
    )
    with tempfile.TemporaryDirectory() as temp:
        inputs = []
        for length in LENGTHS:
            path = Path(temp) / f"{length}.wav"
            inputs.append((path, make_wave(path, length, rng)))
        times = []
        for _ in range(3):
            measured = compare(player, inputs, expected["max_seconds"])
            print(json.dumps(measured))
            validate(expected, measured)
            times.append(measured["seconds"])
        print(f"Median time {statistics.median(times):.3f} s")


if __name__ == "__main__":
    main()
