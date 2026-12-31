"""Recover disconnected regions and compare packet order and timing."""

from dataclasses import dataclass
import pathlib
import random

from .catalog import BLIND, ISLANDS
from .media import (
    FFMPEG, Encoding, boxes, packets, pictures, record, repair, run,
)


@dataclass
class Damage:
    data: bytes
    places: list
    span: int

    def share(self):
        return sum(b - a for a, b in self.places) / self.span


@dataclass
class Reference:
    shown: list
    sound: dict
    expected: int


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


def media_limits(data, stale, end):
    limits = [0, len(data)]
    if end in (".mp4", ".mov"):
        media = next((p, n) for k, p, n in boxes(data) if k == b"mdat")
        limits = [media[0] + 16, sum(media)]
        i, n = next((p, n) for k, p, n in boxes(stale) if k == b"mdat")
        stale = stale[i + 16 : i + n]
    return limits, stale


def prefix(name, data, rng):
    # Always draw first, even for forced headers. The following noise and
    # boundaries depend on the seeded generator being in the same state.
    damaged = b"" if rng.random() < 0.5 else data[:300]
    if "-front" in name:
        damaged = data[: data.index(b"movi") + 4]
    elif name in BLIND:
        damaged = b""
    elif "-torn" in name:
        # The description of the sound is lost.
        damaged = data[:300]
    return damaged


def damaged_islands(name, whole, other, rng):
    options = ISLANDS[name]
    end = pathlib.Path(name).suffix
    data, stale = whole.read_bytes(), other.read_bytes()
    limits, stale = media_limits(data, stale, end)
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
    damaged = prefix(name, data, rng)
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
    return Damage(damaged, places, n)


def recoverable_frames(source, places):
    expected = 0
    for a, b in places:
        inside = [
            p
            for p in source
            if p[2] is not None and a <= p[2] < b - p[1] * 1.1 - 400
        ]
        keys = [i for i, p in enumerate(inside) if p[3]]
        expected += len(inside) - keys[0] if keys else 0
    return expected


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
    return Reference(shown, sound, recoverable_frames(source, places))


def check_packets(out, sound, share, label):
    have = [p[4] for p in packets(out, "a")]
    wrong = sum(h not in sound for h in have)
    if wrong > 6 or not 0.9 < len(have) / len(sound) / share < 1.05:
        return (
            f"{label}: {len(have)} of {len(sound) * share:.0f} packets, "
            f"{wrong} wrong"
        )
    return None


def check_pictures(out, reference, places, label):
    shown, expected = reference.shown, reference.expected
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


def check_timing(out, samples, label, options):
    damage, reference = samples
    faults, times, count, wrong = check_pictures(
        out, reference, damage.places, label
    )
    shifts = sound_shifts(out, reference.sound, times)
    notes = []
    if shifts:
        low, high = shifts[len(shifts) // 20], shifts[-1 - len(shifts) // 20]
        if max(abs(low), abs(high)) > 0.08:
            faults.append(f"{label}: sound is off by {low:.3f} to {high:.3f} s")
        notes.append(
            f"{label}: {count} of {reference.expected} pictures, "
            f"{wrong} wrong, sound off by {shifts[len(shifts) // 2]:.3f} s"
        )
    elif "pcm" not in str(options) and "-an" not in options:
        faults.append(f"{label}: no sound")
    return faults, notes


def verify_output(name, out, samples, label):
    damage, reference = samples
    options = ISLANDS[name]
    if "-vn" in options:
        issue = check_packets(out, reference.sound, damage.share(), label)
        return ([issue] if issue else []), []
    return check_timing(out, samples, label, options)


def try_repair(name, folder, samples, healthy):
    label = "given" if healthy else "alone"
    end = pathlib.Path(name).suffix
    place = folder / f"i-{name}-{label}"
    place.mkdir()
    bad, out = place / f"bad{end}", place / f"out{end}"
    bad.write_bytes(samples[0].data)
    code, text, took = repair(bad, healthy, out)
    bad.unlink()
    notes = [f"{label}: {took:.1f} s: {text}"]
    if name in BLIND and not healthy:
        if code and "healthy file" in text:
            return [], notes
        return [f"{label}: {text}"], notes
    if code:
        return [f"{label}: {text}"], notes
    if not out.exists():
        out = next(p for p in place.iterdir() if p.stem.startswith("out"))
    faults, results = verify_output(name, out, samples, label)
    return faults, notes + results


def islands(name, folder):
    """Short stretches between other data."""
    options = ISLANDS[name]
    end = pathlib.Path(name).suffix
    rng = random.Random(name)
    whole, other, good = (
        folder / f"i-{name}-{n}{end}" for n in ["whole", "other", "good"]
    )
    record(whole, 2, 20, Encoding(options))
    record(other, 5, 6, Encoding(options, "480x270", 25))
    record(good, 1, 3, Encoding(options))
    damage = damaged_islands(name, whole, other, rng)
    reference = island_reference(name, whole, folder, damage.places)
    faults, notes = [], []
    for healthy in [None, good]:
        errors, report = try_repair(name, folder, (damage, reference), healthy)
        faults.extend(errors)
        notes.extend(report)
    return faults, notes
