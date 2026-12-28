"""Replay original Windows encoder test signals from a local WaxFlow checkout.

Use codec/{wmapro,wmalossless}/testdata/corpus at 689f5a78b526cf996a783dae16ff93848e9cf969.
The test never downloads media. FFmpeg supplies decoded channels, independently
mixed here to match Bear Player's stereo speaker routing.
"""
import argparse
import array
import math
import os
from pathlib import Path
import subprocess
import sys

PRO = {
    # Reference and player both decode the low-rate base layer only.
    "pro-32000-2ch-16-32k": (2, 49152),
    "pro-44100-2ch-16-128k": (2, 65536),
    "pro-44100-2ch-16-128k-tonal": (2, 99488),
    "pro-44100-6ch-16-128k": (6, 65536),
    "pro-44100-6ch-16-128k-long": (6, 16384),
    "pro-48000-6ch-24-384k": (6, 65536),
    "pro-48000-8ch-16-128k": (8, 65536),
    "pro-96000-2ch-24-384k": (2, 131072),
}


LOSSLESS = {
    "ll-44100-2ch-16": (2, 16384),
    "ll-44100-2ch-16-dup": (2, 16384),
    "ll-44100-2ch-16-skip": (2, 15000),
    "ll-44100-2ch-24": (2, 16384),
    "ll-44100-2ch-24-pad": (2, 16384),
    "ll-48000-6ch-24": (6, 8192),
}


def stereo(samples, channels):
    for i in range(0, len(samples), channels):
        left, right = samples[i:i+2]
        if channels > 2:
            center, _, rear_l, rear_r = samples[i+2:i+6]
            left += (center + rear_l) / math.sqrt(2)
            right += (center + rear_r) / math.sqrt(2)
        if channels == 8:
            left += samples[i+6] / math.sqrt(2)
            right += samples[i+7] / math.sqrt(2)
        yield left
        yield right


def check(path, examples, channels, frames):
    suffix = ".exe" if os.name == "nt" else ""
    raw = subprocess.check_output([examples/("pcm"+suffix), path], timeout=60)
    out = array.array("f", raw)
    ref = array.array("f", subprocess.check_output(
        ["ffmpeg", "-nostdin", "-v", "error", "-i", path, "-f", "f32le", "-"], timeout=60))
    if sys.byteorder != "little":
        out.byteswap()
        ref.byteswap()
    if len(out) != frames*2 or len(ref) != frames*channels:
        raise ValueError(f"{path.name} expected {frames} frames, got {len(out)//2} and {len(ref)//channels}")
    if not all(map(math.isfinite, out)) or not all(map(math.isfinite, ref)) or not any(ref):
        raise ValueError(f"{path.name} invalid PCM")
    error = max(abs(a-b) for a, b in zip(out, stereo(ref, channels), strict=True))
    exact = path.stem in LOSSLESS and channels == 2
    if error > (0.0 if exact else 0.000002):
        raise ValueError(f"{path.name} peak error {error}")
    subprocess.run([examples/("seek"+suffix), path], check=True, timeout=60)
    scope = " (base layer only)" if path.stem == "pro-32000-2ch-16-32k" else ""
    print(f"{path.name}{scope} {frames} frames, peak error {error:.3g}, seek OK", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--examples", type=Path, default=Path(__file__).resolve().parents[1]/"target/release/examples")
    parser.add_argument("--lossless", action="store_true")
    args = parser.parse_args()
    for stem, (channels, frames) in (LOSSLESS if args.lossless else PRO).items():
        check(args.directory/(stem+".wma"), args.examples, channels, frames)
