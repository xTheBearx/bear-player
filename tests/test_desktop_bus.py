"""Confirm that only unavailable desktop prerequisites skip the live test."""

import subprocess
import unittest
from unittest.mock import patch

import desktop_bus

DENIAL = (
    "dbus-daemon[42]: Failed to start message bus: Failed to open socket: "
    "Operation not permitted\ndbus-run-session: EOF reading address"
)


@patch("desktop_bus.sys.platform", "linux")
class DesktopBusTests(unittest.TestCase):
    def setUp(self):
        tool = patch("desktop_bus.shutil.which", return_value="/bin/tool")
        invoke = patch("desktop_bus.subprocess.run")
        self.which = tool.start()
        self.run = invoke.start()
        self.addCleanup(tool.stop)
        self.addCleanup(invoke.stop)

    def test_missing_tool_does_not_start_a_session(self):
        self.which.side_effect = ["/bin/launcher", "/bin/daemon", None]
        self.assertEqual(desktop_bus.missing(), "gdbus")
        self.run.assert_not_called()

    def test_denied_private_socket(self):
        self.run.return_value = subprocess.CompletedProcess(
            [], 127, stderr=DENIAL
        )
        self.assertIn("Operation not permitted", desktop_bus.missing())
        self.assertEqual(
            self.run.call_args.args[0], ["dbus-run-session", "--", "true"]
        )

    def test_other_results_still_require_the_real_test(self):
        for status, message in (
            (0, ""),
            (1, DENIAL),
            (127, "Failed to start message bus: bad configuration"),
            (127, "Permission denied"),
        ):
            with self.subTest(status=status, message=message):
                result = subprocess.CompletedProcess([], status, stderr=message)
                self.run.return_value = result
                self.assertIsNone(desktop_bus.missing())

    def test_probe_timeout_is_not_a_skip(self):
        self.run.side_effect = subprocess.TimeoutExpired(["test"], 5)
        self.assertIsNone(desktop_bus.missing())


if __name__ == "__main__":
    unittest.main()
