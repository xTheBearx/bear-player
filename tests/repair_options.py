#!/usr/bin/env python3
"""Evidence selection, colour preservation, previews and batch results."""

import json
import os
import shutil
import subprocess
import tempfile
import unittest
from fractions import Fraction
from pathlib import Path

import repair
from repair_depth import depth_of, encode, nals, packets


def run(*args):
    return subprocess.run(
        [repair.TOOL, *args], text=True, capture_output=True, timeout=200
    )


def fields(path, stream="v:0"):
    result = repair.run(
        "ffprobe", "-v", "error", "-select_streams", stream,
        "-show_streams", "-of", "json", path,
    )
    result.check_returncode()
    return json.loads(result.stdout)["streams"][0]


def box(path, name):
    data = path.read_bytes()
    start = data.index(name) - 4
    length = int.from_bytes(data[start : start + 4], "big")
    return data[start : start + length]


def colour_video(path, transfer):
    params = [
        "pools=2", "log-level=error", "colorprim=bt2020",
        f"transfer={transfer}", "colormatrix=bt2020nc",
    ]
    if transfer == "smpte2084":
        params.extend([
            "master-display=G(13250,34500)B(7500,3000)R(34000,16000)"
            "WP(15635,16450)L(10000000,1)",
            "max-cll=1000,400",
        ])
    opts = [
        "-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", "yuv420p10le",
        "-x265-params", ":".join(params), "-tag:v", "hev1", "-an",
        "-bsf:v", "dump_extra=freq=keyframe,filter_units=remove_types=32-34",
    ]
    repair.record(path, 2, 1, repair.Encoding(opts, "320x180", 24))


