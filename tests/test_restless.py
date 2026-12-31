"""The menu and focus stress driver requires a real completion signal."""

import argparse
import subprocess
import unittest
from unittest.mock import patch

import restless


class FocusDriver(unittest.TestCase):
    def setUp(self):
        self.args = argparse.Namespace(seconds=25, focus=100)
        env = patch.object(restless, "environment", return_value={})
        self.enterContext(env)
        self.run_player = self.enterContext(patch("restless.subprocess.run"))

    def test_timeout_is_a_failure_with_the_seed(self):
        self.run_player.side_effect = subprocess.TimeoutExpired("test", 5)
        seed, success, note = restless.play("test", 6, self.args)
        self.assertEqual(seed, 6)
        self.assertFalse(success)
        self.assertIn("Timed out", note)
        self.assertGreater(self.run_player.call_args.kwargs["timeout"], 25)

    def test_exit_code_and_summary_are_both_required(self):
        summary = "8 rounds, 14 menus, 1 file dialogs, longest pause 40ms"
        for status, text, expected in (
            (0, "", False),
            (0, summary, True),
            (3, summary + "\nfault: window blocked", False),
        ):
            with self.subTest(status=status, text=text):
                result = subprocess.CompletedProcess([], status, text, "")
                self.run_player.return_value = result
                _, success, note = restless.play("test", 2, self.args)
                self.assertEqual(success, expected)
                if status:
                    self.assertIn("window blocked", note)
