#!/usr/bin/env python3
"""Play difficult Matroska files on a player that stumbles, and see whether it
ever stands still. Needs ffmpeg. Takes about a minute."""
import concurrent.futures as cf
import os
import pathlib
import random
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
X264 = "-c:v libx264 -preset ultrafast -pix_fmt yuv420p"
SRC = (
    "-f lavfi -i testsrc2=s={s}:r={r}:d={d} -f lavfi -i sine=f=440:r={a}:d={l}"
)


def source(s="320x180", r=24, d=6, a=48000):
    video, audio = d if isinstance(d, tuple) else (d, d)
    return SRC.format(s=s, r=r, d=video, a=a, l=audio)


JOBS = {
    "plain": f"{source()} {X264} -bf 3 -c:a aac",
    "slow": f"{source(r=5)} {X264} -c:a flac",
    "high-rate": f"{source(r=10, a=192000)} {X264} -c:a pcm_s24le",
    "seconds": f"{source(r=1, a=96000)} {X264} -c:a flac",
    "uneven": (
        f"{source(r=30)} -vf select='not(mod(n\\,7))+lt(mod(n\\,40)\\,6)' "
        f"-fps_mode vfr {X264} -bf 2 -c:a ac3"
    ),
    "same-time": (
        f"{source()} {X264} -bf 0 "
        "-bsf:v setts=ts=floor(N/2)*2/24/TB -c:a aac"
    ),
    "sound-ends": f"{source(d=(6, 2))} {X264} -c:a libopus",
    "picture-ends": f"{source(d=(2, 6))} {X264} -c:a libopus",
    "sound-later": (
        "-f lavfi -i testsrc2=s=320x180:r=24:d=6 "
        f"-itsoffset 2 -f lavfi -i sine=d=4 {X264} -c:a aac"
    ),
    "large": f"{source(s='3840x2160', d=3)} {X264} -c:a ac3",
    "heavy": (
        f"{source(s='3840x2160', r=60, d=3, a=96000)} -c:v libx265 "
        "-preset ultrafast -x265-params log-level=error -c:a flac"
    ),
    "vp9": (
        f"{source()} -c:v libvpx-vp9 -deadline realtime "
        "-cpu-used 8 -c:a libopus"
    ),
    "hevc": (
        f"{source()} -c:v libx265 -preset ultrafast "
        "-x265-params log-level=error -c:a aac"
    ),
    "damaged": f"{source()} {X264} -g 12 -c:a aac",
    "scrambled": (
        f"{source()} -c:v libx265 -preset ultrafast "
        "-x265-params log-level=error -c:a ac3"
    ),
    "cut-off": f"{source()} {X264} -c:a aac",
}


def harm(name, path):
    """Spoil the middle of a file, a bit here and there, or its end."""
    data = bytearray(path.read_bytes())
    size = len(data)
    chance = random.Random(7)
    if name == "damaged":
        data[size // 3 : size // 2] = chance.randbytes(size // 2 - size // 3)
    elif name == "scrambled":
        for _ in range(60):
            data[chance.randrange(size // 10, size)] ^= 1 << chance.randrange(8)
    elif name == "cut-off":
        del data[size * 2 // 3 :]
    path.write_bytes(data)


def _build_runner():
    build = ["cargo", "test", "--release", "--locked", "--bins", "--no-run"]
    out = subprocess.run(
        build, cwd=ROOT, capture_output=True, text=True, check=True
    ).stderr
    # Only the program with a window holds the test.
    paths = re.findall(r"\(([^()]*bear_player-[^()]*)\)", out)
    program = next(
        str(ROOT / p)
        for p in paths
        if "keeps_playing"
        in subprocess.run(
            [ROOT / p, "--list"], capture_output=True, text=True
        ).stdout
    )
    return program


def _play(name, folder, program, environ):
    path = pathlib.Path(folder, name + ".mkv")
    command = [
        "ffmpeg",
        "-v",
        "error",
        "-y",
        *JOBS[name].replace("'", "").split(),
        path,
    ]
    subprocess.run(command, check=True)
    harm(name, path)
    test = [program, "keeps_playing", "--ignored", "--nocapture"]
    run = subprocess.run(
        test,
        env=dict(environ, BEAR_PLAY=str(path)),
        capture_output=True,
        text=True,
    )
    text = run.stdout + run.stderr
    found = re.search(
        r".*rounds of.*|stands still.*|.*panicked.*\n.*", text
    )
    return (
        name,
        run.returncode == 0,
        found.group(0) if found else text[-400:],
    )


def main():
    program = _build_runner()
    environ = dict(os.environ, SDL_VIDEODRIVER="dummy", SDL_AUDIODRIVER="dummy")
    wanted = sys.argv[1:] or list(JOBS)
    with tempfile.TemporaryDirectory() as folder:
        def play(name):
            return _play(name, folder, program, environ)

        bad = 0
        with cf.ThreadPoolExecutor(4) as pool:
            for name, good, text in pool.map(play, wanted):
                bad += not good
                print(
                    "ok  " if good else "FAIL",
                    f"{name:13}",
                    text.replace("\n", " "),
                    flush=True,
                )
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