class RepairOptions(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not shutil.which(repair.FFMPEG) or not shutil.which("ffprobe"):
            raise unittest.SkipTest("Requires FFmpeg and ffprobe")
        info = repair.run(
            repair.FFMPEG, "-hide_banner", "-h", "encoder=libx265",
        )
        cls.formats = info.stdout.split()
        if not {"yuv420p", "yuv420p10le"}.issubset(cls.formats):
            raise unittest.SkipTest("Requires 8-bit and 10-bit libx265")

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.base = Path(directory.name)
        self.source = self.base / "source.mp4"
        self.bad = self.base / "isolated" / "cut.mp4"
        self.bad.parent.mkdir()
        self.out = self.base / "output" / "saved.mp4"
        self.out.parent.mkdir()

    def clip(self, evidence=None):
        encode(self.source, 10, evidence, False)
        repair.cut(self.source, self.bad)

    def check_report(self, *args):
        before = self.bad.read_bytes()
        result = run("--json", *args, self.bad, self.out)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(before, self.bad.read_bytes())
        info = json.loads(result.stdout)
        self.assertEqual(Path(info["output"]), self.out)
        return info

    def exact(self):
        frames, errors = repair.digest(self.source, "0:v:0")
        self.assertFalse(errors)
        self.assertTrue(frames)
        self.assertEqual(repair.digest(self.out, "0:v:0"), (frames, ""))

    def stale(self):
        older = self.base / "old.mp4"
        encode(older, 8, None, False)
        with self.bad.open("ab") as file:
            file.write(bytes(300) + box(older, b"hvcC"))

    def test_hash_beats_stale_complete_header(self):
        self.clip(1)
        self.stale()
        report = self.check_report("--depth", "both")
        self.assertEqual(report["confidence"], "Verified")
        self.assertFalse(report["uncertain"])
        self.assertIsNone(report["alternate"])
        stats = report["verification"]
        self.assertEqual(stats["video_packets"], 30)
        self.assertEqual(stats["bit_depth"], 10)
        self.assertEqual(stats["checked_pictures"], 1)
        self.exact()

    def test_corrupt_picture_hash_never_claims_verified(self):
        self.clip(1)
        unit = list(nals(packets(self.source)[0]))[-1]
        self.assertEqual(unit[0] >> 1, 40)
        data = bytearray(self.bad.read_bytes())
        data[data.index(unit) + 7] ^= 2
        self.bad.write_bytes(data)
        report = self.check_report("--depth", "both")
        self.assertEqual(report["confidence"], "Uncertain")
        self.assertTrue(report["can_compare"])
        self.assertEqual(report["verification"]["verified_copies"], 2)

    def test_neighbour_is_not_proof(self):
        self.clip()
        encode(self.bad.with_name("old.mp4"), 8, None, False)
        report = self.check_report()
        self.assertTrue(report["uncertain"])
        self.assertTrue(report["can_compare"])
        self.assertNotIn("old.mp4", report["evidence"])

    def test_manual_override_requires_warning_acknowledgement(self):
        self.clip()
        self.stale()
        denied = run("--override", "10", self.bad, self.out)
        self.assertNotEqual(denied.returncode, 0)
        self.assertFalse(self.out.exists())
        report = self.check_report("--override", "10", "--confirm-override")
        self.assertEqual(report["confidence"], "Manual")
        self.assertEqual(depth_of(self.out), 10)
        self.exact()

    def test_override_respects_hash_and_intact_sps(self):
        for evidence in (1, "sps"):
            with self.subTest(evidence=evidence):
                self.clip(evidence)
                original = self.bad.read_bytes()
                result = run(
                    "--json", "--override", "8", "--confirm-override",
                    self.bad, self.out,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("10 bits", json.loads(result.stdout)["error"])
                self.assertEqual(self.bad.read_bytes(), original)
                self.assertFalse(list(self.out.parent.iterdir()))

    def test_preview_is_separate_and_does_not_replace_files(self):
        self.clip()
        ppm = self.out.with_suffix(".ppm")
        result = run("--preview", self.bad, ppm)
        self.assertEqual(result.returncode, 0, result.stderr)
        header = b"P6\n640 180\n255\n"
        data = ppm.read_bytes()
        self.assertTrue(data.startswith(header))
        self.assertEqual(len(data), len(header) + 640 * 180 * 3)
        rows = memoryview(data)[len(header):]
        self.assertTrue(any(
            rows[i:i+960] != rows[i+960:i+1920]
            for i in range(0, len(rows), 1920)
        ))
        self.assertNotEqual(run("--preview", self.bad, ppm).returncode, 0)
        self.assertEqual(data, ppm.read_bytes())
        self.assertEqual(list(self.out.parent.iterdir()), [ppm])

    def test_failed_batch_item_does_not_stop_remaining_files(self):
        self.clip(1)
        missing = self.base / "missing.mp4"
        other = self.bad.with_name("again.mp4")
        shutil.copyfile(self.bad, other)
        result = run(
            "--json", "--batch", self.out.parent, self.bad, missing, other
        )
        self.assertNotEqual(result.returncode, 0)
        one, two, three = map(json.loads, result.stdout.splitlines())
        self.assertIn("error", two)
        self.assertEqual(one["verification"], three["verification"])
        self.assertTrue(Path(three["output"]).is_file())
        self.assertNotEqual(one["output"], three["output"])

    def test_output_errors_are_not_codec_errors(self):
        self.clip()
        out = self.base / "missing" / "file.mp4"
        result = run("--json", self.bad, out)
        self.assertNotEqual(result.returncode, 0)
        error = json.loads(result.stdout)["error"]
        self.assertIn(str(out.parent), error)
        self.assertNotIn("healthy", error.lower())

    def test_pq_and_hlg(self):
        for transfer in ("smpte2084", "arib-std-b67"):
            with self.subTest(transfer=transfer):
                colour_video(self.source, transfer)
                repair.cut(self.source, self.bad)
                self.out = self.out.with_name(transfer + ".mp4")
                self.check_report()
                info = fields(self.out)
                self.assertEqual(info["color_primaries"], "bt2020")
                self.assertEqual(info["color_space"], "bt2020nc")
                self.assertEqual(info["color_transfer"], transfer)
                if transfer == "smpte2084":
                    self.assertEqual(len(box(self.out, b"mdcv")), 32)
                    light = box(self.out, b"clli")
                    self.assertEqual(light[8:], bytes.fromhex("03e80190"))
                self.exact()

    def test_mp4_colour_boxes_without_notes(self):
        self.clip(1)
        atoms = {
            b"colr": b"nclx" + bytes.fromhex("00090010000980"),
            b"mdcv": bytes.fromhex(
                "33c286c41d4c0bb884d03e803d1340420098968000000001"
            ),
            b"clli": bytes.fromhex("03e80190"),
        }
        with self.bad.open("ab") as file:
            file.write(bytes(300))
            for name, data in atoms.items():
                file.write((8 + len(data)).to_bytes(4, "big") + name + data)
        self.check_report()
        for name, data in atoms.items():
            self.assertEqual(box(self.out, name)[8:], data)
        info = fields(self.out)
        self.assertEqual(info["color_transfer"], "smpte2084")
        self.assertEqual(info["color_range"], "pc")
        self.assertTrue(packets(self.source) == packets(self.out))

    def timed_movie(self, rate, audio):
        options = [
            "-c:v", "libx265", "-preset", "ultrafast",
            "-pix_fmt", "yuv420p10le", "-x265-params",
            "pools=2:log-level=error:wpp=0:info=0", *audio,
        ]
        self.source = self.base / "source.mov"
        self.bad = self.bad.with_suffix(".mov")
        self.out = self.out.with_name(f"{Fraction(rate).numerator}.mov")
        reference = self.base / "reference.mov"
        for seed, target in enumerate((reference, self.source), 2):
            encoding = repair.Encoding(options, "320x180", rate)
            repair.record(target, seed, 1, encoding)
        repair.cut(self.source, self.bad)
        return reference

    def check_timing(self, rate, audio):
        reference = self.timed_movie(rate, audio)
        result = run("--json", self.bad, reference, self.out)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        stats = json.loads(result.stdout)["verification"]
        self.assertEqual(stats["bit_depth"], 10)
        self.assertEqual(stats["video_packets"], len(packets(self.source)))
        self.assertGreater(stats["audio_packets"], 0)
        self.assertLess(abs(stats["audio_end_delta_seconds"]), 0.03)
        video = fields(self.out)
        self.assertEqual(Fraction(video["avg_frame_rate"]), Fraction(rate))
        self.assertTrue(packets(self.source) == packets(self.out))
        self.exact()

    def test_six_channel_pcm(self):
        audio = [
            "-af", "pan=5.1|c0=c0|c1=0.9*c1|c2=0.8*c0|c3=0.7*c1"
            "|c4=0.6*c0|c5=0.5*c1", "-c:a", "pcm_s24le",
        ]
        for rate in ("24000/1001", "25", "60000/1001"):
            with self.subTest(rate=rate):
                self.check_timing(rate, audio)
                info = fields(self.out, "a:0")
                self.assertEqual(info["codec_name"], "pcm_s24le")
                self.assertEqual(info["channels"], 6)
                self.assertEqual(info["sample_rate"], "48000")
                # Rechunking PCM must preserve every sample in channel order.
                original = b"".join(packets(self.source, "a"))
                self.assertEqual(len(original), 48000 * 6 * 3)
                self.assertTrue(b"".join(packets(self.out, "a")) == original)

    def test_fractional_and_high_frame_rates(self):
        for rate in ("24000/1001", "30000/1001", "50"):
            with self.subTest(rate=rate):
                self.check_timing(rate, repair.AAC)
                self.assertTrue(
                    packets(self.source, "a") == packets(self.out, "a")
                )

    def test_surviving_main12_profile(self):
        if "yuv420p12le" not in self.formats:
            self.skipTest("libx265 lacks 12-bit support")
        opts = [
            "-c:v", "libx265", "-preset", "ultrafast",
            "-pix_fmt", "yuv420p12le", "-tag:v", "hev1", "-an",
            "-x265-params", "log-level=error:pools=2:info=0",
            "-bsf:v", "dump_extra=freq=keyframe",
        ]
        repair.record(self.source, 5, 1, repair.Encoding(opts, "320x180", 25))
        repair.cut(self.source, self.bad)
        report = self.check_report()
        self.assertEqual(report["verification"]["bit_depth"], 12)
        self.assertEqual(fields(self.out)["pix_fmt"], "yuv420p12le")
        self.exact()

    @unittest.skipUnless(os.name == "posix", "Needs sparse file support")
    def test_movie_past_four_gib(self):
        self.clip(1)
        data = self.bad.read_bytes()
        with self.bad.open("wb") as f:
            f.seek((1 << 32) + 32)
            f.write(data)
        result = run("--json", self.bad, self.out)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(depth_of(self.out), 10)
        self.exact()


if __name__ == "__main__":
    unittest.main()
