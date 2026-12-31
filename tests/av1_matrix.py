"""Compare AV1 encoders using synthetic FFmpeg fixtures and references."""

import argparse
from dataclasses import dataclass
import hashlib
import itertools
import os
from pathlib import Path
import subprocess
import sys
import tempfile

FFMPEG = ["ffmpeg", "-nostdin", "-v", "error"]


@dataclass(frozen=True)
class Encoding:
    bits: int
    quality: int
    lookahead: bool
    delta: bool = False
    motion: str | None = None


def _source(root, size, encoding):
    bits, quality = encoding.bits, encoding.quality
    lookahead = encoding.lookahead
    delta, motion = encoding.delta, encoding.motion
    width, height = size
    path = root / f"{width}-{height}-{bits}-{quality}-{int(lookahead)}.ivf"
    fmt = "yuv420p" if bits == 8 else f"yuv420p{bits}le"
    count = 5 if delta else 20
    source = f"testsrc2=size={width}x{height},format={fmt}"
    speed = "6"
    if motion:
        # Rotate, zoom or pan a fixed image to isolate global motion.
        count, speed = 12, "3"
        path = root / f"{motion}.ivf"
        effect = {
            "rotate": "rotate=0.007*n:bilinear=1,crop=320:240",
            "zoom": "zoompan=z=1+on*0.01:d=1:s=320x240",
            "pan": "crop=320:240:2*n:0",
        }[motion]
        source = (
            r"testsrc2=size=352x256,select=eq(n\,0),"
            r"loop=loop=-1:size=1:start=0,"
            + effect
            + ",format=yuv420p"
        )
    return path, source, count, speed


def _encode(path, source, encoding, frames):
    count, speed = frames
    quality = encoding.quality
    lookahead, delta = encoding.lookahead, encoding.delta
    opts = ["-aom-params", "deltaq-mode=1:delta-lf-mode=1"] if delta else []
    subprocess.run(
        FFMPEG
        + [
            "-f",
            "lavfi",
            "-i",
            source,
            "-frames:v",
            str(count),
            "-c:v",
            "libaom-av1",
            "-crf",
            str(quality),
            "-g",
            "30",
        ]
        + opts
        + ([] if lookahead else ["-lag-in-frames", "0"])
        + ["-cpu-used", speed, str(path)],
        check=True,
    )


def check(root, size, encoding):
    path, source, count, speed = _source(root, size, encoding)
    _encode(path, source, encoding, (count, speed))
    suffix = ".exe" if os.name == "nt" else ""
    examples = Path("target/release/examples")
    raw = subprocess.check_output(
        FFMPEG + ["-i", str(path), "-vsync", "0", "-f", "rawvideo", "-"]
    )
    lines = subprocess.check_output(
        [examples / ("conform" + suffix), path], text=True
    ).split("\n")
    actual = [line.split()[0] for line in lines if line]
    size = len(raw) // count
    if len(actual) != count or size * count != len(raw):
        raise AssertionError(f"{path.name}: incomplete decode")
    # Native samples are compared, before any colour conversion.
    for frame in range(count):
        if (
            actual[frame]
            != hashlib.sha256(raw[frame * size :][:size]).hexdigest()[:16]
        ):
            raise AssertionError(f"{path.name}: frame {frame}")
    subprocess.run([examples / ("seek" + suffix), path], check=True)
    print(path.name, count, "frames and indexed seeks passed", flush=True)


def run_matrix(args, root):
    sizes = [(160, 120)]
    if args.full:
        sizes.extend([(320, 240), (640, 360)])
    if args.motion:
        for effect in ("rotate", "zoom", "pan"):
            check(root, (320, 240), Encoding(8, 32, True, motion=effect))
        sys.exit(0)
    modes = [True] if args.delta_lf else [False, True]
    for size, bits, quality, ahead in itertools.product(
        sizes, [8, 10, 12], [25, 45], modes
    ):
        check(root, size, Encoding(bits, quality, ahead, args.delta_lf))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument(
        "--full", action="store_true", help="Include 320x240 and 640x360"
    )
    group = parser.add_mutually_exclusive_group()
    group.add_argument(
        "--motion", action="store_true", help="Test rotation, zoom and pan"
    )
    group.add_argument(
        "--delta-lf",
        action="store_true",
        help="Test superblock loop-filter adjustments",
    )
    args = parser.parse_args()
    subprocess.run(
        [
            "cargo",
            "build",
            "--locked",
            "--release",
            "--example",
            "conform",
            "--example",
            "seek",
        ],
        check=True,
    )
    with tempfile.TemporaryDirectory() as directory:
        run_matrix(args, Path(directory))
