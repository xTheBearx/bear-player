#!/usr/bin/env python3
"""Test the graphics card of this computer and save what was found.

    python3 tests/graphics.py                 everything
    python3 tests/graphics.py --card 2        only the second of several cards
    python3 tests/graphics.py FILE...         also decode these videos

Needs a desktop session, because small windows are opened for a moment, and the
tools to build the player. Nothing is downloaded and FFmpeg is not needed: the
videos are in tests/graphics, and the processor's pictures, which the other
tests compare with FFmpeg, are the reference.

The report goes to tests/results/graphics, as JSON and as Markdown. It holds the
names of the system, the processor, the cards and their drivers. It does not
hold names of users, computers or folders.
"""

import argparse
import datetime
import json
import os
import pathlib
import platform
import re
import shutil
import subprocess as sp
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
VIDEOS = ROOT / "tests/graphics"
RESULTS = ROOT / "tests/results/graphics"
WINDOWS = os.name == "nt"
TOOL = (
    ROOT
    / "target/release/examples"
    / ("hardware.exe" if WINDOWS else "hardware")
)
ENV = {
    **os.environ,
    "SDL_AUDIODRIVER": "dummy",
    "CMAKE_POLICY_VERSION_MINIMUM": "3.5",
}
for name in (
    "SDL_VIDEODRIVER",
    "SDL_RENDER_DRIVER",
    "BEAR_CARD",
    "BEAR_THREADS",
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET",
):
    ENV.pop(name, None)
RENDERERS = (
    ["direct3d", "direct3d11", "opengl"] if WINDOWS else ["opengl", "opengles2"]
)
# More than this is no rounding any more.
ROUNDING = 2


def clean(text):
    """Without folders that may hold names."""
    for path, name in ((ROOT, "."), (pathlib.Path.home(), "~")):
        for form in (
            str(path),
            str(path).replace("\\", "/"),
            str(path).replace("\\", "\\\\"),
        ):
            if len(form) > 3:
                text = text.replace(form, name)
    return text


def run(args, limit, env=None):
    """Return output and errors with a text status if the program hung."""
    try:
        p = sp.run(
            [str(a) for a in args],
            cwd=ROOT,
            env={**ENV, **(env or {})},
            stdin=sp.DEVNULL,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=limit,
        )
        return p.returncode, p.stdout, clean(p.stderr)
    except sp.TimeoutExpired as e:
        out = e.stdout or b""
        return (
            f"no answer in {limit} s",
            out if isinstance(out, str) else out.decode("utf-8", "replace"),
            "",
        )
    except OSError as e:
        return clean(str(e)), "", ""


def text(*args, limit=30):
    return run(args, limit)[1].strip()


def windows_system(info):
    def ask(name, fields):
        answer = text(
            "powershell",
            "-NoProfile",
            "-Command",
            f"@(Get-CimInstance {name} | "
            f"Select-Object {fields}) | ConvertTo-Json",
        )
        try:
            found = json.loads(answer or "[]")
        except ValueError:
            return []
        return found if isinstance(found, list) else [found]

    info["system"] = (
        " ".join(o["Caption"] for o in ask("Win32_OperatingSystem", "Caption"))
        or "Windows"
    )
    info["processor"] = " ".join(
        (o["Name"] or "").strip() for o in ask("Win32_Processor", "Name")
    )
    info["cards"] = [
        f"{o['Name']}, driver {o['DriverVersion']}"
        for o in ask("Win32_VideoController", "Name,DriverVersion")
    ]
    return info


def linux_devices(info):
    if shutil.which("lspci"):
        info["cards"] = [
            l.split(": ", 1)[1]
            for l in text("lspci").splitlines()
            if re.search(r"VGA|3D|Display", l) and ": " in l
        ]
    if shutil.which("nvidia-smi"):
        info["nvidia driver"] = text(
            "nvidia-smi",
            "--query-gpu=name,driver_version",
            "--format=csv,noheader",
        )
    if shutil.which("glxinfo"):
        info["opengl"] = [
            l.strip()
            for l in text("glxinfo", "-B").splitlines()
            if re.match(
                r"OpenGL (renderer|core profile version|version)", l.strip()
            )
        ]
    if shutil.which("vainfo"):
        status, out, errors = run(["vainfo", "--display", "drm"], 30)
        lines = [l.strip() for l in (out + errors).splitlines()]
        info["vainfo"] = [
            l
            for l in lines
            if re.search(r"Driver version|VAEntrypointVLD|error|fail", l)
        ]
    nodes = (
        sorted(pathlib.Path("/dev/dri").glob("renderD*"))
        if pathlib.Path("/dev/dri").is_dir()
        else []
    )
    info["devices"] = [
        f"{n}{'' if os.access(n, os.R_OK | os.W_OK) else ' (no permission)'}"
        for n in nodes
    ]
    return info


