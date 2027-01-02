"""Exercise CLI reports with no graphics device or physical display."""

import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import av1_matrix
import desktop_check
import graphics
import lossless
import quick
import stumble
import sync
import threads


class DeviceChecks(unittest.TestCase):
    def test_physical_test_requires_every_answer_and_a_clean_exit(self):
        passed = dict.fromkeys(desktop_check.CHECKS, "pass")
        cases = [
            (0, passed, 0),
            (1, passed, 1),
            (0, {**passed, "stereo": "skipped"}, 1),
            (0, {"stereo": "pass"}, 1),
        ]
        with tempfile.TemporaryDirectory() as directory:
            for index, (code, answers, status) in enumerate(cases):
                report = Path(directory) / f"{index}.json"
                args = SimpleNamespace(report=report)
                with (
                    patch.object(
                        desktop_check, "_arguments", return_value=args
                    ),
                    patch.object(
                        desktop_check, "_observe", return_value=(code, answers)
                    ),
                ):
                    self.assertEqual(desktop_check.main(), status)
                saved = json.loads(report.read_text(encoding="utf8"))
                self.assertEqual(saved["all_passed"], status == 0)
                self.assertEqual(saved["observations"], answers)
                self.assertEqual(saved["exit_code"], code)

    def test_card_output_must_override_missing_device_and_status_lines(self):
        result = {
            "device": "test GPU",
            "pictures": 9,
            "decoded_by_card": 8,
            "compared_from_card": 9,
            "compared": 10,
            "largest_difference": 2,
        }
        output = "note\n" + json.dumps(result) + '\n{"devices":[]}'
        with patch.object(graphics, "run", return_value=(0, output, "")):
            actual = graphics.decode(Path("sample.mp4"), 2)
        self.assertEqual(actual["verdict"], "by the card, rounding")
        with patch.object(graphics, "run", return_value=(3, output, "")):
            actual = graphics.decode(Path("sample.mp4"), 2)
        self.assertIn("failed", actual["verdict"])
        self.assertEqual(actual["error"], "ended with 3")

    def test_thread_comparison_reports_each_failed_trace_mode(self):
        args = SimpleNamespace(build="release", threads=[1, 4], repeat=2)
        output = [["a"], ["a"], ["b"]] * 3
        with patch.object(threads, "play", side_effect=output) as play:
            faults = threads.check(Path("sample"), args)
        self.assertEqual(len(faults), 3)
        self.assertEqual(play.call_count, 9)
        self.assertTrue(all("4 threads" in line for line in faults))
        self.assertIn("--jumps", faults[-1])

    def test_intentional_sync_offsets_are_opposites(self):
        self.assertEqual(len(sync.ENCODINGS), 20)
        early = sync._audio_layout("early.mkv", False)
        late = sync._audio_layout("late.mkv", False)
        self.assertEqual((early[-1], late[-1]), (-60, 60))
        self.assertEqual(early[1][1], "-0.06")
        self.assertEqual(late[1][1], "0.06")
        self.assertEqual(sync._audio_layout("aht.mkv", True)[-1], 202 / 48)


class MatrixCases(unittest.TestCase):
    def test_av1_delta_and_motion_modes_remain_distinct(self):
        args = SimpleNamespace(full=True, motion=False, delta_lf=True)
        with patch.object(av1_matrix, "check") as check:
            av1_matrix.run_matrix(args, Path("."))
            self.assertEqual(check.call_count, 18)
            self.assertTrue(all(c.args[2].delta for c in check.call_args_list))
            check.reset_mock()
            args.delta_lf, args.motion = False, True
            with self.assertRaises(SystemExit) as outcome:
                av1_matrix.run_matrix(args, Path("."))
            self.assertEqual(outcome.exception.code, 0)
            effects = [c.args[2].motion for c in check.call_args_list]
            self.assertEqual(effects, ["rotate", "zoom", "pan"])

    def test_lossless_fixture_count_and_alpha_removal(self):
        self.assertEqual(len(lossless.CASES), 111)
        frames = b"Y" * 6 + b"A" * 4 + b"Z" * 6 + b"B" * 4
        self.assertEqual(
            lossless._strip_alpha(frames, "2x2", "yuva420p"),
            b"Y" * 6 + b"Z" * 6,
        )

    def test_unequal_playback_durations_are_intentional(self):
        self.assertEqual(len(stumble.JOBS), 16)
        self.assertIn(
            "d=6 -f lavfi -i sine=f=440:r=48000:d=2", stumble.JOBS["sound-ends"]
        )
        self.assertIn(
            "d=2 -f lavfi -i sine=f=440:r=48000:d=6",
            stumble.JOBS["picture-ends"],
        )

    def test_worker_rejects_a_zero_test_result(self):
        self.assertEqual(len(quick.JOBS), 30)
        programs = ("library", "desktop", "player")
        done = SimpleNamespace(returncode=0, stdout="0 passed", stderr="")
        with patch.object(quick.subprocess, "run", return_value=done) as run:
            result = quick._check("avc.mkv", ".", "sample.srt", programs)
            self.assertIn("sample.srt", run.call_args_list[0].args[0])
            self.assertFalse(result[1])
            done.stdout = "test result: ok. 1 passed"
            name = next(iter(quick.ISOLATED))
            result = quick._check(name, ".", "sample.srt", programs)
            self.assertTrue(result[1])
            self.assertEqual(
                run.call_args.kwargs["env"]["BEAR_TEST_WORKER"], "player"
            )
