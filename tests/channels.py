#!/usr/bin/env python3
"""Compare every channel of surround sound with what FFmpeg decodes.

Each channel of the source has a tone of its own, so an exchange shows.
"""

import array
import math
import os
import pathlib
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parent.parent
# Where FFmpeg's channels stand among front, centre, low, back and side ones.
LAYOUTS = {
    "3.0": "FL FR FC",
    "quad": "FL FR SL SR",
    "5.0(side)": "FL FR FC SL SR",
    "5.0": "FL FR FC SL SR",
    "5.1(side)": "FL FR FC LFE SL SR",
    "5.1": "FL FR FC LFE SL SR",
    "7.1": "FL FR FC LFE BL BR SL SR",
}
ORDER = "FL FR FC LFE BL BR SL SR".split()
LOSSLESS = {"flac", "pcm_s16le", "pcm_s24le", "alac", "truehd", "wavpack"}
CASES = [
    ("ac3", "ac3", "3.0"),
    ("ac3", "ac3", "5.1(side)"),
    ("ac3", "mkv", "5.1(side)"),
    ("ac3", "ts", "5.0(side)"),
    ("eac3", "eac3", "5.1(side)"),
    ("eac3", "mp4", "5.1(side)"),
    ("aac", "m4a", "5.1"),
    ("aac", "aac", "5.1"),
    ("aac", "mkv", "3.0"),
    ("aac", "ts", "5.0"),
    ("libopus", "opus", "5.1"),
    ("libopus", "mkv", "7.1"),
    ("libvorbis", "ogg", "5.1"),
    ("libvorbis", "mkv", "7.1"),
    ("flac", "flac", "5.1"),
    ("flac", "mkv", "7.1"),
    ("flac", "flac", "5.1(side)"),
    ("alac", "m4a", "5.1"),
    ("pcm_s16le", "wav", "7.1"),
    ("pcm_s24le", "wav", "5.1(side)"),
    ("pcm_s16le", "mkv", "5.1"),
    ("dca", "dts", "5.1(side)"),
    ("dca", "mkv", "5.1(side)"),
]


def run(*args):
    done = subprocess.run([str(a) for a in args], capture_output=True)
    if done.returncode:
        raise SystemExit(f"{args}\n{done.stderr.decode()[-2000:]}")
    return done.stdout