def system():
    """What the tests run on."""
    info = {
        "system": platform.system(),
        "version": platform.version() if WINDOWS else platform.release(),
        "machine": platform.machine(),
    }
    if WINDOWS:
        return windows_system(info)
    try:
        release = dict(
            l.split("=", 1)
            for l in pathlib.Path("/etc/os-release").read_text().splitlines()
            if "=" in l
        )
        info["system"] = release.get("PRETTY_NAME", "Linux").strip('"')
    except OSError:
        pass
    try:
        info["processor"] = re.search(
            r"model name\s*: (.*)", pathlib.Path("/proc/cpuinfo").read_text()
        )[1]
    except (OSError, TypeError):
        info["processor"] = platform.processor()
    info["session"] = os.environ.get("XDG_SESSION_TYPE", "unknown")
    return linux_devices(info)


def build():
    """Returns the desktop's test program."""
    print("Building. The first time takes several minutes.", flush=True)
    start = time.time()
    status, out, errors = run(
        [
            "cargo",
            "build",
            "--release",
            "--locked",
            "--bin",
            "bear-player",
            "--example",
            "hardware",
        ],
        3600,
    )
    if status != 0:
        sys.exit(f"{errors[-6000:]}\nThe build failed ({status}).")
    command = [
        "cargo",
        "test",
        "--release",
        "--locked",
        "--bin",
        "bear-player",
        "--no-run",
        "--message-format=json",
    ]
    status, out, errors = run(command, 3600)
    if status != 0:
        sys.exit(f"{errors[-6000:]}\nThe build of the tests failed ({status}).")
    found = None
    for line in out.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if m.get("executable") and m.get("profile", {}).get("test"):
            found = m["executable"]
    print(f"Built in {time.time() - start:.0f} s")
    return found


def colours(program, renderer):
    """Draw pictures of every kind in a window and read them back."""
    # The name of a renderer that SDL does not have is ignored without a word.
    status, out, errors = run(
        [
            program,
            "tests::transport",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ],
        180,
        {"SDL_RENDER_DRIVER": renderer},
    )
    used = re.findall(r"^(\w+) (Any|Fixed|Nothing)$", out, re.M)
    used = [u for u in used if u[0] != "software"]
    result = {
        "renderer": renderer,
        "used": used[0][0] if used else None,
        "colours": used[0][1] if used else None,
    }
    result["passed"] = status == 0 and "test result: ok. 1 passed" in out
    worst = re.findall(r"^largest.*?(\d+)", out, re.M)
    if worst:
        # The software renderer comes first.
        result["largest difference"] = int(worst[-1])
    if not result["passed"]:
        result["status"] = status
        result["errors"] = (errors + out)[-3000:]
    result["counts"] = result["used"] == renderer
    return result


def decode(path, card):
    """Use one process per video to isolate driver crashes."""
    status, out, errors = run([TOOL, path], 300, {"BEAR_CARD": str(card)})
    result = {}
    for line in out.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if "devices" not in m:
            result = m
    result["file"] = path.name
    if status != 0:
        result["error"] = f"ended with {status}"
    if errors.strip():
        result["messages"] = errors[-2000:]
    if "error" in result:
        result["verdict"] = "failed"
    elif not result.get("decoded_by_card"):
        result["verdict"] = "not by the card"
    elif result["compared_from_card"] < result["compared"] - 2:
        result["verdict"] = "partly by the card"
    else:
        result["verdict"] = "by the card"
    if result.get("largest_difference"):
        result["verdict"] += (
            ", rounding"
            if result["largest_difference"] <= ROUNDING
            else ", WRONG PICTURES"
        )
    return result


def speed(result, side):
    return (
        f"{1000 * (result['pictures'] - 1) / max(result[side], 1):.0f}"
        if side in result
        else ""
    )


def table(head, rows):
    lines = ["| " + " | ".join(head) + " |", "|" + "---|" * len(head)]
    return "\n".join(
        lines
        + [
            "| " + " | ".join(str(v).replace("|", "/") for v in r) + " |"
            for r in rows
        ]
    )


