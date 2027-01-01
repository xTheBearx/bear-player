"""Exercise the Windows Media fixture runner without a Windows SDK."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import voice_corpus
import windows_wma
import wma_corpus
from wma_cases import compare, fixtures


class FixtureSelectionTests(unittest.TestCase):
    def test_replay_rejects_unrecognized_inventory_before_running(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            inventory = folder / "formats.json"
            for text in ("not json", "[]", "{}", '{"other": {}}'):
                inventory.write_text(text, encoding="utf-8")
                with (
                    self.subTest(text=text),
                    patch("sys.argv", ["windows_wma", "replay", tmp]),
                    patch.object(windows_wma.wma_cases, "run_cases") as run,
                    redirect_stderr(io.StringIO()),
                    self.assertRaises(SystemExit) as exit_code,
                ):
                    windows_wma.main()
                self.assertEqual(exit_code.exception.code, 2)
                run.assert_not_called()

    def test_unavailable_and_malformed_inventory_fail_separately(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            inventory = {"pro": {"formats": []}, "voice8": {"error": "none"}}
            (folder / "formats.json").write_text(
                json.dumps(inventory), encoding="utf-8"
            )
            with (
                patch("sys.argv", ["windows_wma", "replay", tmp]),
                redirect_stdout(io.StringIO()),
            ):
                self.assertEqual(windows_wma.main(), 1)
            report = json.loads(
                (folder / "results.json").read_text(encoding="utf-8")
            )
            self.assertEqual(report["pro"]["stage"], "unavailable")
            self.assertEqual(report["voice8"]["stage"], "inventory")
            self.assertEqual(report["voice8"]["error"], "none")
            self.assertFalse((folder / "generation-results.json").exists())

    def test_encoder_rows_preserve_order_and_reject_duplicate_ids(self):
        template = (
            "codec 2 format {} tag 0160 rate 44100 channels 2 bytes/sec 16000"
        )
        rows = [template.format(i) for i in [7, 2]]
        case = fixtures.CASES["legacy"]
        parsed = fixtures.format_rows("\n".join(rows), case)
        self.assertEqual([r["format"] for r in parsed], [7, 2])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            fixtures.format_rows("\n".join(rows * 2), case)


class ReplayTests(unittest.TestCase):
    def test_invalid_or_multiple_audio_streams_have_no_profile(self):
        fmt = struct.pack("<HHIIHHH", 0x160, 2, 44100, 16000, 512, 16, 0)
        stream = bytearray(78)
        stream[:16] = bytes.fromhex("9107dcb7b7a9cf118ee600c00c205365")
        stream[24:40] = bytes.fromhex("409e69f84d5bcf11a8fd00805f5c442b")
        stream[16:24] = (78 + len(fmt)).to_bytes(8, "little")
        stream[64:68] = len(fmt).to_bytes(4, "little")
        stream.extend(fmt)
        header = bytes.fromhex("3026b2758e66cf11a6d900aa0062ce6c")
        with tempfile.TemporaryDirectory() as tmp:
            media = Path(tmp) / "sample.wma"
            for data in (stream, stream[:-1], stream * 2, stream + b"x"):
                size = (30 + len(data)).to_bytes(8, "little")
                media.write_bytes(header + size + bytes(6) + data)
                want = ((0x160, 44100, 2), fmt) if data == stream else None
                self.assertEqual(compare.audio_format(media), want)

    def test_trace_does_not_override_partial_audio_or_failed_seeking(self):
        case = fixtures.CASES["pro32"]
        for seek, mode in ((True, "pro-base-only"), (False, "pro-long-span")):
            result = dict(
                matches=True, seek=seek, profile=case[:3], observed_modes=[mode]
            )
            compare._verify_replay(result, case)
            self.assertFalse(result["passed"])
            summary = compare.coverage({"audio": result}, [mode])
            self.assertEqual(summary["missing"], [mode])
            self.assertEqual(summary["observed_in_failures"], {mode: ["audio"]})


class VoiceRepackingTests(unittest.TestCase):
    def test_split_speech_superframes_preserve_header_and_payload(self):
        for wide in (True, False):
            rate = 16000 if wide else 8000
            profile = voice_corpus.VoiceFormat(
                wide, {0: 0}, *voice_corpus._pitch_range(rate)
            )
            direct = "10" + ("0" * (34 if wide else 24) + "00" + "1" * 8) * 3
            residual = "10" + "0" * (60 if wide else 48) + ("00" + "1" * 8) * 3
            frames = [("0", 2, direct + "0" + direct), ("1", 1, residual)]
            packets = voice_corpus._packets(frames, profile)
            self.assertEqual(len(packets), 480)
            for index, frame in enumerate([direct, direct, residual]):
                raw = packets[index * 160 : (index + 1) * 160]
                bits = f"{int.from_bytes(raw, 'big'):01280b}"
                self.assertEqual(int(bits[:4], 2), index)
                self.assertEqual(bits[4], "1" if index == 2 else "0")
                self.assertEqual(bits[22:], frame.ljust(1258, "0"))

    def test_reject_truncated_voice_frame_before_padding(self):
        profile = voice_corpus.VoiceFormat(False, {0: 0}, 128, 225)
        frame = "10" + ("0" * 26 + "1" * 8) * 3
        with self.assertRaises(AssertionError):
            voice_corpus._packets([("0", 1, frame[:-1])], profile)


class PacketBoundaryTests(unittest.TestCase):
    def test_continuation_preserves_frame_bits_and_requires_the_tail(self):
        path = Path("tone.wma")
        # 64-bit packets with seven-bit size fields and 51 payload bits.
        body = "011" * 16
        frame = f"{len(body) + 8:07b}" + body + "0"
        first = int("0" * 13 + frame[:51], 2).to_bytes(8, "big")
        bits = f"000100{len(frame) - 51:07b}" + frame[51:]
        second = int(bits.ljust(64, "0"), 2).to_bytes(8, "big")
        self.assertEqual(
            wma_corpus.split_frames(path, first + second, 8), ([body], False)
        )
        with self.assertRaisesRegex(ValueError, "missing final packet"):
            wma_corpus.split_frames(path, first, 8)
        with self.assertRaisesRegex(ValueError, "unexpected continuation"):
            wma_corpus.split_frames(path, second, 8)

    def test_only_known_final_surround_packet_accepts_saturation(self):
        path = Path("pro-44100-6ch-16-128k-long.wma")
        counts = 32768, 32768
        joined = "1" * 50294 + "0" * 7
        self.assertEqual(
            wma_corpus.saturated_tail(path, True, counts, joined), 50294
        )
        with self.assertRaisesRegex(ValueError, "padding"):
            wma_corpus.saturated_tail(path, True, counts, joined + "1")
        with self.assertRaisesRegex(ValueError, "unexpected saturated"):
            wma_corpus.saturated_tail(path, False, counts, joined)

    def test_lossless_is_exact_even_within_lossy_tolerance(self):
        streams = [0.5, 0.5], [0.5, 0.500001]
        name = Path("ll-44100-2ch-16.wma")
        with self.assertRaisesRegex(ValueError, "peak error"):
            wma_corpus._peak_error(name, streams, 2, 1)
        error = wma_corpus._peak_error(Path("pro.wma"), streams, 2, 1)
        self.assertAlmostEqual(error, 1e-6)
