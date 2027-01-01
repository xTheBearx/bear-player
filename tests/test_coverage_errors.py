"""Reject failed profile writes even after successful media comparisons."""

import contextlib
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import quick
from codec_cases.reference import Reference
from repair_cases import media

ERROR = "LLVM Profile Error: could not write counters"


class ProfileErrors(unittest.TestCase):
    def test_successful_parity_rejects_a_lost_profile(self):
        done = subprocess.CompletedProcess([], 0, " 1 passed", ERROR)
        with patch.object(subprocess, "run", return_value=done):
            name, good, reason = quick._check(
                "camera.avi", ".", "text.srt", ("library", None, None)
            )
        self.assertEqual(name, "camera.avi")
        self.assertFalse(good)
        self.assertIn(ERROR, reason)

    def test_repair_detects_errors_before_truncating_diagnostics(self):
        done = subprocess.CompletedProcess([], 0, "Repaired", ERROR + "!" * 400)
        with patch.object(subprocess, "run", return_value=done):
            with self.assertRaisesRegex(RuntimeError, ERROR):
                media.repair("bad", "reference", "output")

    def example(self, diagnostic, code=0):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            sample = root / "sample.py"
            sample.write_text(
                "import sys\n"
                "sys.stdout.buffer.write(b'\\x00\\xffLLVM Profile Error:')\n"
                f"sys.stderr.write({diagnostic!r})\n"
                f"sys.exit({code})\n",
                encoding="utf-8",
            )
            rig = Reference(root, root)
            with (
                patch.dict(os.environ, LLVM_PROFILE_FILE=str(root / "raw")),
                patch.object(rig, "binary", return_value=sys.executable),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                return rig.example("rgb", sample.name)

    def test_profile_error_from_zero_exit_example_is_fatal(self):
        with self.assertRaisesRegex(RuntimeError, "LLVM Profile Error:"):
            self.example(ERROR)

    def test_diagnostic_handling_preserves_binary_frames(self):
        expected = b"\x00\xffLLVM Profile Error:"
        self.assertEqual(self.example("ordinary warning"), expected)

    def test_failed_example_still_propagates_process_failure(self):
        with self.assertRaises(subprocess.CalledProcessError) as error:
            self.example("decoder failed", code=2)
        self.assertEqual(error.exception.returncode, 2)
