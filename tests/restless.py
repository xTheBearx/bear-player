#!/usr/bin/env python3
"""Open menus at random, move over others, choose, and switch to other programs
and back, and see whether the window always answers and the film goes on.

    python3 tests/restless.py [--seeds N] [--first N] [--seconds N]

Needs ffmpeg. Takes about a minute. File dialogs are stand-ins that take their
time, and nothing is asked over the network."""
import argparse
import concurrent.futures as cf
import os
import pathlib
import re
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
# Somebody looks for a file for two seconds. Then there is one, or none.
DIALOG = "#!/bin/sh\nsleep 2\n[ $(($$ % 2)) = 0 ] && echo '{film}'\nexit 0\n"
NOTHING = "#!/bin/sh\nexit 1\n"


def prepare(folder):
    film, other = folder / "film.mp4", folder / "other.mkv"
    files = ((film, "640x360", 25, 30), (other, "320x240", 24, 12))
    for path, size, rate, seconds in files:
        source = f"testsrc2=s={size}:r={rate}:d={seconds}"
        make = (
            f"-f lavfi -i {source} -f lavfi -i sine=d={seconds} "
            "-c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac"
        )
        cmd = ["ffmpeg", "-v", "error", *make.split(), path]
        subprocess.run(cmd, check=True)
    tools = folder / "tools"
    tools.mkdir()
    commands = ("zenity", "kdialog", "curl", "gio", "xdg-open")
    for name in (*commands, "update-mime-database"):
        tool = tools / name
        action = DIALOG.format(film=other) if name == "zenity" else NOTHING
        tool.write_text(action)
        tool.chmod(0o755)
    return film, tools


def build_player():
    build = ["cargo", "test", "--release", "--locked", "--bins", "--no-run"]
    out = subprocess.run(
        build, cwd=ROOT, capture_output=True, text=True, check=True
    ).stderr
    paths = re.findall(r"\(([^()]*bear_player-[^()]*)\)", out)
    for path in paths:
        binary = ROOT / path
        listing = subprocess.run([binary, "--list"], capture_output=True)
        if b"restless" in listing.stdout:
            return str(binary)
    raise RuntimeError("The desktop test binary was not built")


def environment(folder, seed, args):
    film, tools = prepare(folder)
    environ = dict(
        os.environ,
        HOME=str(folder),
        XDG_CONFIG_HOME=str(folder),
        SDL_AUDIODRIVER="dummy",
        PATH=f"{tools}:/usr/bin:/bin",
        BEAR_PLAY=str(film),
        BEAR_SEED=str(seed),
        BEAR_SECONDS=str(args.seconds),
        BEAR_FOCUS=str(args.focus),
    )
    if "BEAR_SCREEN" not in environ:
        environ["SDL_VIDEODRIVER"] = "dummy"
    environ.pop("DBUS_SESSION_BUS_ADDRESS", None)
    return environ


def play(program, seed, args):
    with tempfile.TemporaryDirectory() as name:
        environ = environment(pathlib.Path(name), seed, args)
        try:
            run = subprocess.run(
                [program, "restless", "--ignored", "--nocapture"],
                env=environ,
                capture_output=True,
                text=True,
                timeout=90 + args.seconds + args.focus,
            )
        except subprocess.TimeoutExpired:
            return seed, False, "Timed out waiting for the player to exit"
    text = run.stdout + run.stderr
    details = r"fault: [\s\S]*|.*panicked[\s\S]*"
    pattern = details if run.returncode else r".*rounds, .*"
    found = re.search(pattern, text)
    note = found.group(0)[:2500] if found else text[-600:]
    return seed, run.returncode == 0 and found is not None, note


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seeds", type=int, default=8)
    parser.add_argument("--first", type=int, default=1)
    parser.add_argument("--seconds", type=int, default=25)
    parser.add_argument("--focus", type=int, default=0)
    args = parser.parse_args()
    if args.seeds <= 0 or min(args.first, args.seconds, args.focus) < 0:
        parser.error("Supply at least one seed and nonnegative arguments")
    program = build_player()
    seeds = range(args.first, args.first + args.seeds)
    bad = 0
    with cf.ThreadPoolExecutor(4) as pool:
        runs = pool.map(lambda i: play(program, i, args), seeds)
        for seed, good, text in runs:
            bad += not good
            print("ok  " if good else "FAIL", f"{seed:5}", text, flush=True)
    return int(bool(bad))


if __name__ == "__main__":
    sys.exit(main())
