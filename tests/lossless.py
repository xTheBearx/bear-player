#!/usr/bin/env python3
"""Compare lossless video formats sample by sample with FFmpeg.

Usage: python3 tests/lossless.py [WORD...]
"""

import pathlib, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOL = ROOT / "target/release/examples/conform"
CASES = {}


def case(name, geometry, *options, plain=None):
    """`plain` is the format without transparency in planes."""
    size, pixels = geometry
    CASES[name] = (size, pixels, options, plain or pixels)


V1 = ["yuv420p", "yuv422p", "yuv444p", "yuv440p", "yuv411p", "yuv410p", "gray"]
V3 = [
    *V1,
    "yuv420p9",
    "yuv422p10",
    "yuv444p10",
    "yuv420p12",
    "yuv444p14",
    "yuv420p16",
    "yuv422p16",
    "gray10",
    "gray16",
    "gbrp9",
    "gbrp10",
    "gbrp12",
    "gbrp14",
    "gbrp16",
]
for p in V1:
    for coder in ["0", "1", "2"]:
        case(
            f"ffv1-0-{p}-{coder}.avi",
            ("174x98", p),
            "-c:v",
            "ffv1",
            "-level",
            "0",
            "-coder",
            coder,
        )
for p in ["yuv420p", "yuv422p10", "gbrp10", "gray16"]:
    case(
        f"ffv1-1-{p}.mkv",
        ("173x99", p),
        "-c:v",
        "ffv1",
        "-level",
        "1",
        "-coder",
        "1",
    )
for p in V3:
    case(
        f"ffv1-3-{p}.mkv",
        ("355x291", p),
        "-c:v",
        "ffv1",
        "-level",
        "3",
        "-slices",
        "4",
        "-g",
        "5",
    )
for p, plain in [
    ("yuva420p", "yuv420p"),
    ("yuva444p10", "yuv444p10"),
    ("bgra", "gbrp"),
    ("gbrap10", "gbrp10"),
    ("bgr0", "gbrp"),
    ("gbrap16", "gbrp16"),
]:
    case(
        f"ffv1-3-{p}.mkv",
        ("355x291", p),
        "-c:v",
        "ffv1",
        "-level",
        "3",
        "-slices",
        "9",
        plain=plain,
    )
case(
    "ffv1-context.mkv",
    ("640x360", "yuv422p"),
    "-c:v",
    "ffv1",
    "-level",
    "3",
    "-context",
    "1",
    "-slicecrc",
    "0",
    "-slices",
    "16",
)
case(
    "ffv1-golomb.mkv",
    ("640x360", "yuv420p"),
    "-c:v",
    "ffv1",
    "-level",
    "3",
    "-coder",
    "0",
    "-slices",
    "12",
)
case(
    "ffv1-golomb-rgb.mkv",
    ("355x291", "bgr0"),
    "-c:v",
    "ffv1",
    "-level",
    "3",
    "-coder",
    "0",
    plain="gbrp",
)
case("ffv1.mov", ("640x360", "yuv420p"), "-c:v", "ffv1", "-level", "3")
case("ffv1.avi", ("640x360", "yuv420p"), "-c:v", "ffv1", "-level", "3")
for guess in ["left", "plane", "median"]:
    for tall in ["176x144", "176x320"]:
        case(
            f"huff-{guess}-{tall}-yuv422p.avi",
            (tall, "yuv422p"),
            "-c:v",
            "huffyuv",
            "-pred",
            guess,
        )
        case(
            f"ffvh-{guess}-{tall}-yuv420p.avi",
            (tall, "yuv420p"),
            "-c:v",
            "ffvhuff",
            "-pred",
            guess,
        )
        case(
            f"ffvh-{guess}-{tall}-yuv422p.mkv",
            (tall, "yuv422p"),
            "-c:v",
            "ffvhuff",
            "-pred",
            guess,
            "-context",
            "1",
        )
        case(
            f"ffvh-{guess}-{tall}-fields.avi",
            (tall, "yuv420p"),
            "-c:v",
            "ffvhuff",
            "-pred",
            guess,
            "-flags",
            "+ildct",
        )
        case(
            f"ffvh-{guess}-{tall}-yuv444p10.mkv",
            (tall, "yuv444p10"),
            "-c:v",
            "ffvhuff",
            "-pred",
            guess,
        )
        if guess != "median":
            case(
                f"huff-{guess}-{tall}-bgr24.avi",
                (tall, "rgb24"),
                "-c:v",
                "huffyuv",
                "-pred",
                guess,
                plain="gbrp",
            )
            case(
                f"huff-{guess}-{tall}-bgra.avi",
                (tall, "bgra"),
                "-c:v",
                "huffyuv",
                "-pred",
                guess,
                plain="gbrp",
            )
