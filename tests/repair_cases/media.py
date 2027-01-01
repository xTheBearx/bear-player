"""Create synthetic recordings, remove movie indexes and inspect streams."""

from dataclasses import dataclass
import os
from pathlib import Path
import re
import struct
import subprocess
import time

ROOT = Path(__file__).resolve().parents[2]
TOOL = ROOT / "target/release/examples/repair"
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")


@dataclass(frozen=True)
class Encoding:
    options: list
    size: str = "640x360"
    fps: int | str = 30
    rate: int = 48000


def run(*command):
    return subprocess.run(
        [str(c) for c in command], capture_output=True, text=True
    )


EXTRA_CODECS = ("libopenh264", "libkvazaar")


def encoder_for(options):
    """Allow the optional video encoders to come from another FFmpeg."""
    if any(codec in options for codec in EXTRA_CODECS):
        return os.environ.get("BEAR_REPAIR_EXTRA_FFMPEG") or FFMPEG
    return FFMPEG


def record(path, seed, seconds, encoding):
    size, fps, rate = encoding.size, encoding.fps, encoding.rate
    # Motion, detail and noise that are the same for every encoder.
    r = run(
        encoder_for(encoding.options),
        "-nostdin",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        f"testsrc2=s={size}:r={fps}:d={seconds},"
        f"rotate={seed}*0.1,noise=alls=6:all_seed={seed}",
        "-f",
        "lavfi",
        "-i",
        f"anoisesrc=r={rate}:a=0.2:seed={seed}:d={seconds},"
        "aformat=channel_layouts=stereo",
        *encoding.options,
        "-threads",
        "2",
        path,
    )
    assert path.exists() and path.stat().st_size, r.stderr


def frame_hashes(path, stream, *timing):
    result = run(
        "ffmpeg", "-nostdin", "-v", "error", "-threads", "2",
        "-flags", "+bitexact", "-i", path, "-map", stream,
        "-fps_mode", "passthrough", *timing,
        "-f", "framehash", "-hash", "crc32", "-",
    )
    rows = [
        row.split(",") for row in result.stdout.splitlines()
        if row and not row.startswith("#")
    ]
    return rows, result.stderr.strip()[:200]


def digest(path, stream):
    rows, errors = frame_hashes(path, stream)
    return [x[-1].strip() for x in rows], errors


def pictures(path):
    """Digests of the pictures with their original time base."""
    rows, errors = frame_hashes(
        path, "0:v", "-copyts", "-enc_time_base", "1:90000"
    )
    return [(int(x[2]) / 90000, x[-1].strip()) for x in rows], errors


def boxes(data):
    pos = 0
    while pos + 8 <= len(data):
        size, kind = struct.unpack(">I4s", data[pos : pos + 8])
        if size == 1:
            size = struct.unpack(">Q", data[pos + 8 : pos + 16])[0]
        yield kind, pos, size
        pos += max(size, 8)


def cut(source, target, keep=1.0):
    """Remove the index, as after a crash of the camera."""
    data = source.read_bytes()
    parts = {kind: pos for kind, pos, _ in boxes(data)}
    place = parts[b"mdat"]
    data = bytearray(data[: parts[b"moov"]])
    data[place : place + 4] = bytes(4)
    target.write_bytes(data[: int(place + (len(data) - place) * keep)])


def probe(path, stream, fields, *options):
    return run(
        "ffprobe", "-v", "error", "-select_streams", stream,
        "-show_entries", fields, *options, "-of", "csv=p=0", path,
    ).stdout.splitlines()


def seconds_of(path, stream):
    words = " ".join(probe(path, stream, "stream=duration")).split()
    return float(words[0].strip(",") or 0) if words else 0


def likeness(whole, out):
    """How close the pictures are, in decibels."""
    form = (
        "[0:v]settb=1/25,setpts=N,format=yuv420p[a];"
        "[1:v]settb=1/25,setpts=N,format=yuv420p[b];[a][b]psnr=shortest=1"
    )
    r = run(
        "ffmpeg", "-nostdin", "-i", whole, "-i", out,
        "-lavfi", form, "-f", "null", "-",
    )
    found = re.findall(r"average:([0-9.inf]+)", r.stderr)
    return float(found[-1]) if found else 0


def repair(bad, good, out):
    start = time.time()
    try:
        r = subprocess.run(
            [str(c) for c in [TOOL, bad, *([good] if good else []), out]],
            capture_output=True,
            text=True,
            timeout=200,
        )
    except subprocess.TimeoutExpired:
        return 1, "no result after 200 s", 200
    if "LLVM Profile Error:" in r.stderr:
        raise RuntimeError(r.stderr.strip())
    return (
        r.returncode,
        r.stdout.strip() + r.stderr.strip()[-300:],
        time.time() - start,
    )


def packets(path, stream):
    """Position, time, key and digest of the packets of a file."""
    fields = "packet=pts_time,pos,size,flags,data_hash"
    out = []
    for line in probe(path, stream, fields, "-show_data_hash", "crc32"):
        f = line.split(",")
        if len(f) >= 5:
            out.append(
                (
                    float(f[0]) if f[0] != "N/A" else float("nan"),
                    int(f[1]),
                    int(f[2]) if f[2] != "N/A" else None,
                    "K" in f[3],
                    f[4],
                )
            )
    return out
