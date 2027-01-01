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
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from fractions import Fraction
import pathlib
import random
import shutil
import sys
import tempfile

# Keep module execution and isolated script invocation working as well.
if __package__ or sys.flags.isolated:
    sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

from repair_cases.catalog import AAC, CASES, ISLANDS, SEARCH, X264, X265
from repair_cases.islands import islands
from repair_cases.media import (
    EXTRA_CODECS, FFMPEG, ROOT, TOOL as TOOL, Encoding, boxes, cut, digest,
    encoder_for, likeness,
    packets, record, repair, run, seconds_of,
)


@dataclass(frozen=True)
class Original:
    path: pathlib.Path
    options: list
    seconds: int
    close: bool = False


def check_video(original, out, keep, frames):
    want, have = frames
    n = round(len(want) * keep)
    # Four pictures near the cut may lack their references.
    same = have[:-4] == want[: len(have) - 4]
    near = likeness(original.path, out) if original.close and not same else 0
    if not same and near < 25 or len(have) < n * 0.9 - 8:
        equal = sum(a == b for a, b in zip(want, have))
        return (
            f"{keep} v: {len(have)} of {n} pictures, "
            f"{equal} equal, {near:.0f} dB"
        )
    return None


def check_audio(original, out, keep, frames):
    want, have = frames
    # Priming is not marked in the new file. Parts may be cut off.
    if "pcm" in str(original.options):
        found = seconds_of(out, "a")
        if abs(found - original.seconds * keep) > 1:
            return f"{keep} a: {found} s of sound"
    else:
        found = len(set(want) & set(have))
        if found < len(want) * keep * 0.85 - 8:
            return f"{keep} a: {found} of {len(want)} frames"
    return None


def compare(original, out, keep):
    """What differs between a movie and the repaired part of it."""
    faults = []
    options = original.options
    for kind, check in [("v", check_video), ("a", check_audio)]:
        if f"-{kind}n" in options:
            continue
        stream = f"0:{kind}?"
        want = digest(original.path, stream)[0]
        have, errors = digest(out, stream)
        if errors:
            faults.append(f"{keep} {kind}: {errors}")
        issue = check(original, out, keep, (want, have))
        if issue:
            faults.append(issue)
    # Sound and pictures must last equally long.
    if "-vn" not in options and "-an" not in options and not faults:
        v, a = seconds_of(out, "v"), seconds_of(out, "a")
        if abs(v - a) > 0.35 + 0.02 * v:
            faults.append(f"{keep}: {v} s of pictures and {a} s of sound")
    return faults


def recovery(mode, name, folder):
    """The index is missing."""
    options = CASES[name]
    end = pathlib.Path(name).suffix
    place = folder / f"{mode}-{name}"
    place.mkdir()
    good, whole = place / f"CLIP0001{end}", folder / f"{mode}-{name}-whole{end}"
    record(whole, 2, 6, Encoding(options))
    if mode != "alone":
        record(good, 1, 3, Encoding(options))
    if mode == "near":
        for i in range(2):
            shutil.copy(folder / f"other{i}.mp4", place / f"CLIP{i + 2:04}.mp4")
    close = mode == "alone" and "yuv420p10le" in options
    original = Original(whole, options, 6, close)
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
            faults += compare(original, out, keep)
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
    record(whole, 2, seconds, Encoding(options, size, fps, rate))
    cut(whole, bad)
    code, text, took = repair(bad, None, out)
    notes = [f"{took:.1f} s: {text}"]
    if code:
        return [text], notes
    guess = "yuv420p10le" in options or "bare" in name
    faults = compare(Original(whole, options, seconds, guess), out, 1.0)
    if not faults:
        before, after = video_format(whole), video_format(out)
        # Short recordings can hide differences of a thousandth.
        if before[0] != after[0] or abs(before[1] / after[1] - 1) > 0.0015:
            faults.append(f"{after} instead of {before}")
    return faults, notes


def damage_large(whole, bad):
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


def check_large(whole, out):
    original = Original(whole, [*CASES["avc-aac.mp4"], "-an"], 10)
    faults = compare(original, out, 1.0)
    # Decoded sound depends on the first packet, which may be left out.
    want, have = ({p[4] for p in packets(f, "a")} for f in [whole, out])
    if len(want & have) < len(want) * 0.98:
        faults.append(f"{len(want & have)} of {len(want)} packets of sound")
    return faults


def large(name, folder):
    """Two gigabytes of damage around ten seconds of a movie."""
    if shutil.disk_usage(folder).free < 8 << 30:
        return ["not enough space"], []
    (folder / "large").mkdir()
    whole, bad, out = (
        folder / n
        for n in ["large-whole.mp4", "large/large.mp4", "large-out.mp4"]
    )
    record(whole, 2, 10, Encoding(CASES["avc-aac.mp4"]))
    damage_large(whole, bad)
    length = bad.stat().st_size
    code, text, took = repair(bad, None, out)
    bad.unlink()
    faults = [text] if code else check_large(whole, out)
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
    probe = run(encoder_for(EXTRA_CODECS), "-hide_banner", "-encoders")
    probe.check_returncode()
    known = set(probe.stdout.split())
    missing = set()
    for encoder in EXTRA_CODECS:
        if encoder in known:
            continue
        for job in jobs:
            if encoder[3:] in job[1]:
                missing.add(job)
                print("skip", *job, f"needs {encoder}")
    return [job for job in jobs if job not in missing]


def prepare_neighbours(folder):
    slow = Encoding([*X264, "-preset", "slow", *AAC], "480x270")
    record(folder / "other0.mp4", 7, 2, slow)
    record(folder / "other1.mp4", 8, 2, Encoding([*X265, *AAC], "320x240"))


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
