"""Verify the instrumented RTP workload without media or a live socket."""

import contextlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import rtp_video

TOOL = Path(__file__).resolve().parents[1] / "tools" / "coverage_rtp.py"
SPEC = importlib.util.spec_from_file_location("coverage_rtp", TOOL)
coverage_rtp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(coverage_rtp)
LABEL = "engine::tests::video_rtp"
OK = f"test {LABEL} ... ok\n"


def send(folder, generate, env, player):
    generate("ffmpeg", "video.h264")
    streams = [("rtsp", 0), ("rtsp", 1), ("rtsp", -1), ("rtp", 0)]
    for protocol, offset in streams:
        env["BEAR_RTP"] = f"{protocol}://127.0.0.1:7777/video"
        env["BEAR_DUAL"] = str(offset)
        player("video_rtp", env.copy(), 35)


class VideoCoverage(unittest.TestCase):
    def setUp(self):
        self.binary = Path(sys.executable).resolve()
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.run = self.enterContext(patch.object(subprocess, "run"))
        self.run.return_value = subprocess.CompletedProcess([], 0, OK, "")
        self.check = self.enterContext(patch.object(rtp_video, "check"))
        self.check.side_effect = send

    def test_runs_all_senders_in_a_private_directory_with_profile(self):
        with patch.dict(os.environ, LLVM_PROFILE_FILE="sample-%p.profraw"):
            before = os.environ.copy()
            coverage_rtp.run(self.root, self.binary)
            self.assertEqual(before, os.environ)
        clip, *calls = self.run.call_args_list
        self.assertEqual(clip.args[0], ("ffmpeg", "video.h264"))
        self.assertEqual(len(calls), 4)
        for call in calls:
            self.assertEqual(
                call.args[0], [self.binary, "--ignored", "--exact", LABEL]
            )
            self.assertEqual(call.kwargs["timeout"], 35)
            self.assertEqual(call.kwargs["cwd"], clip.kwargs["cwd"])
            env = call.kwargs["env"]
            self.assertEqual(env["LLVM_PROFILE_FILE"], "sample-%p.profraw")
        self.assertEqual(list(self.root.iterdir()), [])

    def test_missing_test_failures_and_profile_errors_are_not_coverage(self):
        for text, code, error in [
            ("running 0 tests", 0, ""),
            (OK, 1, ""),
            (OK, 0, "LLVM Profile Error: write failed"),
        ]:
            self.run.return_value = subprocess.CompletedProcess(
                [], code, text, error
            )
            failures = (RuntimeError, subprocess.CalledProcessError)
            with self.assertRaises(failures):
                coverage_rtp.run(self.root, self.binary)
        self.check.side_effect = None
        with self.assertRaisesRegex(RuntimeError, "Incomplete"):
            coverage_rtp.run(self.root, self.binary)

    def test_external_hosts_never_start_the_desktop_binary(self):
        env = {"BEAR_RTP": "rtsp://example.invalid/video"}
        with self.assertRaisesRegex(ValueError, "loopback"):
            coverage_rtp._exercise(self.binary, self.root, env, 35)
        self.run.assert_not_called()