def read(raw):
    out = array.array("f")
    out.frombytes(raw[: len(raw) // 4 * 4])
    return out


def _tone_source(layout, names):
    # The channel for low sound only passes low tones.
    tones = [90 if n == "LFE" else 300 + 170 * i for i, n in enumerate(names)]
    waves = "|".join(
        f"{0.1 + 0.05 * i}*sin(2*PI*{f}*t)" for i, f in enumerate(tones)
    )
    source = f"aevalsrc={waves}:s=48000:d=2:c={layout}"
    return source


def _write_tones(ffmpeg, source, codec, path):
    run(
        *ffmpeg,
        "-f",
        "lavfi",
        "-i",
        source,
        "-c:a",
        codec,
        "-strict",
        "-2",
        *(
            ["-b:a", "1411k"]
            if codec == "dca"
            else ["-b:a", "640k"]
            if "ac3" in codec
            else []
        ),
        *(["-mapping_family", "1"] if codec == "libopus" else []),
        path,
    )


def _reference(ffmpeg, codec, path):
    # Without range control, and with the exact filter for low sound of DTS.
    options = ["-drc_scale", "0"] if "ac3" in codec else ["-flags", "bitexact"]
    want = read(
        run(
            *ffmpeg,
            *options,
            "-i",
            path,
            "-f",
            "f32le",
            "-c:a",
            "pcm_f32le",
            "-",
        )
    )
    return want


def _channel_error(ours, theirs, codec):
    # Containers may begin a little apart.
    def off(shift):
        part = range(20000, 60000, 7)
        return math.sqrt(
            sum((ours[i + shift] - theirs[i]) ** 2 for i in part)
            / len(part)
        )

    shifts = [0, 256, -256, 1024, -1024, 312, -312, 2048, -2048]
    wrong = min(map(off, [0] if codec in LOSSLESS else shifts))
    return wrong


def check(tool, folder, case):
    codec, kind, layout = case
    path = folder / f"{codec}-{layout.replace('(', '-').strip(')')}.{kind}"
    names = LAYOUTS[layout].split()
    source = _tone_source(layout, names)
    ffmpeg = ["ffmpeg", "-v", "error", "-y"]
    _write_tones(ffmpeg, source, codec, path)
    want = _reference(ffmpeg, codec, path)
    got = read(run(tool, path))
    n = len(names)
    count = min(len(want) // n, len(got) // 8)
    if count < 90000:
        return f"{path.name}: only {count} samples"
    limit = 1e-4 if codec in LOSSLESS else 0.02
    for k, name in enumerate(ORDER):
        ours = got[k : count * 8 : 8]
        if name not in names:
            if any(ours):
                return f"{path.name}: {name} is not silent"
            continue
        theirs = want[names.index(name) : count * n : n]

        wrong = _channel_error(ours, theirs, codec)
        if wrong > limit:
            return f"{path.name}: {name} differs by {wrong:.4f}"
    print("ok", path.name, flush=True)


def _multichannel_source(names, layout, source):
    levels = "|".join(str(0.05 * (i + 1)) for i in range(len(names)))
    run(
        "ffmpeg",
        "-v",
        "error",
        "-y",
        "-f",
        "lavfi",
        "-i",
        f"aevalsrc={levels}:s=48000:d=5:c={layout}",
        source,
    )


def _record(folder, source, out, channels):
    settings = folder / f"{out.name}.conf/bear-player"
    settings.mkdir(parents=True)
    (settings / "settings.txt").write_text(f"channels={channels}\n")
    env = os.environ | {
        "SDL_VIDEODRIVER": "dummy",
        "SDL_AUDIODRIVER": "disk",
        "SDL_DISKAUDIOFILE": str(out),
        "XDG_CONFIG_HOME": str(settings.parent),
    }
    # Choose the device first so two devices never write to the same file.
    player = subprocess.Popen(
        [ROOT / "target/release/bear-player", source],
        env=env,
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    time.sleep(4)
    player.kill()
    player.wait()


def play(folder, channels, layout):
    """What the player sends to a device, which is a file here."""
    names = LAYOUTS[layout].split()
    source, out = (
        folder / f"play-{layout}.flac",
        folder / f"out-{layout}-{channels}",
    )
    _multichannel_source(names, layout, source)
    _record(folder, source, out, channels)
    data = read(out.read_bytes())
    row = list(data[len(data) // 2 // channels * channels :][:channels])
    level = {n: 0.8 * 0.05 * (i + 1) for i, n in enumerate(names)}
    order = {6: "FL FR FC LFE SL SR", 8: "FL FR FC LFE BL BR SL SR"}[
        channels
    ].split()
    want = [level.get(n, 0) for n in order]
    if channels == 6:
        for i, back in ((4, "BL"), (5, "BR")):
            want[i] += level.get(back, 0) * math.sqrt(0.5)
    if any(abs(a - b) > 1e-3 for a, b in zip(row, want)):
        return f"{layout} on {channels} speakers: {row} instead of {want}"
    print("ok", layout, "on", channels, "speakers", flush=True)


def main():
    run(
        "cargo",
        "build",
        "--release",
        "--locked",
        "--example",
        "channels",
        "--bin",
        "bear-player",
        "--manifest-path",
        ROOT / "Cargo.toml",
    )
    tool = ROOT / "target/release/examples/channels"
    with tempfile.TemporaryDirectory() as folder, ThreadPoolExecutor(4) as pool:
        folder = pathlib.Path(folder)
        work = [pool.submit(check, tool, folder, case) for case in CASES]
        work += [
            pool.submit(play, folder, n, layout)
            for n in (6, 8)
            for layout in ("5.1", "7.1")
        ]
        wrong = [w for w in (job.result() for job in work) if w]
    if wrong:
        sys.exit("\n".join(wrong))
    print(f"{len(CASES)} files, every channel where it belongs")


if __name__ == "__main__":
    main()
