"""Run a native upgrade on a clean hosted runner and bind the test receipt."""

import json
import os
import platform
import shutil
import subprocess
import tempfile
import urllib.request
from pathlib import Path

import release

PREVIOUS = "0.6.7"
DIGESTS = {
    "windows-x64":
        "f851f4de4a5b3c5be7ac09da7fbbf44c3014c35f011c72e937181a859c733d80",
    "linux-amd64":
        "90493bc7afead71f8c2df4ee3b03bf70ad1ebb163213dc24b3b8c4c2343836b9",
    "linux-arm64":
        "97c89060e2037cdc0d51af5f2acecfbd9140017c7564199f23d2f68977119190",
}


def native_target():
    targets = {
        ("Windows", "amd64"): "windows-x64",
        ("Linux", "x86_64"): "linux-amd64",
        ("Linux", "aarch64"): "linux-arm64",
    }
    return targets[platform.system(), platform.machine().lower()]


def previous_file(folder, target):
    name = release.installers(PREVIOUS)[target]
    path = folder / name
    base = "https://github.com/xTheBearx/bear-player/releases/download"
    url = f"{base}/v{PREVIOUS}/{name}"
    with urllib.request.urlopen(url, timeout=120) as stream:
        with path.open("xb") as f:
            shutil.copyfileobj(stream, f)
    if release.digest(path) != DIGESTS[target]:
        raise ValueError(f"Unexpected v{PREVIOUS} installer for {target}")
    return path


def run_tests(target, value, setup):
    initial = release.digest(setup)
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = previous_file(folder, target)
        if target == "windows-x64":
            command = ["pwsh", "-NoProfile", "-NonInteractive", "-File",
                       "tests/upgrade.ps1"]
            sample = folder / "sample.y4m"
            head = b"YUV4MPEG2 W16 H16 F10:1 C420\n"
            frame = b"FRAME\n" + bytes([128]) * 384
            sample.write_bytes(head + frame * 600)
        else:
            command = ["bash", "tests/upgrade.sh"]
        args = [old, setup, PREVIOUS, value]
        if target == "windows-x64":
            args.append(sample)
        subprocess.run([*command, *args], check=True, timeout=600)
    if initial != release.digest(setup):
        raise ValueError("Installer changed during native test")
    return initial


def main():
    commit = release.git("rev-parse", "HEAD")
    version = release.version(release.ROOT)
    if (os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.environ.get("GITHUB_EVENT_NAME") != "push"
            or os.environ.get("GITHUB_SHA") != commit
            or os.environ.get("GITHUB_REF") != f"refs/tags/v{version}"):
        raise SystemExit("Native installation requires a clean tag runner")
    target = native_target()
    setup = Path("installers").resolve() / release.installers(version)[target]
    sha = run_tests(target, version, setup)
    receipt = {
        "tag": f"v{version}", "commit": commit,
        "platform": target, "system": platform.platform(),
        "previous_version": PREVIOUS, "sha256": sha,
        **dict.fromkeys(release.STEPS, "pass"),
    }
    folder = Path("receipts")
    folder.mkdir()
    (folder / f"{target}.json").write_text(json.dumps(receipt), "utf8")
    print(json.dumps(receipt, indent=2))


if __name__ == "__main__":
    main()