def report(r):
    parts = [
        f"# Graphics card test, {r['date']}",
        f"Commit {r['commit']}{' with changes' if r['changed'] else ''}",
    ]
    parts.append(
        "\n".join(
            f"- {k}: {'; '.join(v) if isinstance(v, list) else v}"
            for k, v in r["system"].items()
        )
    )
    parts.append("## Colours in a window")
    rows = []
    for c in r["colours"]:
        verdict = "passed" if c["passed"] else "FAILED"
        if not c["counts"]:
            verdict = f"not available, SDL took {c['used']}: {verdict}"
        rows.append(
            (
                c["renderer"],
                c["colours"] or "",
                c.get("largest difference", ""),
                verdict,
            )
        )
    parts.append(
        table(["Renderer", "Converts", "Largest difference", "Result"], rows)
    )
    parts.append("## Decoding")
    if not r["decoding"]:
        parts.append("No card that can decode was found.")
    for d in r["decoding"]:
        parts.append(f"### {d['device']}")
        rows = [
            (
                v["file"],
                v["verdict"],
                f"{v.get('compared_from_card', '')}/{v.get('compared', '')}",
                v.get("differing", ""),
                v.get("largest_difference", ""),
                speed(v, "card_ms"),
                speed(v, "processor_ms"),
                v.get("error", ""),
            )
            for v in d["videos"]
        ]
        parts.append(
            table(
                [
                    "Video",
                    "Result",
                    "From the card",
                    "Differing",
                    "Largest difference",
                    "Card, pictures/s",
                    "Processor, pictures/s",
                    "Error",
                ],
                rows,
            )
        )
    return "\n\n".join(parts) + "\n"


def check_devices(result, files, card):
    status, out, errors = run([TOOL], 120)
    first = out.splitlines()[0] if out.strip() else "{}"
    devices = json.loads(first).get("devices", [])
    if status != 0:
        result["search for devices"] = f"ended with {status}: {errors[-2000:]}"
    print(f"Cards that decode: {', '.join(devices) or 'none'}")
    for number, device in enumerate(devices, 1):
        if card not in (None, number):
            continue
        videos = []
        for f in files:
            v = decode(f, number)
            videos.append(v)
            print(
                f"{number}: {v['file']:32} {v['verdict']:32} "
                f"{speed(v, 'card_ms'):>5} pictures/s, "
                f"processor {speed(v, 'processor_ms')}",
                flush=True,
            )
        result["decoding"].append({"device": device, "videos": videos})
    return devices


def save_report(result, devices):
    RESULTS.mkdir(parents=True, exist_ok=True)
    cards = devices or result["system"].get("cards") or ["unknown"]
    os_name = "windows" if WINDOWS else "linux"
    device_names = " ".join(c.split(": ")[-1] for c in cards)
    name = (
        re.sub(
            r"[^a-z0-9]+",
            "-",
            f"{os_name} {device_names}".lower(),
        )
        .strip("-")[:90]
        .strip("-")
    )
    for ending, content in (
        ("json", json.dumps(result, indent=1, ensure_ascii=False) + "\n"),
        ("md", report(result)),
    ):
        (RESULTS / f"{name}.{ending}").write_text(
            clean(content), encoding="utf-8", newline="\n"
        )
        print(
            "Saved "
            f"{(RESULTS / f'{name}.{ending}').relative_to(ROOT).as_posix()}"
        )
    bad = [
        c["renderer"]
        for c in result["colours"]
        if c["counts"] and not c["passed"]
    ]
    bad += [
        v["file"]
        for d in result["decoding"]
        for v in d["videos"]
        if "WRONG" in v["verdict"] or "failed" in v["verdict"]
    ]
    print(f"Problems: {', '.join(bad)}" if bad else "No problems found")


def main():
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument("--card", type=int, help="number of the card, from 1")
    parser.add_argument("files", nargs="*", type=pathlib.Path)
    args = parser.parse_args()
    missing = [str(f) for f in args.files if not f.is_file()]
    if missing:
        parser.error(f"no such file: {', '.join(missing)}")
    files = sorted(VIDEOS.glob("*.*")) + [f.resolve() for f in args.files]
    program = build()
    result = {
        "date": datetime.date.today().isoformat(),
        "commit": text("git", "rev-parse", "--short", "HEAD"),
        "changed": bool(
            text("git", "status", "--porcelain", "--untracked-files=no")
        ),
        "system": system(),
        "colours": [],
        "decoding": [],
    }
    for renderer in RENDERERS:
        c = colours(program, renderer)
        result["colours"].append(c)
        print(
            f"{renderer:12} {'passed' if c['passed'] else 'FAILED'}"
            f"{'' if c['counts'] else ' (not available)'}",
            flush=True,
        )
    devices = check_devices(result, files, args.card)
    save_report(result, devices)


if __name__ == "__main__":
    main()