for p in [
    "yuv444p",
    "yuv440p",
    "yuv411p",
    "yuv410p",
    "gray",
    "gbrp",
    "yuv420p9",
    "yuv420p12",
    "yuv422p14",
    "yuv420p16",
    "gray16",
    "gbrp10",
    "gbrp14",
]:
    case(f"ffvh-{p}.avi", ("176x144", p), "-c:v", "ffvhuff", "-pred", "median")
for p, plain in [
    ("yuva420p", "yuv420p"),
    ("yuva444p16", "yuv444p16"),
    ("gbrap", "gbrp"),
]:
    case(
        f"ffvh-{p}.avi",
        ("176x144", p),
        "-c:v",
        "ffvhuff",
        "-pred",
        "median",
        plain=plain,
    )


def run(*command):
    return subprocess.run([str(c) for c in command], capture_output=True)


def _encode(size, pixels, options, path):
    r = run(
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        f"testsrc2=s={size}:r=25:d=0.44,noise=alls=9:allf=t",
        "-pix_fmt",
        pixels,
        "-strict",
        "-2",
        *options,
        path,
    )
    return r


def _strip_alpha(want, size, pixels):
    # Transparency has as many samples as luma.
    w, h = (int(v) // 2 * 2 for v in size.split("x"))
    part = w * h * (1 if pixels[-1] in "pa" else 2)
    small = part // 2 if "420" in pixels else part * 2
    frame = part * 2 + small
    return b"".join(
        want[i : i + frame - part] for i in range(0, len(want), frame)
    )


def _reference(path, size, pixels, plain):
    # FFmpeg rounds when it drops transparency, so the last plane goes here.
    cut = pixels.startswith(("yuva", "gbrap"))
    if cut:
        plain = pixels
    want = run(
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-i",
        path,
        "-pix_fmt",
        plain,
        "-sws_flags",
        "accurate_rnd+full_chroma_int",
        "-fps_mode",
        "passthrough",
        "-f",
        "rawvideo",
        "-",
    ).stdout
    if cut:
        want = _strip_alpha(want, size, pixels)
    return want


def check(name, folder):
    size, pixels, options, plain = CASES[name]
    path = folder / name
    r = _encode(size, pixels, options, path)
    if r.returncode:
        return name, "FFmpeg cannot write this: " + r.stderr.decode()[
            -150:
        ].strip()
    want = _reference(path, size, pixels, plain)
    out = folder / (name + ".raw")
    r = run(TOOL, path, out)
    have = out.read_bytes() if out.exists() else b""
    if have == want and want:
        return name, None
    first = next(
        (i for i, (a, b) in enumerate(zip(want, have)) if a != b), None
    )
    return (
        name,
        (
            f"{len(have)} of {len(want)} bytes, first difference "
            f"{first} {r.stdout.decode()[-100:].strip()}"
        ),
    )


def main():
    words = sys.argv[1:]
    names = [n for n in CASES if not words or any(w in n for w in words)]
    with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(3) as pool:
        results = list(
            pool.map(lambda n: check(n, pathlib.Path(folder)), names)
        )
    for name, fault in results:
        if fault:
            print(f"FAIL {name}: {fault}")
    good = sum(not f for _, f in results)
    print(f"{good} of {len(names)} files match")
    sys.exit(good != len(names))


if __name__ == "__main__":
    main()
