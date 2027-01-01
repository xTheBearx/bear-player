#!/usr/bin/env python3
"""Play files with missing parts and compare them with the whole ones.

Usage: python3 tests/partial.py [NAME...]

Needs FFmpeg to make the files, and one with libvvenc for those with H.266;
BEAR_FFMPEG can name it. Each is cut short or loses its start, middle,
end or many small blocks, as downloads in progress do, or has noise at
its start. The parts that are there
must play as in the whole file and at the right time.
"""

import json, os, pathlib, random, subprocess as sp, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXE = ROOT / "target/release/examples/partial"
FFMPEG = os.environ.get("BEAR_FFMPEG", "ffmpeg")
X264 = [
    "-c:v",
    "libx264",
    "-preset",
    "veryfast",
    "-g",
    "25",
    "-pix_fmt",
    "yuv420p",
]
X265 = [
    "-c:v",
    "libx265",
    "-preset",
    "veryfast",
    "-x265-params",
    "log-level=error:keyint=25",
    "-pix_fmt",
    "yuv420p",
]
AAC = ["-c:a", "aac"]
DTS = ["-strict", "-2", "-c:a", "dca"]
FILES = {
    "h264.mkv": X264 + AAC,
    "h264.ts": X264 + AAC,
    "h264-front.mp4": X264 + AAC + ["-movflags", "faststart"],
    "h264-fragments.mp4": X264
    + AAC
    + ["-movflags", "frag_keyframe+empty_moov+default_base_moof"],
    "h264-end.mp4": X264 + AAC,
    "h264-inband.mp4": X264 + ["-bsf:v", "dump_extra", "-tag:v", "avc3"] + AAC,
    "hevc.mkv": X265 + AAC,
    "hevc.ts": X265 + AAC,
    "hevc-front.mp4": X265 + AAC + ["-movflags", "faststart", "-tag:v", "hvc1"],
    "vp9.webm": [
        "-c:v",
        "libvpx-vp9",
        "-g",
        "25",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-b:v",
        "1M",
        "-c:a",
        "libopus",
    ],
    "vp8.webm": [
        "-c:v",
        "libvpx",
        "-g",
        "25",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-b:v",
        "1M",
        "-c:a",
        "libvorbis",
    ],
    "av1.mkv": [
        "-c:v",
        "libsvtav1",
        "-g",
        "25",
        "-preset",
        "12",
        "-c:a",
        "flac",
    ],
    "mpeg2.mpg": [
        "-c:v",
        "mpeg2video",
        "-g",
        "15",
        "-b:v",
        "2M",
        "-c:a",
        "mp2",
    ],
    "mpeg2.ts": ["-c:v", "mpeg2video", "-g", "15", "-b:v", "2M", "-c:a", "ac3"],
    "dts.mkv": X264 + DTS,
    "dts.ts": X264 + DTS,
    "h264.avi": X264 + ["-c:a", "libmp3lame"],
    "xvid.avi": [
        "-c:v",
        "libxvid",
        "-bf",
        "2",
        "-g",
        "25",
        "-b:v",
        "1M",
        "-c:a",
        "libmp3lame",
    ],
    "mpeg4.mp4": [
        "-c:v",
        "mpeg4",
        "-g",
        "25",
        "-b:v",
        "1M",
        "-movflags",
        "faststart",
    ]
    + AAC,
    "mpeg4.ts": [
        "-c:v",
        "mpeg4",
        "-g",
        "25",
        "-bf",
        "2",
        "-b:v",
        "1M",
        "-c:a",
        "mp2",
    ],
    "div3.avi": [
        "-c:v",
        "msmpeg4",
        "-g",
        "25",
        "-b:v",
        "1M",
        "-c:a",
        "libmp3lame",
    ],
    "spark.flv": [
        "-c:v",
        "flv",
        "-g",
        "25",
        "-b:v",
        "1M",
        "-c:a",
        "libmp3lame",
        "-ar",
        "44100",
    ],
    "h264.flv": X264 + AAC + ["-ar", "44100"],
    "theora.ogv": [
        "-c:v",
        "libtheora",
        "-g",
        "25",
        "-b:v",
        "1M",
        "-c:a",
        "libvorbis",
    ],
    "ffv1.mkv": ["-c:v", "ffv1", "-level", "3", "-g", "25", "-c:a", "flac"],
    "huffyuv.avi": ["-c:v", "huffyuv", "-c:a", "pcm_s16le"],
    "h264.h264": X264 + ["-an"],
    "mp3.mp3": ["-vn", "-c:a", "libmp3lame"],
    "dts.dts": ["-vn", *DTS],
    "dts.wav": ["-vn", *DTS],
    "flac.flac": ["-vn", "-c:a", "flac"],
    "opus.opus": ["-vn", "-c:a", "libopus"],
    "mpeg2.mxf": [
        "-c:v",
        "mpeg2video",
        "-g",
        "6",
        "-bf",
        "2",
        "-b:v",
        "2M",
        "-pix_fmt",
        "yuv422p",
        "-c:a",
        "pcm_s16le",
    ],
    "h264.mxf": X264 + ["-c:a", "pcm_s16le"],
    "prores.mxf": ["-c:v", "prores_ks", "-profile:v", "0", "-c:a", "pcm_s24le"],
    "prores.mkv": ["-c:v", "prores_ks", "-profile:v", "0", "-c:a", "pcm_s16le"],
    "dnxhr.mxf": [
        "-c:v",
        "dnxhd",
        "-profile:v",
        "dnxhr_lb",
        "-pix_fmt",
        "yuv422p",
        "-c:a",
        "pcm_s16le",
    ],
    "dnxhr-front.mov": [
        "-c:v",
        "dnxhd",
        "-profile:v",
        "dnxhr_lb",
        "-pix_fmt",
        "yuv422p",
        "-c:a",
        "pcm_s16le",
        "-movflags",
        "faststart",
    ],
    "dv.dv": [
        "-s",
        "720x576",
        "-c:v",
        "dvvideo",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "pcm_s16le",
    ],
    "dv.mxf": [
        "-s",
        "720x576",
        "-c:v",
        "dvvideo",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "pcm_s16le",
    ],
    "wav.wav": ["-vn", "-c:a", "pcm_s16le"],
}
VVC = [
    "-c:v",
    "libvvenc",
    "-preset",
    "faster",
    "-g",
    "25",
    "-pix_fmt",
    "yuv420p10le",
]
if (
    " libvvenc "
    in sp.run(
        [FFMPEG, "-hide_banner", "-encoders"], capture_output=True, text=True
    ).stdout
):
    FILES |= {
        "vvc.mkv": VVC + AAC,
        "vvc.ts": VVC + AAC,
        "vvc-front.mp4": VVC + AAC + ["-movflags", "faststart"],
        "vvc.vvc": VVC + ["-an"],
    }
