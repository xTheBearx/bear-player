#!/usr/bin/env python3
"""Check HEVC bit depth and packet preservation after index loss."""

import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

import repair

FORMATS = {8: "yuv420p", 10: "yuv420p10le"}
SUFFIX = {1: b"\x84\x31\x00", 2: b"\x84\x07\x01", 3: b"\x84\x0d\x02"}


def encode(path, depth, evidence, audio):
    params = "log-level=error:pools=2:wpp=0"
    if evidence != "notes":
        params += ":info=0"
    if evidence in SUFFIX:
        params += f":hash={evidence}"
    options = [
        "-c:v", "libx265", "-preset", "ultrafast", "-pix_fmt", FORMATS[depth],
        "-x265-params", params,
    ]
    if evidence in ("sps", "notes"):
        filters = "dump_extra=freq=keyframe"
        if evidence == "notes":
            filters += ",filter_units=remove_types=32-34"
        options += ["-tag:v", "hev1", "-bsf:v", filters]
    options += repair.AAC if audio else ["-an"]
    size = "640x360" if audio else "320x180"
    repair.record(path, 3, 1, repair.Encoding(options, size))


def packets(path, stream="v"):
    """Get exact packet bytes in decoding order, independent of MP4 offsets."""
    data = path.read_bytes()
    return [
        data[pos : pos + size]
        for _, size, pos, _, _ in repair.packets(path, stream)
    ]


def nals(packet):
    while packet:
        size = int.from_bytes(packet[:4], "big")
        if not 2 <= size <= len(packet) - 4:
            raise ValueError("Bad HEVC unit length")
        yield packet[4 : size + 4]
        packet = packet[size + 4 :]


def depth_of(path):
    """Check both the SPS visible to FFmpeg and the container declaration."""
    probe = repair.run(
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=pix_fmt", "-of", "csv=p=0", path,
    )
    probe.check_returncode()
    data = path.read_bytes()
    start = data.index(b"hvcC") + 4
    depths = [8 + (b & 7) for b in data[start + 17 : start + 19]]
    if depths[0] != depths[1] or FORMATS[depths[0]] != probe.stdout.strip():
        raise ValueError(f"Inconsistent depth in {path}")
    return depths[0]


def recover(damaged, output, mode):
    command = [repair.TOOL, "--depth", str(mode), damaged, output]
    return subprocess.run(command, capture_output=True, text=True, timeout=200)


def matroska_video(path):
    """Read the actual packets since Matroska positions include block data."""
    probe = repair.run(
        "ffprobe", "-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=pix_fmt", "-of", "csv=p=0", path,
    )
    probe.check_returncode()
    command = [
        repair.FFMPEG, "-nostdin", "-v", "error", "-i", path,
        "-map", "0:v:0", "-c", "copy", "-f", "data", "-",
    ]
    raw = subprocess.run(command, capture_output=True, check=True).stdout
    sizes = [p[1] for p in repair.packets(path, "v")]
    if sum(sizes) != len(raw) or not raw:
        raise ValueError(f"Missing Matroska video packets in {path}")
    return probe.stdout.strip(), (sizes, raw)


class DepthTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if not shutil.which(repair.FFMPEG) or not shutil.which("ffprobe"):
            raise unittest.SkipTest("FFmpeg and ffprobe are required")
        info = repair.run(
            repair.FFMPEG, "-hide_banner", "-h", "encoder=libx265",
        )
        cls.formats = info.stdout.split()
        if FORMATS[8] not in cls.formats:
            raise unittest.SkipTest("FFmpeg lacks libx265")

    def prepare(self, depth):
        if FORMATS[depth] not in self.formats:
            self.skipTest(f"libx265 lacks {depth}-bit encoding")
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = Path(folder.name)
        self.original = base / "original.mp4"
        return base

    def recording(self, depth, evidence=None, audio=False):
        base = self.prepare(depth)
        encode(self.original, depth, evidence, audio)
        self.cut(base, depth, 30)
        self.check_evidence(evidence)

    def cut(self, base, depth, count):
        self.depth = depth_of(self.original)
        self.assertEqual(self.depth, depth)
        self.video = packets(self.original)
        self.assertEqual(len(self.video), count)
        # The working folder must contain no possible reference recording.
        self.damaged = base / "alone" / "damaged.mp4"
        self.damaged.parent.mkdir()
        repair.cut(self.original, self.damaged)
        self.before = self.damaged.read_bytes()
        self.assertNotIn(b"hvcC", self.before)
        self.output = base / "results" / "repaired.mp4"
        self.output.parent.mkdir()

    def check_evidence(self, evidence):
        units = [u for packet in self.video for u in nals(packet)]
        extras = [u for u in units if u[0] >> 1 >= 32]
        kinds = {u[0] >> 1 for u in extras}
        if evidence in SUFFIX:
            self.assertEqual(kinds, {40})
            self.assertEqual(len(extras), len(self.video))
            for suffix in extras:
                self.assertEqual(suffix[2:5], SUFFIX[evidence])
        elif evidence == "sps":
            self.assertEqual(kinds, {32, 33, 34})
        elif evidence == "notes":
            self.assertEqual(kinds, {39})
            self.assertIn(b"bitdepth=10", extras[0])
        else:
            self.assertFalse(extras)

    def compare(self, mode, expected):
        result = recover(self.damaged, self.output, mode)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(self.damaged.read_bytes(), self.before)
        files = list(self.output.parent.iterdir())
        self.assertIn(self.output, files)
        depths = {path: depth_of(path) for path in files}
        self.assertCountEqual(depths.values(), expected)
        original, errors = repair.digest(self.original, "0:v:0")
        self.assertFalse(errors)
        self.assertEqual(len(original), len(self.video))
        for path, depth in depths.items():
            self.assertTrue(packets(path) == self.video, f"Packets in {path}")
            pixels, errors = repair.digest(path, "0:v:0")
            self.assertFalse(errors)
            self.assertEqual(len(pixels), len(original))
            if depth == self.depth:
                self.assertEqual(pixels, original)
        return files

    def test_original_4k_main10_frames_survive_without_a_reference(self):
        base = self.prepare(10)
        size, fps, rate, options = repair.SEARCH["hevc-2160p24-10"]
        encoding = repair.Encoding(options, size, fps, rate)
        repair.record(self.original, 2, 3, encoding)
        self.cut(base, 10, 72)
        self.check_evidence(None)
        audio = packets(self.original, "a")
        self.assertTrue(audio)
        for path in self.compare("both", [8, 10]):
            self.assertTrue(packets(path, "a") == audio)

    def test_default_reports_ambiguity_without_creating_a_second_file(self):
        self.recording(10)
        result = subprocess.run(
            [repair.TOOL, self.damaged, self.output],
            capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("uncertain", result.stdout.lower())
        self.assertEqual(list(self.output.parent.iterdir()), [self.output])
        self.assertEqual(self.before, self.damaged.read_bytes())
        self.assertTrue(packets(self.output) == self.video)

    def test_explicit_choice_ignores_incompatible_neighbour(self):
        self.recording(10)
        neighbour = self.damaged.with_name("other.mp4")
        encode(neighbour, 8, None, False)
        before = neighbour.read_bytes()
        self.compare(10, [10])
        self.assertEqual(neighbour.read_bytes(), before)

    def test_explicit_depth(self):
        for depth in FORMATS:
            with self.subTest(depth=depth):
                self.recording(depth)
                self.compare(depth, [depth])

    def test_preserved_metadata(self):
        for evidence in ("sps", "notes"):
            with self.subTest(evidence=evidence):
                self.recording(10, evidence)
                self.compare("auto", [10])

    def test_surviving_mp4_configuration(self):
        for truncated in (False, True):
            with self.subTest(truncated=truncated):
                self.recording(10)
                data = self.original.read_bytes()
                start = data.index(b"hvcC") - 4
                size = int.from_bytes(data[start : start + 4], "big")
                config = data[start : start + size]
                self.assertGreater(len(config), 8 + 23)
                if truncated:
                    # Keep the original atom length but lose all NAL arrays.
                    config = config[: 8 + 23]
                self.before += bytes(300) + config
                self.damaged.write_bytes(self.before)
                self.compare("auto", [10])

    def test_conflict_with_surviving_sps(self):
        self.recording(10, "sps")
        result = recover(self.damaged, self.output, 8)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.damaged.read_bytes(), self.before)
        self.assertFalse(list(self.output.parent.iterdir()))

    def test_decoded_picture_hash(self):
        for method in SUFFIX:
            with self.subTest(method=method):
                self.recording(10, method)
                self.compare("auto", [10])

    def test_hash_with_aac(self):
        self.recording(10, 1, audio=True)
        self.compare("auto", [10])
        audio = packets(self.original, "a")
        self.assertTrue(audio)
        self.assertTrue(packets(self.output, "a") == audio)

    def test_picture_hash_overrides_stale_encoder_notes(self):
        self.recording(10, 1)
        older = self.original.with_name("older.mp4")
        encode(older, 8, "notes", False)
        note = next(nals(packets(older)[0]))
        self.assertEqual(note[0] >> 1, 39)
        self.assertIn(b"bitdepth=8", note)
        self.before += bytes(300) + note
        self.damaged.write_bytes(self.before)
        self.compare("auto", [10])

    def test_matroska_without_track_headers(self):
        for audio in (False, True):
            with self.subTest(audio=audio):
                self.lost_matroska(audio)

    def lost_matroska(self, audio):
        if FORMATS[10] not in self.formats:
            self.skipTest("libx265 lacks 10-bit encoding")
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        base = Path(folder.name)
        original = base / "original.mkv"
        encode(original, 10, None, audio)
        damaged = base / "alone" / "damaged.mkv"
        damaged.parent.mkdir()
        source = original.read_bytes()
        # The first Cluster follows the lost track list and CodecPrivate.
        cluster = source.index(bytes.fromhex("1f43b675"))
        damaged.write_bytes(source[cluster:])
        output = base / "results" / "repaired.mkv"
        output.parent.mkdir()
        result = recover(damaged, output, "both")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(damaged.read_bytes(), source[cluster:])
        self.check_matroska(original, output)

    def check_matroska(self, original, output):
        files = list(output.parent.iterdir())
        self.assertIn(output, files)
        fmt, compressed = matroska_video(original)
        self.assertEqual(fmt, FORMATS[10])
        pixels, errors = repair.digest(original, "0:v:0")
        self.assertFalse(errors)
        self.assertEqual(len(pixels), 30)
        formats = []
        for path in files:
            fmt, payload = matroska_video(path)
            formats.append(fmt)
            self.assertTrue(payload == compressed, f"Packets in {path}")
            video, errors = repair.digest(path, "0:v:0")
            self.assertFalse(errors)
            self.assertEqual(len(video), len(pixels))
            if fmt == FORMATS[10]:
                self.assertEqual(video, pixels)
        self.assertCountEqual(formats, FORMATS.values())

    def test_known_depth_needs_only_one_file(self):
        self.recording(8, 1)
        self.compare("both", [8])

    def test_ambiguous_depth_and_existing_outputs(self):
        self.recording(10)
        files = self.compare("both", [8, 10])
        before = {p: p.read_bytes() for p in files}
        result = recover(self.damaged, self.output, "both")
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.damaged.read_bytes(), self.before)
        after = {p: p.read_bytes() for p in self.output.parent.iterdir()}
        self.assertEqual(after, before)

        # Leave the alternate occupied but allow a fresh primary output.
        self.output.unlink()
        (alternate,) = set(files) - {self.output}
        retry = recover(self.damaged, self.output, "both")
        self.assertEqual(retry.returncode, 0, retry.stdout + retry.stderr)
        self.assertTrue(alternate.read_bytes() == before[alternate])
        new = set(self.output.parent.iterdir()) - {alternate}
        self.assertIn(self.output, new)
        self.assertCountEqual([depth_of(f) for f in new], [8, 10])
        self.assertEqual(self.damaged.read_bytes(), self.before)


if __name__ == "__main__":
    unittest.main()
