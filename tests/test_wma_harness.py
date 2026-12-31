"""Exercise the Windows Media fixture runner without a Windows SDK."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import struct
import tempfile
import unittest
from unittest.mock import patch

import windows_wma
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
