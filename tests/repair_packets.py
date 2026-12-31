#!/usr/bin/env python3
"""Recover short HEVC slices interleaved with AAC after MP4 index loss."""

import random
import shutil
import tempfile
import unittest
from pathlib import Path

import repair
from repair_depth import nals, packets, recover


def encode(path, hash_type):
    options = [
        "-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le",
        "-x265-params",
        f"log-level=error:pools=2:wpp=0:info=0:hash={hash_type}",
        *repair.AAC,
    ]
    repair.record(path, 3, 1, repair.Encoding(options, "320x180"))


def timestamps(path):
    return [round(p[0] * 30) for p in repair.packets(path, "v")]


class PacketTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not shutil.which(repair.FFMPEG) or not shutil.which("ffprobe"):
            raise unittest.SkipTest("FFmpeg and ffprobe are required")
        info = repair.run(
            repair.FFMPEG, "-hide_banner", "-h", "encoder=libx265",
        )
        if "yuv420p10le" not in info.stdout.split():
            raise unittest.SkipTest("FFmpeg lacks 10-bit libx265")

    def recording(self, hash_type):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = Path(folder.name)
        self.source = base / "source.mp4"
        encode(self.source, hash_type)
        self.damaged = base / "alone" / "input.mp4"
        self.damaged.parent.mkdir()
        repair.cut(self.source, self.damaged)
        self.output = base / "result.mp4"
        self.video = packets(self.source)
        self.assertEqual(len(self.video), 30)
        units = [nal for packet in self.video for nal in nals(packet)]
        sizes = [len(nal) for nal in units if nal[0] >> 1 < 32]
        # The lengths of these slices resemble Annex B start codes.
        self.assertTrue(any(256 <= n < 512 for n in sizes))
        if hash_type:
            # The following prefix must stay out of short slices.
            self.assertTrue(any(n < 252 for n in sizes))
            self.assertEqual(sum(u[0] >> 1 == 40 for u in units), 30)

    def check_repair(self, mode):
        result = recover(self.damaged, self.output, mode)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertTrue(packets(self.output) == self.video, "HEVC packets")
        self.assertEqual(timestamps(self.output), timestamps(self.source))
        pixels, errors = repair.digest(self.source, "0:v:0")
        self.assertFalse(errors)
        self.assertEqual(len(pixels), 30)
        self.assertEqual(repair.digest(self.output, "0:v:0"), (pixels, ""))

    def test_sei_survives_unreadable_audio(self):
        self.recording(1)
        data = bytearray(self.damaged.read_bytes())
        noise = random.Random(10)
        for _, size, pos, _, _ in repair.packets(self.source, "a"):
            data[pos : pos + size] = noise.randbytes(size)
        self.damaged.write_bytes(data)
        self.check_repair("auto")

    def test_interleaved_audio(self):
        for hash_type in (0, 1, 2, 3):
            with self.subTest(hash_type=hash_type):
                self.recording(hash_type)
                self.check_repair("auto" if hash_type else 10)
                audio = packets(self.source, "a")
                self.assertTrue(audio)
                self.assertTrue(packets(self.output, "a") == audio, "AAC")


if __name__ == "__main__":
    unittest.main()
