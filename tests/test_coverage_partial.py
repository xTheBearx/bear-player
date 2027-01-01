"""Keep partial coverage tied to quick's real fixtures and parity verdict."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import quick
from tools import coverage_partial


class PartialCoverageTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="partial tests ")
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.binary = self.folder / "lib test"
        self.profile = str(self.folder / "partial-%m-%p.profraw")

    def test_prebuilt_parity_keeps_profiles_and_discards_fixture_flags(self):
        env = dict(
            BEAR_LATE="1", BEAR_WAITS="1", BEAR_TEST_WORKER="worker",
            BEAR_FILM="old", LLVM_PROFILE_FILE=self.profile,
        )
        mock = patch.object(subprocess, "run")
        with patch.dict(os.environ, env), mock as call:
            call.return_value = subprocess.CompletedProcess(
                [], 0, " 1 passed", ""
            )
            coverage_partial.run(self.folder, self.binary)
            self.assertEqual(os.environ["BEAR_FILM"], "old")
        text = (self.folder / "text.srt").read_text(encoding="utf-8")
        self.assertEqual(text, quick.TEXT)
        self.check_commands(call)

    def check_commands(self, call):
        names = ("camera.avi", "avc.mkv", "avc.ts", "wmv2.wmv")
        self.assertEqual(call.call_count, 2 * len(names))
        for i, name in enumerate(names):
            build, parity = call.call_args_list[2 * i:2 * i + 2]
            self.assertEqual(build.args[0][0], "ffmpeg")
            self.assertIn("96x64:r=24000/1001:d=60", " ".join(
                str(part) for part in build.args[0]
            ))
            self.assertIn("320x180", quick.JOBS[name])
            self.assertEqual(build.args[0][-1], self.folder / name)
            self.assertEqual(parity.args[0], [
                self.binary, "parts_equal_the_whole", "--ignored", "--nocapture"
            ])
            actual = parity.kwargs["env"]
            self.assertEqual(actual["LLVM_PROFILE_FILE"], self.profile)
            self.assertEqual(actual["BEAR_FILM"], str(self.folder / name))
            for key in ("BEAR_LATE", "BEAR_WAITS", "BEAR_TEST_WORKER"):
                self.assertNotIn(key, actual)

    def test_failed_or_missing_parity_fails_and_restores_context(self):
        start = Path.cwd()
        for code, result in [(0, " 0 passed"), (1, " 1 passed")]:
            flags = patch.dict(os.environ, BEAR_WAITS="stale")
            with flags, patch.object(subprocess, "run") as call:
                call.return_value = subprocess.CompletedProcess(
                    [], code, result, ""
                )
                with self.assertRaisesRegex(RuntimeError, "camera.avi"):
                    coverage_partial.run(self.folder, self.binary)
                self.assertEqual(os.environ["BEAR_WAITS"], "stale")
                self.assertEqual(Path.cwd(), start)
