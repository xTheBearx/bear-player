#!/usr/bin/env python3
"""Compare decoded pictures bit for bit with FFmpeg.

Usage: python3 tests/conform.py [--json FILE] [--jobs N] [--ffmpeg PROGRAM] PATH...

Each PATH is a stream or a directory of streams, such as a local copy of the
JVT, JCT-VC, libvpx or Argon conformance suites. Streams are never stored in
the repository. FFmpeg digests are cached beside the build output. H.266 needs
FFmpeg 7.1 or later, which BEAR_FFMPEG can name as well.
"""

import argparse, collections, concurrent.futures, hashlib, json, os, pathlib, subprocess, sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOL = ROOT / "target/release/examples/conform"
CACHE = ROOT / "target/conform"
FFMPEG = os.environ.get("BEAR_FFMPEG", "ffmpeg")
SKIP = {".md5", ".txt", ".pcm", ".wav", ".yuv", ".s16", ".sw", ".sh", ".f32"}
# Codecs for which FFmpeg has faster code that rounds in other ways.
LOOSE = {
    "mpeg4",
    "h263",
    "h263p",
    "h263i",
    "flv1",
    "msmpeg4v1",
    "msmpeg4v2",
    "msmpeg4v3",
    "wmv1",
    "wmv2",
    "vp6",
    "vp6f",
    "vp6a",
}


def reference(path):
    codec = subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "default=nw=1:nk=1",
            path,
        ],
        capture_output=True,
        text=True,
    ).stdout.split()
    exact = bool(LOOSE & set(codec))
    # Versions of FFmpeg differ in what they can decode.
    tool = "" if FFMPEG == "ffmpeg" else FFMPEG
    key = hashlib.sha256(
        (b"opaque" if "vp6a" in codec else b"exact" if exact else b"unrotated")
        + f"{tool}{path}:{path.stat().st_size}".encode()
    ).hexdigest()[:20]
    saved = CACHE / key
    if saved.exists():
        return saved.read_text().split()
    # Alpha is not decoded here.
    form = subprocess.run(
        [
            "ffprobe",
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=pix_fmt",
            "-of",
            "csv=p=0",
            path,
        ],
        capture_output=True,
        text=True,
    ).stdout.split()
    form = form[0].strip(",") if form else ""
    plain = form.replace("yuva", "yuv").replace("gbrap", "gbrp")
    # Without the flag FFmpeg rounds odd cropping to aligned addresses.
    out = subprocess.run(
        [
            FFMPEG,
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-flags",
            "unaligned" + "+bitexact" * exact,
            "-noautorotate",
            "-i",
            path,
            "-map",
            "0:v:0",
            *(["-pix_fmt", plain] if plain != form else []),
            "-fps_mode",
            "passthrough",
            "-noautoscale",
            "-f",
            "framehash",
            "-hash",
            "sha256",
            "-",
        ],
        capture_output=True,
        text=True,
    )
    rows = [
        l.split(",")[-1].strip()[:16]
        for l in out.stdout.splitlines()
        if l and l[0] != "#"
    ]
    CACHE.mkdir(parents=True, exist_ok=True)
    saved.write_text("\n".join(rows))
    return rows


def check(path):
    want = reference(path)
    try:
        run = subprocess.run(
            [TOOL, path], capture_output=True, text=True, timeout=300
        )
    except subprocess.TimeoutExpired:
        return path, "timeout", 0, len(want)
    lines = run.stdout.splitlines()
    error = next((l for l in lines if l.startswith("error")), None)
    if run.returncode:
        error = "crash: " + run.stderr.strip().splitlines()[0][:160]
    have = [l.split()[0] for l in lines if not l.startswith("error")]
    same = sum(a == b for a, b in zip(want, have))
    if not error and want == have:
        return path, None, same, len(want)
    # Players may show pictures that a stream asks to discard at a random access.
    rest = iter(have)
    if not error and want and all(any(a == b for b in rest) for a in want):
        return path, None, len(want), len(want)
    if not error:
        first = next(
            (i for i, (a, b) in enumerate(zip(want, have)) if a != b),
            min(len(want), len(have)),
        )
        extra = sum(
            (collections.Counter(want) & collections.Counter(have)).values()
        )
        error = f"{len(have)} pictures, first difference {first}, {extra} match in any order"
    return path, error, same, len(want)


def main():
    global FFMPEG
    p = argparse.ArgumentParser()
    p.add_argument("paths", nargs="+", type=pathlib.Path)
    p.add_argument("--json")
    p.add_argument("--jobs", type=int, default=os.cpu_count())
    p.add_argument("--ffmpeg", default=FFMPEG)
    a = p.parse_args()
    FFMPEG = a.ffmpeg
    files = []
    for path in a.paths:
        files += (
            sorted(f for f in path.rglob("*") if f.is_file())
            if path.is_dir()
            else [path]
        )
    files = [f.resolve() for f in files if f.suffix.lower() not in SKIP]
    good, rows = 0, {}
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        for path, error, same, total in pool.map(check, files):
            good += error is None
            rows[path.name] = {"error": error, "same": same, "total": total}
            if error:
                print(f"FAIL {path.name}: {same}/{total} {error}", flush=True)
    print(f"{good} of {len(files)} streams match")
    if a.json:
        pathlib.Path(a.json).write_text(json.dumps(rows, indent=1))
    sys.exit(good != len(files))


if __name__ == "__main__":
    main()
