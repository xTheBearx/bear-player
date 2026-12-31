"""Keep media comparisons and prebuilt survey routing strict."""

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
from subprocess import CompletedProcess
import tempfile
import unittest
from unittest.mock import patch

import compat
import conform
import partial
import repair
from repair_cases import islands, media


class SurveyTests(unittest.TestCase):
    def test_program_option_runs_only_the_requested_executable(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "prebuilt survey"
            exe.touch()
            report = Path(tmp) / "report.json"
            args = [
                "compat",
                "h264",
                "--program",
                str(exe),
                "--json",
                str(report),
            ]
            case = {"name": "h264"}
            with (
                patch("sys.argv", args),
                patch.object(
                    compat, "select_cases", return_value=([case], None)
                ),
                patch.object(compat.sp, "run") as build,
                patch.object(compat, "compare") as compare,
                redirect_stdout(io.StringIO()),
            ):
                compare.return_value = {"name": "h264", "ok": True}
                self.assertFalse(compat.main())
            build.assert_not_called()
            self.assertEqual(compare.call_args.args[2], exe.resolve())
            self.assertEqual(
                json.loads(report.read_text()), [compare.return_value]
            )

    def test_profile_write_failure_never_gets_a_passing_result(self):
        case = {"name": "video", "path": Path("clip.h264")}
        reply = CompletedProcess([], 0, b"{}", b"LLVM Profile Error: write")
        with patch.object(compat.sp, "run", return_value=reply) as run:
            result = compat.compare(case, Path("tmp"), "alternate survey")
        self.assertFalse(result["ok"])
        self.assertIn("LLVM Profile Error", result["error"])
        self.assertEqual(
            run.call_args.args[0][:2],
            [
                "alternate survey",
                "clip.h264",
            ],
        )
        self.assertEqual(run.call_args.kwargs["timeout"], 400)


class RepairTests(unittest.TestCase):
    def trial(self, mode, name, frames):
        def cut(_whole, bad, _keep):
            bad.touch()

        with (
            tempfile.TemporaryDirectory() as tmp,
            patch.object(repair, "record"),
            patch.object(repair, "cut", side_effect=cut),
            patch.object(repair, "repair", return_value=(0, "done", 1)) as tool,
            patch.object(repair, "digest", side_effect=frames),
            patch.object(repair, "seconds_of", return_value=6),
        ):
            faults, notes = repair.recovery(mode, name, Path(tmp))
            for call in tool.call_args_list:
                self.assertFalse(call.args[0].exists())
                self.assertEqual(call.args[1] is not None, mode == "given")
            self.assertEqual(len(notes), 2)
            return faults

    def test_unreferenced_tail_allowance_is_exactly_four_frames(self):
        def frames(path, stream):
            if "whole" in path.name:
                return list(range(100)), ""
            if "1.0" in path.name:
                return list(range(96)) + [-1] * 4, ""
            return list(range(55)) + [-1] * 5, ""

        faults = self.trial("given", "avc-silent.mp4", frames)
        self.assertEqual(faults, ["0.6 v: 60 of 60 pictures, 55 equal, 0 dB"])

    def test_decoder_errors_and_absent_sound_still_fail(self):
        def frames(path, stream):
            if "whole" in path.name:
                return list(range(100)), ""
            if stream == "0:a?":
                return [], ""
            return list(range(100)), "lost picture"

        faults = self.trial("alone", "avc-aac.mp4", frames)
        self.assertEqual(
            faults,
            [
                "1.0 v: lost picture",
                "1.0 a: 0 of 100 frames",
                "0.6 v: lost picture",
                "0.6 a: 0 of 100 frames",
            ],
        )


class IslandTests(unittest.TestCase):
    def test_only_complete_frames_after_a_key_are_counted(self):
        rows = [
            (0, 50, None, True, "missing"),
            (1, 50, 100, False, "early"),
            (2, 50, 200, True, "key"),
            (3, 50, 300, False, "frame"),
            (4, 50, 560, True, "short"),
            (5, 50, 1300, False, "no key"),
        ]
        places = [(0, 1000), (1200, 2000)]
        self.assertEqual(islands.recoverable_frames(rows, places), 2)

    def test_reordered_pictures_and_missing_sound_both_fail(self):
        shown = [(0, "first"), (1, "second")]
        samples = (
            islands.Damage(b"video", [(0, 5)], 10),
            islands.Reference(shown, {}, 2),
        )
        with (
            patch.object(islands, "pictures", return_value=(shown[::-1], "")),
            patch.object(islands, "packets", return_value=[]),
        ):
            faults, _ = islands.verify_output(
                "avc-aac.mp4", Path("movie"), samples, "alone"
            )
        self.assertEqual(len(faults), 2)
        self.assertIn("pictures", faults[0])
        self.assertEqual(faults[1], "alone: no sound")

    def test_pictures_keep_time_base_and_report_decoder_errors(self):
        rows = "# metadata\n0, 0, 45000, 2, 5, deadbeef\n"
        result = CompletedProcess([], 0, rows, "bad frame")
        with patch.object(media, "run", return_value=result) as run:
            decoded, errors = media.pictures("movie")
        self.assertEqual(decoded, [(0.5, "deadbeef")])
        self.assertEqual(errors, "bad frame")
        args = run.call_args.args
        i = args.index("-copyts")
        self.assertEqual(
            args[i : i + 3], ("-copyts", "-enc_time_base", "1:90000")
        )


class ConformanceTests(unittest.TestCase):
    def check_results(self, run):
        with (
            patch.object(conform, "reference", return_value=["a", "b", "b"]),
            patch.object(conform.subprocess, "run", return_value=run),
        ):
            return conform.check("sample")

    def test_discarded_frames_allow_only_ordered_complete_sequences(self):
        extra = CompletedProcess([], 0, "d\na\nb\nc\nb\n", "")
        self.assertEqual(self.check_results(extra), ("sample", None, 3, 3))
        for frames in ("a\nb\n", "b\na\nb\n", "a\nb\nb\nerror: decode\n"):
            outcome = self.check_results(CompletedProcess([], 0, frames, ""))
            self.assertTrue(outcome[1], outcome)

    def test_crash_without_stderr_and_empty_digest_fail_the_stream(self):
        crash = CompletedProcess([], 9, "a\nb\nb\n", "")
        self.assertEqual(
            self.check_results(crash), ("sample", "crash: exit status 9", 3, 3)
        )
        gap = CompletedProcess([], 0, "a\n\nb\nb\n", "")
        self.assertEqual(self.check_results(gap)[1], "missing picture digest")


class PartialTests(unittest.TestCase):
    def test_missing_start_and_clocked_middle_use_distinct_thresholds(self):
        row = dict(error=None, video=0, kept=1, audio=0, duration=9, whole=12)
        self.assertEqual(partial.playback_errors("h264.ts", "start", row), [])
        self.assertEqual(
            partial.playback_errors("h264.ts", "middle", row),
            ["pictures", "sound", "duration 9.0"],
        )
        row["duration"] = 8.9
        self.assertEqual(
            partial.playback_errors("h264.ts", "start", row), ["duration 8.9"]
        )

    def test_known_missing_index_is_a_note_only_for_its_damage_kind(self):
        with redirect_stdout(io.StringIO()) as output:
            self.assertFalse(
                partial.report("xvid.avi", "start", {"error": "no index"})
            )
            self.assertTrue(
                partial.report("xvid.avi", "middle", {"error": "no index"})
            )
        first, second = output.getvalue().splitlines()
        self.assertTrue(first.startswith("note"))
        self.assertTrue(second.startswith("FAIL"))
