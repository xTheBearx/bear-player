"""Ensure only validated hardware runs contribute GPU performance data."""

import json
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

import gpu_benchmark as bench
import graphics
from graphics_report import speed

DEVICE = "VA-API test"
SAMPLE = {
    "device": DEVICE,
    "timed_device": DEVICE,
    "pictures": 48,
    "decoded_by_card": 47,
    "compared": 64,
    "compared_from_card": 63,
    "differing": 0,
    "largest_difference": 0,
    "processor_ms": 470,
    "card_ms": 235,
}


class VerifiedTiming(unittest.TestCase):
    def setUp(self):
        self.args = SimpleNamespace(
            tool=Path("hardware"), card=1, repeat=3, files=[Path("a.mp4")]
        )

    def test_skip_absent_device_without_launching_software(self):
        with (
            patch.object(bench, "probe", return_value=[]),
            patch.object(graphics, "decode") as decode,
        ):
            status, result = bench.measure(self.args)
        self.assertEqual(status, 2)
        self.assertEqual(result["videos"], [])
        decode.assert_not_called()

    def test_use_selected_adapter_and_validate_even_the_warmup(self):
        self.args.card = 2
        devices = json.dumps({"devices": ["other", DEVICE]})
        fallback = json.dumps(dict(SAMPLE, decoded_by_card=0))
        answers = [(0, devices, ""), (0, fallback, "")]
        with (
            patch.object(graphics, "run", side_effect=answers) as run,
            self.assertRaisesRegex(ValueError, "partial hardware"),
        ):
            bench.measure(self.args)
        self.assertEqual(run.call_args.args[-1], {"BEAR_CARD": "2"})

    def test_remove_warmup_then_take_median(self):
        trials = [dict(SAMPLE, card_ms=n) for n in (10, 235, 470, 100)]
        with (
            patch.object(bench, "probe", return_value=[DEVICE]),
            patch.object(graphics, "decode", side_effect=trials),
        ):
            status, result = bench.measure(self.args)
        self.assertEqual(status, 0)
        video = result["videos"][0]
        self.assertEqual(video["median_gpu_fps"], 200)
        self.assertEqual(video["median_cpu_fps"], 100)
        self.assertEqual(video["runs"], trials[1:])

    def test_no_gpu_speed_for_unverified_or_fallback_runs(self):
        updates = [
            {"decoded_by_card": 0, "device": None},
            {"decoded_by_card": 46},
            {"compared_from_card": 62},
            {"timed_device": "another device"},
            {"pictures": 1, "decoded_by_card": 0},
            {"card_ms": None},
            {"card_ms": float("nan")},
            {"error": "failed"},
        ]
        for update in updates:
            with self.subTest(update):
                row = SAMPLE | update
                self.assertEqual(speed(row, "card_ms"), "")
                with self.assertRaises(ValueError):
                    bench.validate(row, DEVICE)
        self.assertEqual(speed(SAMPLE, "card_ms"), "200")

    def test_reject_failed_run_after_warmup(self):
        bad = dict(SAMPLE, differing=1, largest_difference=1)
        with (
            patch.object(bench, "probe", return_value=[DEVICE]),
            patch.object(graphics, "decode", side_effect=[SAMPLE, SAMPLE, bad]),
            self.assertRaisesRegex(ValueError, "did not match"),
        ):
            bench.measure(self.args)

    def test_no_legacy_record_in_strict_results(self):
        old = SAMPLE.copy()
        del old["timed_device"]
        self.assertEqual(speed(old, "card_ms"), "200")
        with self.assertRaisesRegex(ValueError, "outdated"):
            bench.validate(old, DEVICE)
