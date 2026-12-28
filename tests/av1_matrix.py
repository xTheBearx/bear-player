"""Optional AV1 encoder matrix. FFmpeg is used only for synthetic fixtures and expected pixels."""
import argparse
import array
import itertools
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def check(root, width, height, bits, quality, lookahead, delta=False):
    suffix = ".exe" if os.name == "nt" else ""
    examples = Path("target/release/examples")
    ff = ["ffmpeg", "-nostdin", "-v", "error"]
    path = root / f"{width}-{height}-{bits}-{quality}-{int(lookahead)}.ivf"
    fmt = "yuv420p" if bits == 8 else f"yuv420p{bits}le"
    count = 5 if delta else 20
    opts = ["-aom-params", "deltaq-mode=1:delta-lf-mode=1"] if delta else []
    subprocess.run(ff + ["-f", "lavfi", "-i", f"testsrc2=size={width}x{height},format={fmt}",
                         "-frames:v", str(count), "-c:v", "libaom-av1", "-crf", str(quality),
                         "-g", "30"] + opts + ([] if lookahead else ["-lag-in-frames", "0"])
                   + ["-cpu-used", "6", str(path)], check=True)
    raw = subprocess.check_output(ff + ["-i", str(path), "-vsync", "0", "-f", "rawvideo", "-"])
    if bits > 8:
        words = array.array("H", raw)
        if sys.byteorder != "little":
            words.byteswap()
        raw = bytes(v >> (bits - 8) for v in words)
    rgb = subprocess.check_output([examples / ("rgb" + suffix), path])
    plane = width * height
    if len(rgb) != plane * 3 * count or len(raw) != plane * 3 * count // 2:
        raise AssertionError(f"{path.name}: incomplete decode")
    # Match the player's limited-range BT.601 output including integer rounding.
    clip = bytes(max(0, min(255, i)) for i in range(-512, 768))
    for frame in range(count):
        base = frame * plane * 3 // 2
        expected = bytearray()
        for y in range(height):
            uv = base + plane + (y // 2) * (width // 2)
            for x in range(width):
                u = raw[uv + x // 2] - 128
                v = raw[uv + plane // 4 + x // 2] - 128
                luma = 298 * (raw[base + y * width + x] - 16) + 128
                expected.append(clip[512 + ((luma + 409 * v) >> 8)])
                expected.append(clip[512 + ((luma - 100 * u - 208 * v) >> 8)])
                expected.append(clip[512 + ((luma + 516 * u) >> 8)])
        actual = rgb[frame * plane * 3:(frame + 1) * plane * 3]
        if actual != expected:
            first = next(i for i, (a, b) in enumerate(zip(actual, expected)) if a != b)
            raise AssertionError(f"{path.name}: frame {frame}, RGB byte {first}")
    subprocess.run([examples / ("seek" + suffix), path], check=True)
    print(path.name, count, "frames and indexed seeks passed", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--full", action="store_true", help="Include 320x240 and 640x360")
    parser.add_argument("--delta-lf", action="store_true", help="Test superblock loop-filter adjustments")
    args = parser.parse_args()
    subprocess.run(["cargo", "build", "--locked", "--release", "--example", "rgb",
                    "--example", "seek"], check=True)
    sizes = [(160, 120)]
    if args.full:
        sizes.extend([(320, 240), (640, 360)])
    with tempfile.TemporaryDirectory() as directory:
        modes = [True] if args.delta_lf else [False, True]
        for size, bits, quality, ahead in itertools.product(sizes, [8, 10, 12], [25, 45], modes):
            check(Path(directory), *size, bits, quality, ahead, args.delta_lf)
