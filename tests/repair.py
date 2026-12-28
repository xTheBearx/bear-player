#!/usr/bin/env python3
"""Rebuild the lost index of movies and compare them with the originals.

Usage: python3 tests/repair.py [WORD...]

Two recordings are made with the same settings. The index is cut off the
second, which is then repaired after the pattern of the first. The repaired
file must decode to the same pictures and sound with FFmpeg.
"""
import pathlib, shutil, struct, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOL = ROOT / "target/release/examples/repair"
X264 = ["-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p"]
AAC = ["-c:a", "aac"]
CASES = {
    "avc-aac.mp4": [*X264, *AAC],
    "avc-mono.mp4": [*X264, *AAC, "-ac", "1"],
    "avc-bframes.mov": [*X264, "-bf", "4", "-x264-params", "b-pyramid=normal:ref=4:slices=3", *AAC, "-ac", "6"],
    "avc-fields.mp4": [*X264, "-flags", "+ildct+ilme", "-x264-params", "interlaced=1", *AAC],
    "avc-pcm.mov": [*X264, "-bf", "0", "-c:a", "pcm_s16le"],
    "avc-pcm24.mov": [*X264, "-c:a", "pcm_s24be", "-ac", "2"],
    "avc-alac.mov": [*X264, "-c:a", "alac"],
    "avc-mp3.mp4": [*X264, "-c:a", "libmp3lame"],
    "avc-ac3.mp4": [*X264, "-c:a", "ac3"],
    "avc-silent.mp4": [*X264, "-an"],
    "avc-timecode.mov": [*X264, "-timecode", "01:00:00:00", *AAC],
    "hevc-aac.mp4": ["-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-x265-params", "log-level=error", *AAC],
    "hevc-pcm.mov": ["-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le", "-x265-params", "log-level=error:bframes=3", "-c:a", "pcm_s16le"],
    "prores-pcm.mov": ["-c:v", "prores_ks", "-profile:v", "1", "-c:a", "pcm_s16le"],
    "jpeg-pcm.mov": ["-c:v", "mjpeg", "-q:v", "5", "-pix_fmt", "yuvj420p", "-c:a", "pcm_s16le"],
    "aac.m4a": ["-vn", *AAC],
    "alac.m4a": ["-vn", "-c:a", "alac"],
}


def run(*command):
    r = subprocess.run([str(c) for c in command], capture_output=True, text=True)
    return r


def record(path, seed, seconds, options):
    r = run("ffmpeg", "-nostdin", "-v", "error", "-y",
            "-f", "lavfi", "-i", f"testsrc2=s=640x360:r=30:d={seconds},rotate={seed}*0.1,noise=alls=6:all_seed={seed}",
            "-f", "lavfi", "-i", f"anoisesrc=r=48000:a=0.2:seed={seed}:d={seconds},aformat=channel_layouts=stereo",
            *options, path)
    assert r.returncode == 0, r.stderr


def digest(path, stream):
    r = run("ffmpeg", "-nostdin", "-v", "error", "-flags", "+bitexact", "-i", path, "-map", stream,
            "-fps_mode", "passthrough", "-f", "framehash", "-hash", "crc32", "-")
    rows = [l.split(",") for l in r.stdout.splitlines() if l and l[0] != "#"]
    return [x[-1].strip() for x in rows], r.stderr.strip()[:200]


def cut(source, target, keep=1.0):
    """Remove the index, as after a crash of the camera."""
    data = source.read_bytes()
    pos = 0
    while pos < len(data):
        size, kind = struct.unpack(">I4s", data[pos:pos + 8])
        if kind == b"moov":
            break
        if kind == b"mdat":
            place = pos
        pos += size
    data = bytearray(data[:pos])
    data[place:place + 4] = bytes(4)
    target.write_bytes(data[:int(place + (len(data) - place) * keep)])


def check(name, folder):
    options = CASES[name]
    end = pathlib.Path(name).suffix
    good, whole, bad = (folder / f"{name}-{n}{end}" for n in ["good", "whole", "bad"])
    record(good, 1, 3, options)
    record(whole, 2, 6, options)
    faults = []
    for keep in [1.0, 0.6]:
        cut(whole, bad, keep)
        out = folder / f"{name}-{keep}{end}"
        r = run(TOOL, bad, good, out)
        if r.returncode:
            faults.append(f"{keep}: {r.stdout.strip()} {r.stderr[-200:]}")
            continue
        for stream in ["0:v?", "0:a?"]:
            kind = stream[2]
            if f"-{kind}n" in options:
                continue
            (want, _), (have, errors) = digest(whole, stream), digest(out, stream)
            if errors:
                faults.append(f"{keep} {kind}: {errors}")
            # Priming is not marked in the new file. Parts may be cut off.
            if kind == "v":
                n = round(len(want) * keep)
                # The last ones may lack their references.
                if have[:-4] != want[:len(have) - 4] or len(have) < n * 0.9 - 8:
                    same = sum(a == b for a, b in zip(want, have))
                    faults.append(f"{keep} v: {len(have)} of {n} pictures, {same} equal")
            else:
                found = len(set(want) & set(have))
                if name.split("-")[-1][:3] == "pcm":
                    seconds = float(run("ffprobe", "-v", "error", "-select_streams", "a", "-show_entries",
                                        "stream=duration", "-of", "csv=p=0", out).stdout or 0)
                    if abs(seconds - 6 * keep) > 1:
                        faults.append(f"{keep} a: {seconds} s of sound")
                elif found < len(want) * keep * 0.85 - 8:
                    faults.append(f"{keep} a: {found} of {len(want)} frames")
    return name, faults


def main():
    names = [n for n in CASES if len(sys.argv) < 2 or any(w in n for w in sys.argv[1:])]
    folder = pathlib.Path(tempfile.mkdtemp())
    failed = 0
    try:
        with ThreadPoolExecutor(3) as pool:
            for name, faults in pool.map(lambda n: check(n, folder), names):
                failed += bool(faults)
                print("FAIL" if faults else "ok  ", name, *faults, sep="  ", flush=True)
    finally:
        shutil.rmtree(folder)
    print(f"{len(names) - failed} of {len(names)} repaired")
    sys.exit(failed > 0)


main()
