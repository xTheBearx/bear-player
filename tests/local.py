#!/usr/bin/env python3
"""Run the Bear Player checks locally.

    python3 tests/local.py            everything
    python3 tests/local.py --quick    format, unit tests, build and samples
    python3 tests/local.py NAME...    only the steps whose name contains a word
    python3 tests/local.py --list     show the steps

Steps whose tools are missing are reported as skipped, not as passed. FFmpeg is
needed for the comparisons, mingw-w64 for the Windows build and Wine to run it.
"""

import os, pathlib, shutil, subprocess as sp, sys, time

import desktop_bus

ROOT = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import lint

MSRV = "1.93.0"
WINDOWS = "x86_64-pc-windows-gnu"
ARM = "aarch64-unknown-linux-gnu"
ENV = {
    **os.environ,
    "SDL_AUDIODRIVER": "dummy",
    "SDL_VIDEODRIVER": "dummy",
    "CMAKE_POLICY_VERSION_MINIMUM": "3.5",
}
PY = sys.executable


def output(*args):
    try:
        return sp.run(args, capture_output=True, text=True).stdout
    except OSError:
        return ""


def coverage_base():
    """Compare a topic to its fork point unless a base was supplied."""
    explicit = os.getenv("BEAR_COVERAGE_BASE", "").strip()
    if explicit:
        return explicit
    base = output("git", "merge-base", "HEAD", "origin/main").strip()
    if base and base != output("git", "rev-parse", "HEAD").strip():
        return base
    return None


BASE = coverage_base()
TARGETS = output("rustup", "target", "list", "--installed").split()
OLD = f"+{MSRV}" if MSRV in output("rustup", "toolchain", "list") else None
FFMPEG = None if shutil.which("ffmpeg") else "FFmpeg"
CROSS = (
    None
    if WINDOWS in TARGETS and shutil.which("x86_64-w64-mingw32-gcc")
    else f"mingw-w64 or rustup target add {WINDOWS}"
)
WINE = CROSS or (None if shutil.which("wine") else "Wine")
# Some builds of Wine crash when TMPDIR is set.
wine = {
    "CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUNNER": "env -u TMPDIR wine",
    "WINEDEBUG": "-all",
}
docker_version = output("docker", "info", "--format", "{{.ServerVersion}}")
DOCKER = (
    None
    if docker_version.strip() and OLD
    else f"Docker and Rust {MSRV}"
)
# Name, command, what is missing, part of the quick run, further environment.
ISOLATED = (
    "cargo build --locked --release --bin bear-player && "
    'BEAR_TEST_WORKER="$(realpath '
    '"${CARGO_TARGET_DIR:-target}/release/bear-player")" '
    "cargo test --release --locked --bin bear-player -- "
    "--ignored --test-threads=1 isolated::process_tests desktop::decoder::tests"
)
DESIGN = pathlib.Path(os.getenv("BEAR_DESIGN", ROOT.parent / "bear-design"))
STEPS = [
    (
        "quality tests",
        [PY, "-m", "unittest", "discover", "-s", "tests", "-p", "test_*.py"],
        None,
        True,
        {},
    ),
    ("code map", [PY, "tools/code_map.py"], None, True, {}),
    ("notices", [PY, "packaging/notices.py", "--check"], None, False, {}),
    (
        "icons",
        ["sh", "packaging/icons.sh", "--check"],
        next((tool for tool in ("sh", "magick", "inkscape")
              if not shutil.which(tool)), None),
        False,
        {},
    ),
    (
        "API docs",
        ["cargo", "rustdoc", "--locked", "--lib", "--", "-D", "missing_docs"],
        None,
        False,
        {},
    ),
    (
        "source standard",
        [PY, "tools/quality.py", str(DESIGN), "--raw"],
        None if (DESIGN / "tools/check_standard.py").is_file()
        else "Bear Design checkout (set BEAR_DESIGN)",
        False,
        {},
    ),
    (
        "lint",
        [PY, "tools/lint.py", "--raw"],
        None if lint.command() else lint.INSTALL,
        False,
        {},
    ),
    ("format", ["cargo", "fmt", "--check"], None, True, {}),
    # Without optimization as in the release workflow, where functions need
    # far more of the stack.
    (
        "plain tests",
        ["cargo", *([OLD] if OLD else []), "test", "--locked"],
        None,
        True,
        {},
    ),
    (
        "tests",
        ["cargo", *([OLD] if OLD else []), "test", "--locked", "--release"],
        None,
        True,
        {},
    ),
    (
        "release build",
        ["cargo", "build", "--release", "--locked", "--bins", "--examples"],
        None,
        True,
        {},
    ),
    (
        "isolated playback",
        ["bash", "-c", ISOLATED],
        None if sys.platform == "linux" else "Linux",
        True,
        {},
    ),
    ("PCM reference", [PY, "tests/pcm_reference.py"], None, True, {}),
    ("codec survey", [PY, "tests/compat.py"], FFMPEG, False, {}),
    ("lossless", [PY, "tests/lossless.py"], FFMPEG, True, {}),
    ("partial files", [PY, "tests/partial.py"], FFMPEG, False, {}),
    ("repair", [PY, "tests/repair.py"], FFMPEG, False, {}),
    ("repair depth", [PY, "tests/repair_depth.py"], FFMPEG, True, {}),
    ("repair packets", [PY, "tests/repair_packets.py"], FFMPEG, True, {}),
    ("repair options", [PY, "tests/repair_options.py"], FFMPEG, True, {}),
    ("hostile files", [PY, "tests/hostile.py"], None, True, {}),
    ("matrix", [PY, "tests/matrix.py"], FFMPEG, False, {}),
    ("synchronization", [PY, "tests/sync.py"], FFMPEG, False, {}),
    ("network", [PY, "tests/network.py"], FFMPEG, False, {}),
    ("quick start", [PY, "tests/quick.py"], FFMPEG, False, {}),
    ("stumble", [PY, "tests/stumble.py"], FFMPEG, False, {}),
    ("restless", [PY, "tests/restless.py"], FFMPEG, False, {}),
    ("codecs", [PY, "tests/codecs.py"], FFMPEG, False, {}),
    (
        "desktop bus",
        [
            "bash", "-c",
            "cargo build --locked && dbus-run-session -- bash tests/mpris.sh",
        ],
        desktop_bus.missing(),
        False,
        {},
    ),
    ("linux package", ["packaging/linux-old.sh"], DOCKER, False, {}),
    ("linux systems", [PY, "tests/distros.py"], DOCKER or FFMPEG, False, {}),
    (
        "arm",
        ["cargo", "check", "--locked", "--lib", "--target", ARM],
        None if ARM in TARGETS else f"rustup target add {ARM}",
        False,
        {},
    ),
    (
        "windows build",
        ["cargo", "build", "--release", "--locked", "--target", WINDOWS],
        CROSS,
        False,
        {},
    ),
    (
        "windows plain",
        ["cargo", "test", "--locked", "--target", WINDOWS],
        WINE,
        False,
        wine,
    ),
    (
        "windows tests",
        [
            "cargo", "test", "--release", "--locked", "--lib",
            "--target", WINDOWS,
        ],
        WINE,
        False,
        wine,
    ),
    (
        "line coverage",
        [
            PY, "tools/coverage.py", "--base", BASE or "<base>",
            "--json", "target/local/coverage.json",
            "--measurements", "target/local/measurements.json",
        ],
        None if BASE else "the revision to compare (set BEAR_COVERAGE_BASE)",
        False,
        {},
    ),
]


