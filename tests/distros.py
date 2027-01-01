#!/usr/bin/env python3
"""Install the Linux package on old and new systems and play a film there.

    python3 tests/distros.py [--jobs N] [--screens FOLDER] [SYSTEM...]

Every system is an official Docker image, such as debian:12. Its own apt has to
find everything that the package asks for, and nothing else is installed. With
--screens, the player opens a window on this computer's Xvfb and a picture of it
is saved. Needs Docker and ffmpeg. Containers use the kernel of this computer,
so this does not show how old that may be."""
import argparse
import concurrent.futures as cf
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import time

ROOT = pathlib.Path(__file__).resolve().parents[1]
SYSTEMS = [f"ubuntu:{v}.04" for v in (16, 18, 20, 22, 24, 26)] + [
    f"debian:{v}" for v in range(8, 14)
]
SCRIPT = r"""
export DEBIAN_FRONTEND=noninteractive
rm -f /etc/apt/sources.list.d/*esm*
. /etc/os-release
if [ "$ID" = debian ] && [ "${VERSION_ID%%.*}" -le 11 ]; then
    # Debian has moved versions without support to another server.
    name=$(echo "$VERSION" | sed 's/.*(\(.*\)).*/\1/')
    safe=$name/updates
    [ "$name" = bullseye ] && safe=$name-security
    rm -f /etc/apt/sources.list.d/*
    printf 'deb [trusted=yes] http://archive.debian.org/%s main\n' \
        "debian $name" "debian-security $safe" > /etc/apt/sources.list
fi
apt-get -o Acquire::Check-Valid-Until=false update >/tmp/log 2>&1 || {
    tail -5 /tmp/log
    exit 3
}
# The first apt that installs files came with 1.1.
if ! apt-get install -qy --no-install-recommends /test/player.deb >/tmp/log 2>&1
then
    dpkg -i /test/player.deb >>/tmp/log 2>&1
    apt-get install -qyf --no-install-recommends >>/tmp/log 2>&1
fi
dpkg -s bear-player 2>/dev/null | grep -q 'Status: install ok installed' || {
    tail -5 /tmp/log; exit 4
}
echo "glibc $(ldd --version | head -1 | grep -o '[0-9.]*$')"
timeout -k 3 "$SECONDS_TO_PLAY" bear-player /test/film.mp4 2>&1 | head -5
exit $((PIPESTATUS[0] == 124 ? 0 : 5))
"""


def package_path():
    version = re.search(
        r'^version = "(.*)"', (ROOT / "Cargo.toml").read_text(), re.M
    )[1]
    arch = subprocess.check_output(
        ["dpkg", "--print-architecture"], text=True
    ).strip()
    return ROOT / f"target/release/bear-player_{version}_{arch}.deb"


def _container(folder):
    return [
        "docker",
        "run",
        "--rm",
        "--quiet",
        "--network",
        "host",
        "-v",
        f"{folder}:/test:ro",
        "-e",
        "SDL_AUDIODRIVER=dummy",
    ]


def _launch(at, folder, screenshots):
    command = _container(folder)
    screen = None
    if screenshots:
        screen = subprocess.Popen(
            ["Xvfb", f":{150 + at}", "-ac", "-screen", "0", "1100x680x24"],
            stderr=subprocess.DEVNULL,
        )
        command += [
            "-v",
            "/tmp/.X11-unix:/tmp/.X11-unix",
            "-e",
            f"DISPLAY=:{150 + at}",
            "-e",
            "SECONDS_TO_PLAY=12",
        ]
    else:
        command += [
            "-e",
            "SDL_VIDEODRIVER=dummy",
            "-e",
            "SECONDS_TO_PLAY=6",
        ]
    return command, screen


def _execute(command, system):
    return subprocess.Popen(
        [
            *command, system,
            "timeout", "-k", "5", "400", "bash", "-c", SCRIPT,
        ],
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
    )


def _run(at, system, folder, args):
    command, screen = _launch(at, folder, args.screens)
    process = _execute(command, system)
    text = ""
    for line in process.stdout:
        text += line
        if screen and line.startswith("glibc"):
            time.sleep(8)
            name = args.screens / (
                system.replace(":", "-").replace("/", "-") + ".png"
            )
            subprocess.run(
                ["import", "-window", "root", name],
                env=dict(os.environ, DISPLAY=f":{150 + at}"),
            )
    code = process.wait()
    if screen:
        screen.terminate()
    return code, " / ".join(text.strip().splitlines())


def _prepare(folder, package):
    folder.chmod(0o755)
    (folder / "player.deb").write_bytes(package.read_bytes())
    make = (
        "-f lavfi -i testsrc2=s=640x360:r=25:d=20 -f lavfi "
        "-i sine=d=20 -c:v libx264 -pix_fmt yuv420p -c:a aac"
    )
    subprocess.run(
        ["ffmpeg", "-v", "error", *make.split(), folder / "film.mp4"],
        check=True,
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("systems", nargs="*", default=SYSTEMS)
    parser.add_argument("--jobs", type=int, default=3)
    parser.add_argument("--screens", type=pathlib.Path)
    args = parser.parse_args()
    package = package_path()
    if args.screens:
        args.screens.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory() as folder:
        folder = pathlib.Path(folder)
        _prepare(folder, package)
        bad = 0
        with cf.ThreadPoolExecutor(args.jobs) as pool:
            jobs = [
                pool.submit(_run, i, s, folder, args)
                for i, s in enumerate(args.systems)
            ]
            for system, job in zip(args.systems, jobs):
                code, text = job.result()
                bad += code != 0
                print(
                    "ok  " if code == 0 else f"FAIL {code}",
                    f"{system:14}",
                    text,
                    flush=True,
                )
    sys.exit(bool(bad))


if __name__ == "__main__":
    main()