# Least share of the time line that must be right, for pictures and sound.
LIMITS = {
    "whole": 0.99,
    "cut": 0.45,
    "start": 0.55,
    "middle": 0.55,
    "end": 0.55,
    "blocks": 0.3,
    "noise": 0.55,
}
# Without its index such a file cannot be read; only a clear message is due.
INDEX = {
    ("xvid.avi", "start"),
    ("div3.avi", "start"),
    ("mpeg4.mp4", "start"),
    ("spark.flv", "start"),
    ("h264-end.mp4", "cut"),
    ("h264-end.mp4", "end"),
    ("wav.wav", "start"),
    ("flac.flac", "start"),
    ("h264-front.mp4", "start"),
    ("hevc-front.mp4", "start"),
    ("vvc-front.mp4", "start"),
    ("vvc.mkv", "start"),
    ("h264-fragments.mp4", "start"),
    ("h264.mkv", "start"),
    ("hevc.mkv", "start"),
    ("dts.mkv", "start"),
    ("h264.flv", "start"),
    ("opus.opus", "start"),
    ("theora.ogv", "start"),
    ("ffv1.mkv", "start"),
    ("huffyuv.avi", "start"),
    ("dnxhr-front.mov", "start"),
}
# These play although other data covers their start. File > Repair helps with
# the rest.
NOISE = {
    "h264.ts",
    "hevc.ts",
    "mpeg2.ts",
    "mpeg2.mpg",
    "h264.avi",
    "vp9.webm",
    "vp8.webm",
    "av1.mkv",
    "dts.ts",
    "xvid.avi",
    "mpeg4.ts",
    "spark.flv",
    "mpeg2.mxf",
    "h264.mxf",
    "prores.mxf",
    "prores.mkv",
    "dnxhr.mxf",
    "dv.dv",
    "dv.mxf",
}
# These play what is there but do not show how much is missing behind it.
SHORT = {("flac.flac", "end"), ("opus.opus", "end")}
# Nothing marks the sound in media data without an index, and Vorbis needs its
# headers.
MUTE = {
    ("vp8.webm", "start"),
    ("h264-inband.mp4", "cut"),
    ("h264-inband.mp4", "end"),
    ("prores.mkv", "start"),
}
# Such files have no times, or none that say how much is missing in front, so
# places on the time line are estimated.
CLOCKLESS = {"h264.h264", "vvc.vvc", "mp3.mp3"}
ADRIFT = {
    "h264.ts",
    "hevc.ts",
    "vvc.ts",
    "dts.ts",
    "mpeg2.ts",
    "mpeg2.mpg",
    "mpeg4.ts",
    "opus.opus",
}