def selected(words, quick):
    available = [s for s in STEPS if s[3]] if quick else list(STEPS)
    return match_steps(available, words)


def match_steps(steps, words):
    """Keep declared order and reject a partial match of the filter list."""
    if not words:
        return steps
    names = set()
    for word in words:
        matched = {s[0] for s in steps if word in s[0]}
        if not matched:
            return []
        names.update(matched)
    return [s for s in steps if s[0] in names]


def prerequisite(step):
    name, _, missing, _, _ = step
    if not OLD and name in ("plain tests", "tests"):
        return f"Rust {MSRV}"
    return missing


def run_step(step, logs):
    name, command, _, _, more = step
    missing = prerequisite(step)
    if missing:
        return "skipped", name, f"needs {missing}"
    print(f"{name} …", flush=True)
    log = logs / (name.replace(" ", "-") + ".txt")
    began = time.monotonic()
    with log.open("w") as stream:
        try:
            code = sp.run(
                command, cwd=ROOT, env={**ENV, **more},
                stdout=stream, stderr=sp.STDOUT,
            ).returncode
        except OSError as exc:
            print(exc, file=stream)
            code = 1
    note = f"{time.monotonic() - began:.0f} s"
    if code:
        note += f", see {log}"
        print("\n".join(log.read_text(errors="replace").splitlines()[-15:]))
    return "FAILED" if code else "passed", name, note


def summary(results):
    print()
    for state, name, note in results:
        print(f"{state:8} {name:16} {note}")
    if any(state == "FAILED" for state, _, _ in results):
        return 1
    return 2 if any(state == "skipped" for state, _, _ in results) else 0


def main():
    words = [a for a in sys.argv[1:] if not a.startswith("-")]
    chosen = selected(words, "--quick" in sys.argv)
    if not chosen:
        print("No matching check for one or more filters")
        return 2
    if "--list" in sys.argv:
        for step in chosen:
            missing = prerequisite(step)
            note = f"   (needs {missing})" if missing else ""
            print(f"{step[0]:16} {' '.join(step[1])}{note}")
        return 0
    logs = ROOT / "target/local"
    logs.mkdir(parents=True, exist_ok=True)
    return summary([run_step(step, logs) for step in chosen])


if __name__ == "__main__":
    sys.exit(main())
