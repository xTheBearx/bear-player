"""Run isolated coverage workloads with prebuilt programs."""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests"))

MENU = (
    "desktop::decoder::tests::"
    "menu_switches_between_the_worker_and_foreground_decoder"
)
PROCESS = "engine::isolated::process_tests::"
SNAPSHOT = "desktop::exercise::snapshot::documentation_window"
FOCUS = "desktop::restless::restless"
DISPLAY = "desktop::soak::display_matrix"
MIXED = "desktop::soak::mixed::mixed_media_stress"


def check_output(run, label):
    if run.stderr:
        print(run.stderr, file=sys.stderr, flush=True)
    print(run.stdout, flush=True)
    run.check_returncode()
    if "LLVM Profile Error:" in run.stdout + run.stderr:
        raise RuntimeError(f"Profile write failed for {label}")


def exercise(binary, label, folder, env):
    minimum = 6 if label == PROCESS else 1
    command = [binary, "--ignored", "--test-threads=1"]
    if minimum == 1:
        command.append("--exact")
    command.append(label)
    print(f"Running {label}", flush=True)
    run = subprocess.run(
        command, cwd=folder, env=env, timeout=240,
        text=True, capture_output=True,
    )
    check_output(run, label)
    lines = run.stdout.splitlines()
    count = sum(
        line.startswith("test " + label) and line.endswith(" ... ok")
        for line in lines
    )
    if count < minimum:
        raise RuntimeError(f"{label} ran {count} of at least {minimum} tests")


def private_env(folder):
    env = dict(
        os.environ,
        SDL_VIDEODRIVER="dummy", SDL_AUDIODRIVER="dummy",
        HOME=str(folder), XDG_CONFIG_HOME=str(folder),
        XDG_CACHE_HOME=str(folder), XDG_DATA_HOME=str(folder),
    )
    for key in (
        "BEAR_TEST_WORKER", "BEAR_SCREEN", "DBUS_SESSION_BUS_ADDRESS",
        "SDL_RENDER_DRIVER", "BEAR_CARD",
    ):
        env.pop(key, None)
    return env


def desktop(folder, binary):
    import restless

    home = private_env(folder)
    options = SimpleNamespace(seconds=6, focus=12)
    env = restless.environment(folder, 1, options)
    keys = ("PATH", "BEAR_PLAY", "BEAR_SEED", "BEAR_SECONDS", "BEAR_FOCUS")
    home.update((key, env[key]) for key in keys)
    # The screenshot test writes to target/ in its working directory.
    (folder / "target").mkdir()
    home["BEAR_SCREENSHOT_MEDIA"] = home["BEAR_PLAY"]
    exercise(binary, SNAPSHOT, folder, home)
    png = folder / "target" / "player-dark.png"
    if not png.read_bytes().startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("The hidden SDL window was not captured")
    exercise(binary, FOCUS, folder, home)
    home["BEAR_MIXED_SECONDS"] = "4"
    exercise(binary, MIXED, folder, home)
    exercise(binary, DISPLAY, folder, private_env(folder))


def worker(folder, binary, player):
    env = private_env(folder)
    env["BEAR_TEST_WORKER"] = str(player)
    exercise(binary, PROCESS, folder, env)
    exercise(binary, MENU, folder, env)


def repair(folder, executable):
    import repair as harness
    from repair_cases import media

    media.TOOL = executable
    jobs = [
        ("given", "avc-aac.mp4"),
        ("given", "hevc-pcm.mov"),
        ("near", "avc-aac.mp4"),
        ("alone", "avc-aac.mp4"),
        ("islands", "avc-aac.ts"),
        ("islands", "jpeg-pcm.avi"),
        ("islands", "xvid-mp3.avi"),
        ("islands", "divx3-torn.avi"),
        ("islands", "avc-aac.mkv"),
        ("islands", "vp9-opus.webm"),
        ("islands", "avc-aac.flv"),
        ("islands", "mpeg2-mp2.mpg"),
        ("islands", "sound.mp3"),
        ("islands", "avc.h264"),
    ]
    # The reference-free MP4 scan is particularly expensive under LLVM.
    # Do not overlap it with another repair or relax its 200 s deadline.
    for batch in (jobs, [("islands", "avc-aac.mp4")]):
        if harness.exercise(batch, folder, True) != len(batch):
            raise RuntimeError("Incomplete or failed recovery comparisons")


def vc1(folder, rgb, seek):
    from codec_cases import advanced, field_maps, fields, vc1
    from codec_cases.reference import Reference

    class Instrumented(Reference):
        def binary(self, name):
            return {"rgb": rgb, "seek": seek}[name]

    rig = Instrumented(folder, rgb.parent)
    advanced.run(rig, vc1.run(rig))
    fields.parity(rig)
    fields.residual(rig)
    fields.intra(rig)
    field_maps.maps(rig)
    field_maps.anchors(rig)
    fields.intensity(rig)
    fields.mixed(rig)


def main():
    import coverage_partial
    import coverage_rtp

    suites = {
        "partial": coverage_partial.run, "rtp": coverage_rtp.run,
        "desktop": desktop, "worker": worker, "repair": repair, "vc1": vc1,
    }
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=suites)
    parser.add_argument("executables", type=Path, nargs="+")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Coverage requires Python assertions")
    with tempfile.TemporaryDirectory() as tmp:
        paths = [p.resolve(strict=True) for p in args.executables]
        suites[args.suite](Path(tmp), *paths)


if __name__ == "__main__":
    main()
