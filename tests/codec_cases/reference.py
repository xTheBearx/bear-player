"""FFmpeg comparisons and player example binaries scoped to one test directory."""

import array
import json
import math
import os
import subprocess as sp

STEREO = ["-af", "aresample=rematrix_maxval=1", "-ac", "2"]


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
        return sp.check_output([exe, *(self.root / path for path in files)])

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

    def compare_video(self, name, frames=13, lossy_idct=False):
        if name in (
            "ten.h264",
            "twelve.h264",
            "ten.hevc",
            "av1-10bit.ivf",
            "av1-12bit.ivf",
        ):
            depth = 12 if name in ("twelve.h264", "av1-12bit.ivf") else 10
            full = self.ff(
                "-i",
                name,
                "-vsync",
                "0",
                "-pix_fmt",
                f"yuv420p{depth}le",
                "-f",
                "rawvideo",
                "-",
            )
            assert len(full) == frames * 57600 and self.native(name) == full, (
                name
            )
            print(name, frames, "matching pictures at", depth, "bits")
            return
        else:
            raw = self.ff(
                "-i",
                name,
                "-vsync",
                "0",
                "-pix_fmt",
                "yuv420p",
                "-f",
                "rawvideo",
                "-",
            )
        assert len(raw) == frames * 28800, name
        # Apply the player's documented limited-range BT.601 rounding to
        # the reference decoder's YUV, isolating errors in the AVC decoder.
        expected = bytearray()
        for pos in range(0, len(raw), 28800):
            for i in range(19200):
                y = 298 * (raw[pos + i] - 16)
                j = pos + 19200 + (i // 320) * 80 + i % 160 // 2
                u, v = raw[j] - 128, raw[j + 4800] - 128
                for c in (y + 409 * v, y - 100 * u - 208 * v, y + 516 * u):
                    expected.append(max(0, min(255, (c + 128) >> 8)))
        actual = self.example("rgb", name)
        if lossy_idct:
            # The MPEG IDCT permits rounding differences. Bound both individual
            # channel errors and drift in each predicted picture.
            assert len(actual) == len(expected)
            for k in range(0, len(actual), 57600):
                delta = [
                    abs(x - y)
                    for x, y in zip(
                        actual[k : k + 57600], expected[k : k + 57600]
                    )
                ]
                assert max(delta) <= 8 and sum(delta) < 5760, (
                    name,
                    k,
                    max(delta),
                    sum(delta),
                )
            print(name, frames, "frames within MPEG IDCT tolerance")
            return
        assert actual == expected, (
            name,
            sum(a != b for a, b in zip(actual, expected)),
        )
        print(name, frames, "matching RGB frames")
