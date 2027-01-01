"""FFmpeg comparisons and player examples scoped to one test directory."""

import array
import json
import math
import os
import subprocess as sp
import sys

STEREO = ["-af", "aresample=rematrix_maxval=1", "-ac", "2"]


def rgb420(raw, width, height):
    """Apply the player's limited-range BT.601 rounding to 8-bit YUV."""
    size = width * height
    stride = (width + 1) // 2
    uv = stride * ((height + 1) // 2)
    frame_size = size + 2 * uv
    assert len(raw) % frame_size == 0
    expected = bytearray()
    for start in range(0, len(raw), frame_size):
        for i in range(size):
            j = start + size + (i // width // 2) * stride + i % width // 2
            y = 298 * (raw[start + i] - 16) + 128
            u, v = raw[j] - 128, raw[j + uv] - 128
            for value in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u):
                expected.append(max(0, min(255, value >> 8)))
    return expected


def _compare_idct(name, actual, expected):
    # The MPEG IDCT permits rounding differences. Bound both individual
    # channel errors and drift in each predicted picture.
    assert len(actual) == len(expected)
    for k in range(0, len(actual), 57600):
        delta = [
            abs(x - y)
            for x, y in zip(actual[k : k + 57600], expected[k : k + 57600])
        ]
        assert max(delta) <= 8 and sum(delta) < 5760, (
            name,
            k,
            max(delta),
            sum(delta),
        )


_NATIVE_DEPTH = {
    "ten.h264": 10,
    "twelve.h264": 12,
    "ten.hevc": 10,
    "av1-10bit.ivf": 10,
    "av1-12bit.ivf": 12,
}


class Reference:
    def __init__(self, root, examples):
        self.root = root
        self.examples = examples

    def binary(self, name):
        return self.examples / (name + (".exe" if os.name == "nt" else ""))

    def ff(self, *args):
        return sp.check_output(
            ["ffmpeg", "-nostdin", "-loglevel", "error", *args], cwd=self.root
        )

    def example(self, name, *files):
        exe = self.binary(name)
        command = [exe, *(self.root / path for path in files)]
        if not os.environ.get("LLVM_PROFILE_FILE"):
            return sp.check_output(command)
        # Profiling can fail on exit even when the decoder succeeded.
        # Keep binary sample bytes separate from the diagnostic stream.
        result = sp.run(command, capture_output=True)
        if result.stderr:
            sys.stderr.write(result.stderr.decode(errors="replace"))
        result.check_returncode()
        if b"LLVM Profile Error:" in result.stderr:
            raise RuntimeError(f"LLVM Profile Error: {name} coverage failed")
        return result.stdout

    def check_modes(self, name, *expected):
        exe = self.binary("pcm")
        run = sp.run(
            [exe, self.root / name, "--wma-modes"],
            check=True,
            capture_output=True,
        )
        assert run.stderr.startswith(b"WMA_MODES "), name
        assert json.loads(run.stderr[10:]) == sorted(expected), (
            name,
            run.stderr,
        )

    def compare_audio(self, name, delay=0):
        actual = array.array("f", self.example("pcm", name))[delay * 2 :]
        expected = array.array("f", self.ff("-i", name, "-f", "f32le", "-"))
        assert len(actual) >= len(expected) - 2048, name
        n = min(len(actual), len(expected))
        assert n > 8000 and max(actual) > 0.1
        rms = math.sqrt(sum((a - b) ** 2 for a, b in zip(actual, expected)) / n)
        print(name, "RMS error", rms)
        assert rms < 0.0001, (name, rms)

    def native(self, name):
        """Decoded samples. Colours are converted at full precision, so bytes
        computed from shortened samples do not match the display."""
        self.example("conform", name, self.root / "samples.raw")
        return (self.root / "samples.raw").read_bytes()

    def _decode_video(self, name, pixel_format):
        return self.ff(
            "-i",
            name,
            "-vsync",
            "0",
            "-pix_fmt",
            pixel_format,
            "-f",
            "rawvideo",
            "-",
        )

    def compare_video(self, name, frames=13, lossy_idct=False):
        if name in _NATIVE_DEPTH:
            depth = _NATIVE_DEPTH[name]
            full = self._decode_video(name, f"yuv420p{depth}le")
            assert len(full) == frames * 57600 and self.native(name) == full, (
                name
            )
            print(name, frames, "matching pictures at", depth, "bits")
            return
        raw = self._decode_video(name, "yuv420p")
        assert len(raw) == frames * 28800, name
        expected = rgb420(raw, 160, 120)
        actual = self.example("rgb", name)
        if lossy_idct:
            _compare_idct(name, actual, expected)
            print(name, frames, "frames within MPEG IDCT tolerance")
            return
        assert actual == expected, (
            name,
            sum(a != b for a, b in zip(actual, expected)),
        )
        print(name, frames, "matching RGB frames")