def damage(data):
    n = len(data)
    zero = lambda a, b: data[:a] + bytes(b - a) + data[b:]
    yield "whole", data
    yield "cut", data[: n * 6 // 10]
    yield "start", zero(0, n * 3 // 10)
    yield "middle", zero(n * 4 // 10, n * 7 // 10)
    yield "end", zero(n * 7 // 10, n)
    out = bytearray(data)
    r = random.Random(1)
    # Pieces as in BitTorrent, the first and last fetched already.
    for i in range(1, n // 16384 - 1):
        if r.random() < 0.1:
            out[i * 16384 : (i + 1) * 16384] = bytes(16384)
    yield "blocks", bytes(out)
    yield "noise", r.randbytes(n * 3 // 10) + data[n * 3 // 10 :]


def _record(name, path):
    return sp.run(
        [
            FFMPEG,
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:d=12:r=25",
            "-f",
            "lavfi",
            "-i",
            "aevalsrc='0.4*sin(2*PI*(200+20*t)*t)|"
            "0.4*sin(2*PI*(200+20*t)*t)':d=12:s=48000",
            *FILES[name],
            path,
        ],
        capture_output=True,
        text=True,
    )


def check(job):
    name, folder = job
    path = folder / name
    p = _record(name, path)
    if p.returncode:
        return name, None, p.stderr[-200:]
    parts = []
    for kind, data in damage(path.read_bytes()):
        part = folder / f"{path.stem}-{kind}{path.suffix}"
        part.write_bytes(data)
        parts.append((kind, part))
    p = sp.run(
        [EXE, path, *[f for _, f in parts]], capture_output=True, text=True
    )
    rows = [json.loads(line) for line in p.stdout.splitlines()]
    return name, list(zip([k for k, _ in parts], rows)), p.stderr[-300:]


def _loose_timing(name, kind):
    return (
        name in CLOCKLESS
        or (name, kind) in MUTE
        or (name in ADRIFT and kind == "start")
        or kind == "noise"
    )


def _duration_error(name, kind, r, loose):
    if kind in ("cut", "noise") or (name, kind) in SHORT:
        return False
    limit = 3 if loose or kind == "end" else 1.5
    return abs(r["duration"] - r["whole"]) > limit


def playback_errors(name, kind, r):
    if r["error"]:
        return [r["error"]]
    silent = name.endswith((".h264", ".vvc")) or (name, kind) in MUTE
    sound = name.rsplit(".")[-1] in ("mp3", "flac", "opus", "wav", "dts")
    bad = []
    loose = _loose_timing(name, kind)
    if not sound and r["kept" if loose else "video"] < LIMITS[kind]:
        bad.append("pictures")
    if not silent:
        if not loose and r["audio"] < LIMITS[kind]:
            bad.append("sound")
        if _duration_error(name, kind, r, loose):
            bad.append(f"duration {r['duration']:.1f}")
    return bad


def _playback_details(r):
    if r["error"]:
        return "", ""
    text = (
        f"video {r['video']:.2f} ({r['kept']:.2f}) "
        f"audio {r['audio']:.2f} {r['duration']:.1f}s"
    )
    gaps = " ".join(f"{a:.1f}-{b:.1f}" for a, b in r["missing"][:5])
    return text, gaps


def report(name, kind, r):
    bad = playback_errors(name, kind, r)
    expected = bad and (
        (name, kind) in INDEX or kind == "noise" and name not in NOISE
    )
    state = "note" if expected else "FAIL" if bad else "ok  "
    text, gaps = _playback_details(r)
    print(state, f"{name:20} {kind:7}", text, "; ".join(bad), gaps)
    if bad and not r["error"]:
        print("     ", r["map"])
    return bool(bad) and not expected


def main():
    sp.run(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--quiet",
            "--example",
            "partial",
        ],
        cwd=ROOT,
        check=True,
    )
    names = sys.argv[1:] or list(FILES)
    failed = 0
    with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(4) as pool:
        for name, rows, note in pool.map(
            check, [(n, pathlib.Path(folder)) for n in names]
        ):
            if rows is None or len(rows) < 6:
                print("FAIL", name, note)
                failed += 1
            for kind, r in rows or []:
                failed += report(name, kind, r)
    print(f"{failed} failed" if failed else "All parts play")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
