"""Measure the existing loopback RTP and RTSP video checks without a build."""

import os
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlsplit


def _exercise(binary, root, env, timeout):
    url = urlsplit(env["BEAR_RTP"])
    if url.hostname != "127.0.0.1" or url.scheme not in ("rtp", "rtsp"):
        raise ValueError("RTP coverage requires a loopback stream")
    label = "engine::tests::video_rtp"
    result = subprocess.run(
        [binary, "--ignored", "--exact", label],
        cwd=root, env=env, timeout=timeout,
        text=True, capture_output=True,
    )
    print(result.stdout, result.stderr, flush=True)
    result.check_returncode()
    if "LLVM Profile Error:" in result.stdout + result.stderr:
        raise RuntimeError("RTP profile write failed")
    if result.stdout.splitlines().count(f"test {label} ... ok") != 1:
        raise RuntimeError(f"Expected one successful {label} test")
    return url.scheme, int(env["BEAR_DUAL"])


def run(folder: Path, binary: Path):
    """Run each video sender against the instrumented desktop test binary."""
    import rtp_video

    if not __debug__:
        raise RuntimeError("The loopback sender requires Python assertions")
    binary = binary.resolve(strict=True)
    with tempfile.TemporaryDirectory(dir=folder) as temp:
        root = Path(temp).resolve()
        finished = []

        def generate(*args):
            subprocess.run(args, cwd=root, timeout=60, check=True)

        def player(name, env, timeout):
            if name != "video_rtp":
                raise ValueError(f"Unexpected loopback test {name}")
            finished.append(_exercise(binary, root, env, timeout))

        rtp_video.check(root, generate, os.environ.copy(), player)
        expected = [("rtp", 0), ("rtsp", -1), ("rtsp", 0), ("rtsp", 1)]
        if sorted(finished) != expected:
            raise RuntimeError(f"Incomplete RTP coverage {finished}")
