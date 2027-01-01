"""Generate local A/V cues and record a human desktop playback check."""
import argparse
import datetime
import json
import math
import os
from pathlib import Path
import platform
from struct import pack
import subprocess
import sys
import tempfile

W, H, FPS, RATE = 96, 54, 20, 48000

CHECKS = {
    "stereo": (
        "Do the alternating highlights and tones "
        "coincide on the same side?"
    ),
    "views": (
        "Press 1, 2, 3 and 1. "
        "Does the moving bar continue across all views?"
    ),
    "seek": (
        "Pause, seek backwards and forwards, resume. "
        "Are the cues still synchronized?"
    ),
    "output": (
        "Switch audio output devices and back in Audio. "
        "Is sound routed correctly?"
    ),
    "tray": (
        "Use the tray to minimize and restore the "
        "window and toggle playback. Did each work?"
    ),
    "foreground": (
        "Open the network address field. Does holding "
        "Play/Pause toggle once and leave the field open?"
    ),
    "transport": (
        "Focus another app. "
        "Do physical Play/Pause and Stop each act exactly once?"
    ),
    "playlist": (
        "With another app focused, do Next and "
        "Previous switch between blue and orange?"
    ),
}


def chunk(tag, data):
    return tag + pack("<I", len(data)) + data + bytes(len(data) % 2)


def _header(frames, size, seconds):
    def stream(kind, handler, timing, fmt):
        scale, rate, count, unit = timing
        w, h = (W, H) if kind == b"vids" else (0, 0)
        header = pack("<4s4sIHH8I4h", kind, handler, 0, 0, 0, 0, scale, rate,
                      0, count, 0, 0xffffffff, unit, 0, 0, w, h)
        return chunk(
            b"LIST", b"strl" + chunk(b"strh", header) + chunk(b"strf", fmt)
        )

    main = pack("<14I", 1000000 // FPS, size * FPS + RATE * 4, 0, 0, frames,
                0, 2, size, W, H, 0, 0, 0, 0)
    video = stream(b"vids", b"DIB ", (1, FPS, frames, 0),
                   pack("<IiiHH6I", 40, W, H, 1, 24, 0, size, 0, 0, 0, 0))
    audio = stream(b"auds", bytes(4), (4, RATE * 4, seconds * RATE, 4),
                   pack("<HHIIHH", 1, 2, RATE, RATE * 4, 4, 16))
    header = chunk(b"LIST", b"hdrl" + chunk(b"avih", main) + video + audio)
    return header


def _pulses():
    count = RATE // FPS
    pulses = []
    for channel in range(2):
        tone = bytearray()
        for i in range(count):
            level = round(
                3500
                * math.sin(math.pi * i / count) ** 2
                * math.sin(2 * math.pi * (440 + 220 * channel) * i / RATE)
            )
            tone.extend(
                pack("<hh", 0, level) if channel else pack("<hh", level, 0)
            )
        pulses.append(tone)
    return count, pulses


def fixture(path, second=False, seconds=30):
    frames = seconds * FPS
    size = W * H * 3

    header = _header(frames, size, seconds)
    count, pulses = _pulses()
    background = bytes((30, 95, 160) if second else (115, 78, 15))
    movie = bytearray(b"movi")
    for i in range(frames):
        side = (i // FPS) % 2
        tick = i % FPS
        row = bytearray(background * W)
        if tick < 2:
            start = side * W // 2 * 3
            row[start : start + size // (2 * H)] = bytes((215, 215, 215)) * (
                W // 2
            )
        x = tick * (W - 3) // (FPS - 1)
        row[x*3:x*3+9] = bytes((125, 255, 150)) * 3
        movie.extend(chunk(b"00db", row * H))
        movie.extend(
            chunk(b"01wb", pulses[side] if tick == 0 else bytes(4 * count))
        )
    path.write_bytes(chunk(b"RIFF", b"AVI " + header + chunk(b"LIST", movie)))


def _arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("player", type=Path)
    parser.add_argument("report", type=Path, help="new JSON file")
    args = parser.parse_args()
    if args.report.exists():
        parser.error("Choose a new report name")
    for driver in ("SDL_VIDEODRIVER", "SDL_AUDIODRIVER"):
        if os.getenv(driver, "").lower() in ("dummy", "offscreen", "disk"):
            parser.error(f"Unset {driver} for a physical test")
    if sys.platform.startswith("linux") and not (
        os.getenv("DISPLAY") or os.getenv("WAYLAND_DISPLAY")
    ):
        parser.error("Run from a graphical desktop")
    return args


def _interview(player, checks, results):
    for key, question in checks.items():
        if player.poll() is not None:
            break
        answer = ""
        while answer not in ("y", "n", "s"):
            answer = (
                input(question + " [y/n/s to skip] ").strip().lower()
            )
        results[key] = {"y": "pass", "n": "fail", "s": "skipped"}[
            answer
        ]


def _observe(args, checks):
    results = {}
    with tempfile.TemporaryDirectory() as folder:
        paths = [Path(folder) / name for name in ("Blue.avi", "Orange.avi")]
        for i, path in enumerate(paths):
            fixture(path, bool(i))
        print(
            "Start at low volume. Enable Repeat all. Replay a clip as needed."
        )
        player = subprocess.Popen([args.player.resolve(), "--private", *paths])
        try:
            _interview(player, checks, results)
            print("Close Bear Player to finish.")
            code = player.wait()
        finally:
            if player.poll() is None:
                player.terminate()
                player.wait()
    return code, results


def main():
    args = _arguments()
    code, results = _observe(args, CHECKS)
    complete = code == 0 and all(results.get(k) == "pass" for k in CHECKS)
    report = dict(system=platform.system(), release=platform.release(),
                  utc=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                  observations=results, exit_code=code, all_passed=complete)
    with args.report.open("x", encoding="utf8") as out:
        json.dump(report, out, indent=2)
    return 0 if complete else 1


if __name__ == "__main__":
    sys.exit(main())
