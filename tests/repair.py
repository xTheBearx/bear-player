#!/usr/bin/env python3
"""Repair damaged movies and compare them with the originals.

Usage: python3 tests/repair.py [WORD...]

Groups, of which a WORD selects one, or the cases whose names contain it:
  given    the index is cut off a recording, another one with the same
           settings serves as the healthy file
  near     the same without naming the healthy file, which lies in the same
           folder among others
  alone    the same without any healthy file
  search   further codecs, sizes and settings without a healthy file, and
           without what encoders write about themselves
  islands  short stretches of a movie between noise, zeros and pieces of
           another movie, in several kinds of files
  large    speed on a file of two gigabytes

A repaired file must decode to the same pictures and sound with FFmpeg. Only
when the depth of colours has to be guessed they may differ a little.
"""

import json
import os, pathlib, random, re, shutil, struct, subprocess, sys, tempfile, time
from fractions import Fraction
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOL = ROOT / "target/release/examples/repair"
FFMPEG = os.environ.get("FFMPEG", "ffmpeg")
X264 = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
X265 = [
    "-c:v", "libx265",
    "-preset", "ultrafast",
    "-pix_fmt", "yuv420p",
    "-x265-params", "log-level=error",
]
AAC = ["-c:a", "aac"]
CASES = {
    "avc-aac.mp4": [*X264, *AAC],
    "avc-mono.mp4": [*X264, *AAC, "-ac", "1"],
    "avc-bframes.mov": [
        *X264,
        "-bf",
        "4",
        "-x264-params",
        "b-pyramid=normal:ref=4:slices=3",
        *AAC,
        "-ac",
        "6",
    ],
    "avc-fields.mp4": [
        *X264, "-flags", "+ildct+ilme", "-x264-params", "interlaced=1", *AAC,
    ],
    "avc-pcm.mov": [*X264, "-bf", "0", "-c:a", "pcm_s16le"],
    "avc-pcm24.mov": [*X264, "-c:a", "pcm_s24be", "-ac", "2"],
    "avc-alac.mov": [*X264, "-c:a", "alac"],
    "avc-mp3.mp4": [*X264, "-c:a", "libmp3lame"],
    "avc-ac3.mp4": [*X264, "-c:a", "ac3"],
    "avc-silent.mp4": [*X264, "-an"],
    "avc-timecode.mov": [*X264, "-timecode", "01:00:00:00", *AAC],
    "hevc-aac.mp4": [*X265, *AAC],
    "hevc-pcm.mov": [
        "-c:v",
        "libx265",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p10le",
        "-x265-params",
        "log-level=error:bframes=3",
        "-c:a",
        "pcm_s16le",
    ],
    "prores-pcm.mov": [
        "-c:v", "prores_ks", "-profile:v", "1", "-c:a", "pcm_s16le",
    ],
    "jpeg-pcm.mov": [
        "-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p",
        "-c:a", "pcm_s16le",
    ],
    "aac.m4a": ["-vn", *AAC],
    "alac.m4a": ["-vn", "-c:a", "alac"],
}
# Size, rate and options. Nothing in these files tells their settings.
BARE = ["-bsf:v", "filter_units=remove_types=6"]
BARE5 = ["-bsf:v", "filter_units=remove_types=39"]
SEARCH = {
    "avc-1080p25": ("1920x1080", 25, 48000, [*X264, *BARE, *AAC]),
    "avc-1080p30-medium": (
        "1920x1080",
        "30000/1001",
        48000,
        [
            "-c:v", "libx264", "-preset", "medium",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-720p60-44k": ("1280x720", 60, 44100, [*X264, *BARE, *AAC]),
    "avc-2160p24": (
        "3840x2160",
        24,
        48000,
        [
            "-c:v", "libx264", "-preset", "superfast",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-portrait-main": (
        "1080x1920", 30, 44100,
        [*X264, "-profile:v", "main", *BARE, *AAC],
    ),
    "avc-480p-baseline": (
        "640x480", 25, 48000,
        [*X264, "-profile:v", "baseline", *BARE, *AAC],
    ),
    "avc-480p-cavlc-high": (
        "640x480", 30, 48000,
        [*X264, "-x264-params", "cabac=0", *BARE, *AAC],
    ),
    "avc-720p-nob-bitrate": (
        "1280x720", 30, 48000,
        [*X264, "-bf", "0", "-b:v", "3M", *BARE, *AAC],
    ),
    "avc-720p-slow": (
        "1280x720",
        25,
        48000,
        [
            "-c:v", "libx264", "-preset", "slow",
            "-pix_fmt", "yuv420p", *BARE, *AAC,
        ],
    ),
    "avc-1080i": (
        "1920x1080",
        25,
        48000,
        [
            *X264, "-flags", "+ildct+ilme",
            "-x264-params", "interlaced=1", *BARE, *AAC,
        ],
    ),
    "avc-576i-slices": (
        "720x576",
        25,
        48000,
        [
            *X264, "-flags", "+ildct+ilme",
            "-x264-params", "interlaced=1:slices=4", *BARE, *AAC,
        ],
    ),
    "avc-odd-size": ("854x480", 30, 48000, [*X264, *BARE, *AAC]),
    "openh264-720p": (
        "1280x720",
        30,
        48000,
        [
            "-c:v", "libopenh264", "-pix_fmt", "yuv420p",
            "-b:v", "3M", *BARE, *AAC,
        ],
    ),
    "openh264-1080p-cabac": (
        "1920x1080",
        30,
        44100,
        [
            "-c:v",
            "libopenh264",
            "-pix_fmt",
            "yuv420p",
            "-b:v",
            "6M",
            "-coder",
            "cabac",
            *BARE,
            *AAC,
        ],
    ),
    "hevc-1080p25": ("1920x1080", 25, 48000, [*X265, *BARE5, *AAC]),
    "hevc-720p30-medium": (
        "1280x720",
        30,
        48000,
        [
            "-c:v",
            "libx265",
            "-preset",
            "medium",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "log-level=error",
            *BARE5,
            *AAC,
        ],
    ),
    "hevc-2160p24-10": (
        "3840x2160",
        24,
        48000,
        [
            "-c:v",
            "libx265",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p10le",
            "-x265-params",
            "log-level=error",
            *BARE5,
            *AAC,
        ],
    ),
    "hevc-portrait-nowpp": (
        "1080x1920",
        30,
        44100,
        [
            "-c:v",
            "libx265",
            "-preset",
            "fast",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "log-level=error:wpp=0",
            *BARE5,
            *AAC,
        ],
    ),
    "hevc-480p-slow": (
        "640x480",
        25,
        48000,
        [
            "-c:v",
            "libx265",
            "-preset",
            "slow",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "log-level=error",
            *BARE5,
            *AAC,
        ],
    ),
    "kvazaar-720p": (
        "1280x720",
        30,
        48000,
        ["-c:v", "libkvazaar", "-pix_fmt", "yuv420p", *BARE5, *AAC],
    ),
    "kvazaar-720p-bare": (
        "1280x720",
        30,
        48000,
        [
            "-c:v",
            "libkvazaar",
            "-pix_fmt",
            "yuv420p",
            "-bsf:v",
            "filter_units=remove_types=32-34|39",
            *AAC,
        ],
    ),
    "avc-inband": (
        "1280x720",
        25,
        48000,
        [
            *X264,
            "-tag:v",
            "avc3",
            "-bsf:v",
            "filter_units=remove_types=6,dump_extra=freq=keyframe",
            *AAC,
        ],
    ),
    "hevc-inband": (
        "1280x720",
        25,
        48000,
        [
            *X265,
            "-tag:v",
            "hev1",
            "-bsf:v",
            "filter_units=remove_types=39,dump_extra=freq=keyframe",
            *AAC,
        ],
    ),
    "avc-told": (
        "1280x720",
        25,
        48000,
        ["-c:v", "libx264", "-preset", "slower", "-pix_fmt", "yuv420p", *AAC],
    ),
    "hevc-told": (
        "1280x720",
        25,
        48000,
        [
            "-c:v",
            "libx265",
            "-preset",
            "slow",
            "-pix_fmt",
            "yuv420p",
            "-x265-params",
            "log-level=error",
            "-bsf:v",
            "dump_extra=freq=keyframe,filter_units=remove_types=32-34",
            *AAC,
        ],
    ),
}
XVID = ["-c:v", "libxvid", "-bf", "2", "-g", "30", "-q:v", "4"]
DIVX3 = ["-c:v", "msmpeg4", "-g", "30", "-q:v", "4"]
# Such pictures do not say their size, so without the header only another file
# helps.
BLIND = {"divx3-mp3.avi"}
ISLANDS = {
    "avc-aac.mp4": [*X264, "-g", "30", *AAC],
    "avc-pcm.mov": [*X264, "-g", "25", "-c:a", "pcm_s16le"],
    "hevc-aac.mp4": [*X265, "-g", "30", *AAC],
    "avc-inband.mp4": [
        *X264,
        "-g",
        "30",
        "-tag:v",
        "avc3",
        "-bsf:v",
        "dump_extra=freq=keyframe",
        *AAC,
    ],
    "avc-aac.ts": [*X264, "-g", "30", *AAC],
    "mpeg2-ac3.ts": [
        "-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-c:a", "ac3",
    ],
    "mpeg2-mp2.mpg": [
        "-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-c:a", "mp2",
    ],
    "avc-aac.mkv": [*X264, "-g", "30", *AAC],
    "vp9-opus.webm": [
        "-c:v",
        "libvpx-vp9",
        "-deadline",
        "realtime",
        "-cpu-used",
        "8",
        "-b:v",
        "2M",
        "-g",
        "30",
        "-c:a",
        "libopus",
    ],
    "jpeg-pcm.avi": [
        "-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p",
        "-c:a", "pcm_s16le",
    ],
    "avc-mp3.avi": [*X264, "-g", "30", "-bf", "0", "-c:a", "libmp3lame"],
    "xvid-mp3.avi": [*XVID, "-c:a", "libmp3lame"],
    "xvid-front.avi": [*XVID, "-c:a", "libmp3lame"],
    "xvid-mp3.ts": [*XVID, "-c:a", "libmp3lame"],
    "divx3-mp3.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "divx3-front.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "divx3-torn.avi": [*DIVX3, "-c:a", "libmp3lame"],
    "avc-aac.flv": [*X264, "-g", "30", *AAC, "-ar", "44100"],
    "avc.h264": [*X264, "-g", "30", "-an"],
    "hevc.h265": [*X265, "-g", "30", "-an"],
    "mpeg2.m2v": ["-c:v", "mpeg2video", "-q:v", "4", "-g", "15", "-an"],
    "sound.mp3": ["-vn", "-c:a", "libmp3lame"],
    "sound.aac": ["-vn", *AAC],
    "sound.ac3": ["-vn", "-c:a", "ac3"],
}


def run(*command):
    return subprocess.run(
        [str(c) for c in command], capture_output=True, text=True
    )


def record(path, seed, seconds, options, size="640x360", fps=30, rate=48000):
    # Motion, detail and noise that are the same for every encoder.
    r = run(
        FFMPEG,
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
        *options,
        "-threads",
        "2",
        path,
    )
    assert path.exists() and path.stat().st_size, r.stderr


def digest(path, stream):
    r = run(
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-threads", "2",
        "-flags", "+bitexact",
        "-i", path,
        "-map", stream,
        "-fps_mode",
        "passthrough",
        "-f",
        "framehash",
        "-hash",
        "crc32",
        "-",
    )
    rows = [l.split(",") for l in r.stdout.splitlines() if l and l[0] != "#"]
    return [x[-1].strip() for x in rows], r.stderr.strip()[:200]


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


def seconds_of(path, stream):
    r = run(
        "ffprobe",
        "-v",
        "error",
        "-select_streams",
        stream,
        "-show_entries",
        "stream=duration",
        "-of",
        "csv=p=0",
        path,
    )
    return float(r.stdout.split()[0].strip(",") or 0) if r.stdout.split() else 0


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


def compare(whole, out, keep, options, seconds, close=False):
    """What differs between a movie and the repaired part of it."""
    faults = []
    for stream in ["0:v?", "0:a?"]:
        kind = stream[2]
        if f"-{kind}n" in options:
            continue
        want = digest(whole, stream)[0]
        have, errors = digest(out, stream)
        if errors:
            faults.append(f"{keep} {kind}: {errors}")
        # Priming is not marked in the new file. Parts may be cut off.
        if kind == "v":
            n = round(len(want) * keep)
            # The last ones may lack their references.
            same = have[:-4] == want[: len(have) - 4]
            near = likeness(whole, out) if close and not same else 0
            if not same and near < 25 or len(have) < n * 0.9 - 8:
                equal = sum(a == b for a, b in zip(want, have))
                faults.append(
                    f"{keep} v: {len(have)} of {n} pictures, "
                    f"{equal} equal, {near:.0f} dB"
                )
        elif "pcm" in str(options):
            found = seconds_of(out, "a")
            if abs(found - seconds * keep) > 1:
                faults.append(f"{keep} a: {found} s of sound")
        else:
            found = len(set(want) & set(have))
            if found < len(want) * keep * 0.85 - 8:
                faults.append(f"{keep} a: {found} of {len(want)} frames")
    # Sound and pictures must last equally long.
    if "-vn" not in options and "-an" not in options and not faults:
        v, a = seconds_of(out, "v"), seconds_of(out, "a")
        if abs(v - a) > 0.35 + 0.02 * v:
            faults.append(f"{keep}: {v} s of pictures and {a} s of sound")
    return faults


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
    return (
        r.returncode,
        r.stdout.strip() + r.stderr.strip()[-300:],
        time.time() - start,
    )


def recovery(mode, name, folder):
    """The index is missing."""
    options = CASES[name]
    end = pathlib.Path(name).suffix
    place = folder / f"{mode}-{name}"
    place.mkdir()
    good, whole = place / f"CLIP0001{end}", folder / f"{mode}-{name}-whole{end}"
    record(whole, 2, 6, options)
    if mode != "alone":
        record(good, 1, 3, options)
    if mode == "near":
        for i in range(2):
            shutil.copy(folder / f"other{i}.mp4", place / f"CLIP{i + 2:04}.mp4")
    faults, notes = [], []
    for keep in [1.0, 0.6]:
        bad = place / f"CLIP{int(keep * 10) + 10:04}{end}"
        cut(whole, bad, keep)
        out = folder / f"{mode}-{name}-{keep}{end}"
        code, text, took = repair(bad, good if mode == "given" else None, out)
        bad.unlink()
        notes.append(f"{took:.1f} s: {text}")
        if code:
            faults.append(f"{keep}: {text}")
        else:
            faults += compare(
                whole,
                out,
                keep,
                options,
                6,
                mode == "alone" and "yuv420p10le" in options,
            )
    return faults, notes


def video_format(path):
    probe = run(
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height,avg_frame_rate",
        "-of", "csv=p=0", path,
    )
    if probe.returncode:
        raise ValueError(f"Cannot probe {path}: {probe.stderr.strip()}")
    try:
        size, raw = probe.stdout.strip().rsplit(",", 1)
        pace = Fraction(raw)
        if pace <= 0:
            raise ValueError
    except (ValueError, ZeroDivisionError) as exc:
        raise ValueError(f"Missing or invalid video rate for {path}") from exc
    return size, pace


def search(name, folder):
    size, fps, rate, options = SEARCH[name]
    seconds = 3 if size.startswith("3840") else 5
    place = folder / f"search-{name}"
    place.mkdir()
    whole = folder / f"{name}-whole.mp4"
    out = folder / f"{name}-out.mp4"
    bad = place / "bad.mp4"
    record(whole, 2, seconds, options, size, fps, rate)
    cut(whole, bad)
    code, text, took = repair(bad, None, out)
    notes = [f"{took:.1f} s: {text}"]
    if code:
        return [text], notes
    guess = "yuv420p10le" in options or "bare" in name
    faults = compare(whole, out, 1.0, options, seconds, guess)
    if not faults:
        before, after = video_format(whole), video_format(out)
        # Short recordings can hide differences of a thousandth.
        if before[0] != after[0] or abs(before[1] / after[1] - 1) > 0.0015:
            faults.append(f"{after} instead of {before}")
    return faults, notes


def packets(path, stream):
    """Position, time, key and digest of the packets of a file."""
    r = run(
        "ffprobe",
        "-v",
        "error",
        "-select_streams",
        stream,
        "-show_entries",
        "packet=pts_time,pos,size,flags,data_hash",
        "-show_data_hash",
        "crc32",
        "-of",
        "csv=p=0",
        path,
    )
    out = []
    for line in r.stdout.splitlines():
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


def pictures(path):
    """Digests of the pictures with their times."""
    r = run(
        "ffmpeg",
        "-nostdin",
        "-v",
        "error",
        "-threads",
        "2",
        "-flags",
        "+bitexact",
        "-i",
        path,
        "-map",
        "0:v",
        "-fps_mode",
        "passthrough",
        "-copyts",
        "-enc_time_base",
        "1:90000",
        "-f",
        "framehash",
        "-hash",
        "crc32",
        "-",
    )
    rows = [l.split(",") for l in r.stdout.splitlines() if l and l[0] != "#"]
    return [(int(x[2]) / 90000, x[-1].strip()) for x in rows], r.stderr.strip()[
        :200
    ]


def noise(kind, n, other, rng):
    if kind == 0:
        return rng.randbytes(n)
    if kind == 1:
        return bytes(n)
    # Pieces of a deleted file, in units of a disk.
    out = b""
    while len(out) < n:
        i = rng.randrange(0, max(1, len(other) - 65536), 4096)
        out += other[i : i + 4096 * rng.randint(4, 16)]
    return out[:n]


def damaged_islands(name, whole, other, rng):
    options = ISLANDS[name]
    end = pathlib.Path(name).suffix
    data, stale = whole.read_bytes(), other.read_bytes()
    limits = [0, len(data)]
    if end in (".mp4", ".mov"):
        media = next((p, n) for k, p, n in boxes(data) if k == b"mdat")
        limits = [media[0] + 16, sum(media)]
        i, n = next((p, n) for k, p, n in boxes(stale) if k == b"mdat")
        stale = stale[i + 16 : i + n]
    if "-vn" in options or "-an" in options:
        # Without a container, pieces of another file are as good as the rest.
        stale = rng.randbytes(len(stale))
    n = limits[1] - limits[0]
    parts = [(0.12, 0.3), (0.45, 0.6), (0.72, 0.93)]
    parts = [
        tuple(int(limits[0] + n * v) + rng.randrange(1000) for v in p)
        for p in parts
    ]
    # The islands lie far apart after long damage.
    damaged = b"" if rng.random() < 0.5 else data[:300]
    if "-front" in name:
        damaged = data[: data.index(b"movi") + 4]
    elif name in BLIND:
        damaged = b""
    elif "-torn" in name:
        # The description of the sound is lost.
        damaged = data[:300]
    places = []
    for i, (a, b) in enumerate(parts):
        damaged += noise(
            i % 3,
            rng.randrange(2, 9) * 1_000_000 + rng.randrange(4096),
            stale,
            rng,
        )
        damaged += noise((i + 1) % 3, 3_000_000, stale, rng)
        damaged += data[a:b]
        places.append((a, b))
    damaged += noise(0, 5_000_000, stale, rng)
    return damaged, places, n


def island_reference(name, whole, folder, places):
    options = ISLANDS[name]
    end = pathlib.Path(name).suffix
    # A new file has other headers around the sound of streams.
    plain = whole
    if end in (".ts", ".mpg"):
        plain = folder / f"i-{name}-plain.mkv"
        run(FFMPEG, "-v", "error", "-i", whole, "-c", "copy", plain)
    shown = [] if "-vn" in options else pictures(plain)[0]
    sound = {}
    for t, _, _, _, h in packets(plain, "a"):
        sound[h] = t
    source = packets(whole, "v")
    expected = 0
    for a, b in places:
        inside = [
            p
            for p in source
            if p[2] is not None and a <= p[2] < b - p[1] * 1.1 - 400
        ]
        keys = [i for i, p in enumerate(inside) if p[3]]
        expected += len(inside) - keys[0] if keys else 0
    return shown, sound, expected


def check_packets(out, sound, share, label):
    have = [p[4] for p in packets(out, "a")]
    wrong = sum(h not in sound for h in have)
    if wrong > 6 or not 0.9 < len(have) / len(sound) / share < 1.05:
        return (
            f"{label}: {len(have)} of {len(sound) * share:.0f} packets, "
            f"{wrong} wrong"
        )
    return None


def check_pictures(out, shown, expected, places, label):
    faults = []
    have, errors = pictures(out)
    if errors:
        faults.append(f"{label}: {errors}")
    # Every picture is one of the original, in order. The last ones
    # before a join may lack their references.
    known = {h: t for t, h in shown}
    wrong = sum(h not in known for _, h in have)
    times = [(t, known[h]) for t, h in have if h in known]
    if (
        wrong > 2 * len(places)
        or len(have) < expected * 0.9
        or any(a[1] > b[1] for a, b in zip(times, times[1:]))
    ):
        faults.append(
            f"{label}: {len(have)} pictures of about {expected}, {wrong} wrong"
        )
    return faults, times, len(have), wrong


def sound_shifts(out, sound, times):
    # Sound must keep its distance to the pictures.
    shifts = []
    for t, _, _, _, h in packets(out, "a"):
        if h in sound and times:
            near = min(times, key=lambda p: abs(p[0] - t))
            shifts.append((t - sound[h]) - (near[0] - near[1]))
    return sorted(shifts)


def islands(name, folder):
    """Short stretches between other data."""
    options = ISLANDS[name]
    end = pathlib.Path(name).suffix
    rng = random.Random(name)
    whole, other, good = (
        folder / f"i-{name}-{n}{end}" for n in ["whole", "other", "good"]
    )
    record(whole, 2, 20, options)
    record(other, 5, 6, options, "480x270", 25)
    record(good, 1, 3, options)
    damaged, places, n = damaged_islands(name, whole, other, rng)
    shown, sound, expected = island_reference(name, whole, folder, places)
    faults, notes = [], []
    for healthy in [None, good]:
        place = folder / f"i-{name}-{'given' if healthy else 'alone'}"
        place.mkdir()
        bad, out = place / f"bad{end}", place / f"out{end}"
        bad.write_bytes(damaged)
        code, text, took = repair(bad, healthy, out)
        bad.unlink()
        label = "given" if healthy else "alone"
        notes.append(f"{label}: {took:.1f} s: {text}")
        if name in BLIND and not healthy:
            if not code or "healthy file" not in text:
                faults.append(f"{label}: {text}")
            continue
        if code:
            faults.append(f"{label}: {text}")
            continue
        if not out.exists():
            out = next(p for p in place.iterdir() if p.stem.startswith("out"))
        if "-vn" in options:
            share = sum(b - a for a, b in places) / n
            issue = check_packets(out, sound, share, label)
            if issue:
                faults.append(issue)
            continue
        issues, times, count, wrong = check_pictures(
            out, shown, expected, places, label
        )
        faults.extend(issues)
        shifts = sound_shifts(out, sound, times)
        if shifts:
            low, high = (
                shifts[len(shifts) // 20],
                shifts[-1 - len(shifts) // 20],
            )
            if max(abs(low), abs(high)) > 0.08:
                faults.append(
                    f"{label}: sound is off by {low:.3f} to {high:.3f} s"
                )
            notes.append(
                f"{label}: {count} of {expected} pictures, {wrong} wrong, "
                f"sound off by {shifts[len(shifts) // 2]:.3f} s"
            )
        elif "pcm" not in str(options) and "-an" not in options:
            faults.append(f"{label}: no sound")
    return faults, notes


def large(name, folder):
    """Two gigabytes of damage around ten seconds of a movie."""
    if shutil.disk_usage(folder).free < 8 << 30:
        return ["not enough space"], []
    (folder / "large").mkdir()
    whole, bad, out = (
        folder / n
        for n in ["large-whole.mp4", "large/large.mp4", "large-out.mp4"]
    )
    record(whole, 2, 10, CASES["avc-aac.mp4"])
    data = whole.read_bytes()
    place, size = next((p, n) for k, p, n in boxes(data) if k == b"mdat")
    rng = random.Random(1)
    with open(bad, "wb") as f:
        block = rng.randbytes(64 << 20)
        for i in range(20):
            f.write(block[i * 7919 :])
        f.write(data[place + 16 : place + size])
        f.seek(1 << 30, 1)
        f.write(block[:9_999_999])
    length = bad.stat().st_size
    code, text, took = repair(bad, None, out)
    bad.unlink()
    faults = (
        [text]
        if code
        else compare(whole, out, 1.0, [*CASES["avc-aac.mp4"], "-an"], 10)
    )
    if not code:
        # Decoded sound depends on the first packet, which may be left out.
        want, have = ({p[4] for p in packets(f, "a")} for f in [whole, out])
        if len(want & have) < len(want) * 0.98:
            faults.append(f"{len(want & have)} of {len(want)} packets of sound")
    return faults, [f"{length / took / 1e6:.0f} MB/s: {text}"]


GROUPS = {
    "given": (CASES, lambda n, f: recovery("given", n, f)),
    "near": (CASES, lambda n, f: recovery("near", n, f)),
    "alone": (CASES, lambda n, f: recovery("alone", n, f)),
    "search": (SEARCH, search),
    "islands": (ISLANDS, islands),
    "large": (["large"], large),
}


def group_jobs(words):
    groups = [w for w in words if w in GROUPS]
    if not groups:
        groups = [g for g in GROUPS if g != "large"]
    return [(g, name) for g in groups for name in GROUPS[g][0]]


def select_jobs(words):
    jobs = group_jobs(words)
    terms = [w for w in words if w not in GROUPS]
    if not terms:
        return jobs
    return [job for job in jobs if any(term in job[1] for term in terms)]


def missing_cases(jobs):
    register = ROOT / "data/baselines/repair.json"
    expected = json.loads(register.read_text(encoding="utf-8"))
    wanted = {(g, name) for g, names in expected.items() for name in names}
    return sorted(wanted.difference(jobs))


def available_jobs(jobs):
    probe = run(FFMPEG, "-hide_banner", "-encoders")
    probe.check_returncode()
    known = set(probe.stdout.split())
    missing = set()
    for encoder in ("libopenh264", "libkvazaar"):
        if encoder in known:
            continue
        for job in jobs:
            if encoder[3:] in job[1]:
                missing.add(job)
                print("skip", *job, f"needs {encoder}")
    return [job for job in jobs if job not in missing]


def prepare_neighbours(folder):
    record(
        folder / "other0.mp4", 7, 2, [*X264, "-preset", "slow", *AAC], "480x270"
    )
    record(folder / "other1.mp4", 8, 2, [*X265, *AAC], "320x240")


def exercise(jobs, folder, verbose):
    def work(job):
        try:
            return *job, *GROUPS[job[0]][1](job[1], folder)
        except Exception as e:
            return *job, [f"{type(e).__name__}: {e}"], []

    if any(g == "near" for g, _ in jobs):
        prepare_neighbours(folder)
    passed = 0
    with ThreadPoolExecutor(2) as pool:
        for group, name, faults, notes in pool.map(work, jobs):
            passed += not faults
            print(
                "FAIL" if faults else "ok  ",
                group, name, *faults,
                *(notes if verbose or faults else []),
                sep="  ", flush=True,
            )
    return passed


def main():
    words = [w for w in sys.argv[1:] if w != "-v"]
    requested = select_jobs(words)
    missing = [] if words else missing_cases(requested)
    for group, name in missing:
        print("FAIL missing repair case", group, name)
    if not requested:
        print("No matching repair cases")
        return 2
    jobs = available_jobs(requested)
    with tempfile.TemporaryDirectory() as folder:
        passed = exercise(jobs, pathlib.Path(folder), "-v" in sys.argv)
    total = len(requested) + len(missing)
    print(f"{passed} of {total} repaired, {total - len(jobs)} unavailable")
    if passed != len(jobs):
        return 1
    return 2 if total != len(jobs) else 0


if __name__ == "__main__":
    sys.exit(main())
