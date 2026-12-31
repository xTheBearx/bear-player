"""Verify that Cargo cannot consume the network tests' playback timeout."""

import json
import unittest
from unittest.mock import patch

import network_player


class NetworkRunnerTests(unittest.TestCase):
    def test_cargo_output_must_include_the_test_binary(self):
        with self.assertRaises(RuntimeError):
            network_player.executable(['{"reason":"build-finished"}'])

    @patch("network_player.subprocess.run")
    @patch("network_player.subprocess.check_output")
    def test_network_deadlines_cover_only_the_named_test(self, build, run):
        artifact = {
            "reason": "compiler-artifact",
            "target": {"name": "bear-player"},
            "profile": {"test": True},
            "executable": "player tests",
        }
        name = "engine::tests::video_rtp"
        build.side_effect = [json.dumps(artifact), f"{name}: test\n"]
        player = network_player.build()
        for _ in range(2):
            player("video_rtp", {}, 35)
        self.assertEqual(build.call_count, 2)
        self.assertEqual(run.call_count, 2)
        run.assert_called_with(
            ["player tests", "--ignored", "--exact", name],
            env={}, check=True, timeout=35,
        )
        with self.assertRaises(RuntimeError):
            player("absent", {}, 35)
        self.assertEqual(run.call_count, 2)


if __name__ == "__main__":
    unittest.main()
