#!/usr/bin/env python3
"""Open menus at random, move over others, choose, and switch to other programs
and back, and see whether the window always answers and the film goes on.

    python3 tests/restless.py [--seeds N] [--first N] [--seconds N]

Needs ffmpeg. Takes about a minute. File dialogs are stand-ins that take their
time, and nothing is asked over the network."""
import argparse, concurrent.futures as cf, os, pathlib, re, subprocess, sys, tempfile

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


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--seeds", type=int, default=8)
    parser.add_argument("--first", type=int, default=1)
    parser.add_argument("--seconds", type=int, default=25)
    parser.add_argument("--focus", type=int, default=0)
    args = parser.parse_args()
    build = ["cargo", "test", "--release", "--locked", "--bins", "--no-run"]
    out = subprocess.run(build, cwd=ROOT, capture_output=True, text=True, check=True).stderr
    paths = re.findall(r"\(([^()]*bear_player-[^()]*)\)", out)
    program = next(str(ROOT / p) for p in paths if "restless" in subprocess.run(
        [ROOT / p, "--list"], capture_output=True, text=True).stdout)

    def play(seed):
        with tempfile.TemporaryDirectory() as folder:
            folder = pathlib.Path(folder)
            film, tools = prepare(folder)
            drivers = {} if "BEAR_SCREEN" in os.environ else {"SDL_VIDEODRIVER": "dummy"}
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
                **drivers,
            )
            environ.pop("DBUS_SESSION_BUS_ADDRESS", None)
            run = subprocess.run([program, "restless", "--ignored", "--nocapture"], env=environ,
                                 capture_output=True, text=True)
            text = run.stdout + run.stderr
            found = re.search(r".*rounds, .*|fault: [\s\S]*?(?=\Z)|.*panicked[\s\S]*", text)
            return seed, run.returncode == 0, found.group(0)[:2500] if found else text[-600:]

    bad = 0
    with cf.ThreadPoolExecutor(4) as pool:
        for seed, good, text in pool.map(play, range(args.first, args.first + args.seeds)):
            bad += not good
            print("ok  " if good else "FAIL", f"{seed:5}", text, flush=True)
    sys.exit(bool(bad))


main()
