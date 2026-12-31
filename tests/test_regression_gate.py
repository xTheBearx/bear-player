"""A missing mandatory step or sample cannot silently pass."""

import contextlib
import io
import unittest
from unittest.mock import patch

import compat
import local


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

    def test_missing_tool_and_empty_selection(self):
        steps = [("native", [], "Wine", True, {})]
        with patch.object(local, "STEPS", steps):
            for word in ("native", "typo"):
                with patch("sys.argv", ["local.py", word]):
                    self.assertEqual(local.main(), 2)

    def test_no_waiver_in_full_run(self):
        steps = {name: command for name, command, *_ in local.STEPS}
        for name in ("source standard", "lint"):
            self.assertIn("--raw", steps[name])
