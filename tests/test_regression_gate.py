"""A missing mandatory step or sample cannot silently pass."""

import contextlib
import io
import os
import subprocess
import unittest
from unittest.mock import patch

import compat
import local
import numpy as np
import repair


class RepairGateTests(unittest.TestCase):
    def test_missing_reference_counts_the_group_too(self):
        jobs = repair.select_jobs([])
        self.assertEqual(repair.missing_cases(jobs), [])
        self.assertEqual(len(set(jobs)), len(jobs))
        group, name = "near", "hevc-aac.mp4"
        jobs.remove((group, name))
        self.assertIn(("given", name), jobs)
        self.assertEqual(repair.missing_cases(jobs), [(group, name)])

    def test_unavailable_encoders_remain_in_total(self):
        missing = subprocess.CompletedProcess([], 0, "")
        with (
            patch("sys.argv", ["repair.py"]),
            patch.object(repair, "run", return_value=missing),
            patch.object(repair, "exercise", return_value=96) as exercise,
            contextlib.redirect_stdout(io.StringIO()) as out,
        ):
            self.assertEqual(repair.main(), 2)
            self.assertEqual(len(exercise.call_args.args[0]), 96)
            self.assertIn("96 of 100 repaired, 4 unavailable", out.getvalue())

    def test_no_matching_cases_does_not_pass(self):
        with (
            patch("sys.argv", ["repair.py", "unknown-case"]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(repair.main(), 2)

    def test_a_repair_failure_stays_a_failure(self):
        encoders = subprocess.CompletedProcess([], 0, "libopenh264 libkvazaar")
        with (
            patch("sys.argv", ["repair.py", "given", "avc-aac.mp4"]),
            patch.object(repair, "run", return_value=encoders),
            patch.object(repair, "exercise", side_effect=[0, 1]),
            contextlib.redirect_stdout(io.StringIO()),
        ):
            self.assertEqual(repair.main(), 1)
            self.assertEqual(repair.main(), 0)


class GateTests(unittest.TestCase):
    def setUp(self):
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def test_lost_case_even_if_duplicate(self):
        rows = [{"name": "stereo", "ok": True}]
        self.assertTrue(compat.print_results(rows, ["stereo", "stereo"]))
        self.assertFalse(compat.print_results(rows, ["stereo"]))

    def test_missing_encoder(self):
        case = {"name": "test", "ok": False, "skipped": "encoder: missing"}
        self.assertTrue(compat.print_results([case]))
        self.assertTrue(compat.print_results([]))

    def test_survey_catalog_matches_the_full_register(self):
        cases, expected = compat.select_cases([])
        self.assertEqual([c["name"] for c in cases], expected)
        subset, baseline = compat.select_cases(["h264-default"])
        self.assertIsNone(baseline)
        self.assertTrue(subset)
        self.assertTrue(all("h264-default" in c["name"] for c in subset))

    def test_align_detects_lag_and_gain(self):
        samples = np.random.default_rng(31415).normal(size=(16384, 2))
        for shift in (-100, 0, 30):
            with self.subTest(shift=shift):
                other = np.roll(samples / 2, shift, axis=0)
                correlation, lag, gain = compat.align(samples, other)
                self.assertAlmostEqual(correlation, 1)
                self.assertAlmostEqual(gain, 2)
                self.assertEqual(lag, -shift)

    def test_missing_tool_and_empty_selection(self):
        steps = [("native", [], "Wine", True, {})]
        with patch.object(local, "STEPS", steps):
            for word in ("native", "typo"):
                with patch("sys.argv", ["local.py", word]):
                    self.assertEqual(local.main(), 2)

    def test_step_selection_requires_every_word_and_preserves_order(self):
        steps = [("plain tests",), ("tests",), ("repair",)]
        self.assertEqual(local.match_steps(steps, ["repair", "test"]), steps)
        self.assertEqual(local.match_steps(steps, ["test", "plain"]), steps[:2])
        self.assertEqual(local.match_steps(steps, ["test", "unknown"]), [])
        self.assertEqual(local.match_steps(steps, []), steps)

    def test_no_waiver_in_full_run(self):
        steps = {name: command for name, command, *_ in local.STEPS}
        for name in ("source standard", "lint"):
            self.assertIn("--raw", steps[name])

    def test_coverage_needs_an_actual_base_on_main(self):
        with (
            patch.dict(os.environ, BEAR_COVERAGE_BASE=""),
            patch.object(local, "output") as git,
        ):
            git.side_effect = ["main", "main", "fork", "topic", ""]
            self.assertIsNone(local.coverage_base())
            self.assertEqual(local.coverage_base(), "fork")
            self.assertIsNone(local.coverage_base())
            os.environ["BEAR_COVERAGE_BASE"] = "explicit"
            self.assertEqual(local.coverage_base(), "explicit")

    def test_coverage_is_a_full_check(self):
        steps = local.selected(["line coverage"], False)
        self.assertEqual(len(steps), 1)
        self.assertIn("tools/coverage.py", steps[0][1])
        self.assertIn("--base", steps[0][1])
        self.assertEqual(local.selected(["line coverage"], True), [])
