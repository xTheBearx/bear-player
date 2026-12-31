"""Regression tests for source coverage, lint failures and PCM checks."""

import json
import sys
import tempfile
import unittest
from pathlib import Path
from subprocess import CompletedProcess
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import code_map
from codec_cases import avc
from codec_cases.reference import Reference
import lint
import pcm_reference
import quality
import repair


class MapTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.map = self.root / "docs" / "CODE-MAP.md"
        self.map.parent.mkdir()
        self.map.write_text("Manual\n" + code_map.MARK)
        self.file = self.root / "example.rs"

    def test_new_missing_and_stale_descriptions(self):
        self.file.write_text("#[cfg(test)]\nfn f() {}\n")
        with self.assertRaisesRegex(ValueError, "example.rs"):
            code_map.check(self.root, write=True)
        self.file.write_text("// First | part. Extra.\n")
        code_map.check(self.root, write=True)
        text = self.map.read_text()
        self.assertTrue(text.startswith("Manual\n"))
        self.assertIn("First &#124; part.", text)
        self.assertNotIn("Extra", text)
        self.file.write_text("// New purpose.\n")
        with self.assertRaisesRegex(ValueError, "Stale"):
            code_map.check(self.root)
        self.assertEqual(self.map.read_text(), text)

    def test_headers_build_output_and_missing_marker(self):
        text = '#!/usr/bin/python3\n"""Read inputs."""\n'
        self.assertEqual(code_map.opening(text, ".py"), "Read inputs.")
        output = self.root / "target"
        output.mkdir()
        (output / "ignored.rs").touch()
        self.assertEqual(list(code_map.sources(self.root)), [])
        with self.assertRaises(ValueError):
            code_map.render(self.root, "no marker")


class RepairChecks(unittest.TestCase):
    def test_failed_repair_retains_decoder_message(self):
        with (
            tempfile.TemporaryDirectory() as folder,
            patch.object(repair, "record"),
            patch.object(repair, "cut"),
            patch.object(repair, "repair", return_value=(1, "no match", 1)),
            patch.object(repair, "run") as probe,
        ):
            probe.return_value.stdout = ""
            faults, _ = repair.search("hevc-1080p25", Path(folder))
            self.assertEqual(faults, ["no match"])
            probe.assert_not_called()

    def test_probe_rate_and_invalid_output(self):
        with patch.object(repair, "run") as probe:
            probe.return_value.returncode = 0
            probe.return_value.stdout = "1920,1080,30000/1001\n"
            size, rate = repair.video_format("test")
            self.assertEqual(size, "1920,1080")
            self.assertAlmostEqual(float(rate), 30000 / 1001)
            for raw in ("", "1920,1080,0/0", "1920,1080,0", "malformed"):
                probe.return_value.stdout = raw
                with self.subTest(raw=raw), self.assertRaises(ValueError):
                    repair.video_format("test")


class LintToolchainTests(unittest.TestCase):
    @patch("lint.subprocess.run")
    def test_pinned_toolchain_precedes_the_build_compiler(self, run):
        pinned = ["rustup", "run", "1.101.0", "cargo", "clippy"]
        run.return_value = CompletedProcess([], 0, "clippy 0.1.101 (build)")
        self.assertEqual(lint.command(), pinned)
        self.assertEqual(run.call_args.args[0], [*pinned, "--version"])

    @patch("lint.subprocess.run")
    def test_matching_standalone_install_without_rustup(self, run):
        correct = CompletedProcess([], 0, "clippy 0.1.101")
        run.side_effect = [FileNotFoundError(), correct]
        self.assertEqual(lint.command(), ["cargo", "clippy"])

    @patch("lint.subprocess.run")
    def test_old_compiler_cannot_pass_the_lint_gate(self, run):
        missing = CompletedProcess([], 1, "")
        old = CompletedProcess([], 0, "clippy 0.1.93")
        run.side_effect = [missing, old]
        with patch("sys.stderr"):
            self.assertEqual(lint.main([]), 2)
        self.assertEqual(run.call_count, 2)


class WidthTests(unittest.TestCase):
    def report(self, entries):
        counts = {key: 0 for key in quality.LEVELS}
        for entry in entries:
            counts[entry["level"]] += 1
        return dict(passed=not entries, findings=entries, counts=counts)

    def test_only_rust_width_recommendations_through_100_are_accepted(self):
        sample = dict(
            path="src/test.rs", rule="line_length",
            value=100, level="recommended",
        )
        allowed = [sample, dict(sample, value=81)]
        retained = [
            dict(sample, value=101),
            dict(sample, level="required"),
            dict(sample, level="advisory"),
            dict(sample, path="tools/test.py"),
            dict(sample, rule="function_lines"),
        ]
        raw = self.report(allowed + retained)
        result = quality.player_report(raw)
        self.assertFalse(result["passed"])
        self.assertEqual(result["findings"], retained)
        self.assertEqual(result["counts"]["recommended"], 3)
        self.assertEqual(raw["counts"]["recommended"], 5)
        self.assertTrue(quality.player_report(self.report(allowed))["passed"])

    def test_missing_findings_or_unexplained_failure_cannot_pass(self):
        raw = self.report([])
        raw["passed"] = False
        with self.assertRaises(RuntimeError):
            quality.player_report(raw)
        raw["counts"]["required"] = 1
        with self.assertRaises(RuntimeError):
            quality.player_report(raw)


class QualityTests(unittest.TestCase):
    def test_nested_guide_prose_does_not_hide_a_value_change(self):
        with tempfile.TemporaryDirectory() as tmp:
            design = Path(tmp)
            source = design / "tokens.json"
            snapshot = design / "local.json"
            source.write_text(
                '{"overlay":{"about":"floating controls","track":"#70757e"}}'
            )
            snapshot.write_text('{"overlay":{"track":"#70757e"}}')
            quality.check_tokens(design, snapshot)
            snapshot.write_text('{"overlay":{"track":"#70757f"}}')
            with self.assertRaisesRegex(ValueError, "Bundled tokens"):
                quality.check_tokens(design, snapshot)

    def test_display_values_match_the_external_pin(self):
        with tempfile.TemporaryDirectory() as tmp:
            design = Path(tmp)
            source = design / "tokens.json"
            snapshot = design / "local.json"
            source.write_text('{"about": "guide", "version": 1, "delay": 500}')
            snapshot.write_text('{"version": 1, "delay": 500}')
            quality.check_tokens(design, snapshot)
            snapshot.write_text('{"version": 1, "delay": 501}')
            with self.assertRaisesRegex(ValueError, "Bundled tokens"):
                quality.check_tokens(design, snapshot)

    def test_raw_and_incomplete_scan(self):
        with patch.object(quality.subprocess, "run") as run:
            run.return_value.returncode = 1
            run.return_value.stdout = b'{"passed":false}'
            report = quality.source_report(Path("."))
            self.assertFalse(report["passed"])
            self.assertNotIn("--baseline", run.call_args.args[0])
            run.return_value.returncode = 2
            with self.assertRaises(RuntimeError):
                quality.source_report(Path("."))
            args = run.call_args.args[0]
            self.assertNotIn("--baseline", args)
            for option in ("--parsers", "advisory"):
                self.assertIn(option, args)

    def test_no_implicit_baseline(self):
        response = b'{"passed":true,"baseline_matches":1}'
        with patch.object(quality.subprocess, "run") as run:
            run.return_value = CompletedProcess([], 0, response)
            with self.assertRaisesRegex(RuntimeError, "baseline"):
                quality.source_report(Path("."))

    def test_clippy_repeats_and_locations(self):
        key = ("src/test.rs", "clippy::example", "example()")
        span = dict(file_name=key[0], line_start=1, column_start=2,
                    is_primary=True, text=[dict(text=key[2])])
        message = dict(level="warning", spans=[span], code=dict(code=key[1]))
        record = dict(reason="compiler-message", message=message)
        key = lint.diagnostic(message)[0]
        raw = json.dumps(record)
        span["line_start"] = 9
        current = lint.warnings([raw, raw, json.dumps(record)])
        self.assertEqual(current[key], 2)
        span["line_start"] = 1
        span["column_start"] = 3
        current = lint.warnings([raw, raw, json.dumps(record)])
        self.assertEqual(current[key], 2)

    def test_compiler_warning_and_forced_lints_are_blocking(self):
        span = dict(file_name="src/lib.rs", line_start=7, column_start=1,
                    is_primary=True)
        message = dict(level="warning", spans=[span], code=dict(code="unused"))
        warning = json.dumps(dict(reason="compiler-message", message=message))
        with (
            patch.object(lint, "command", return_value=["cargo", "clippy"]),
            patch.object(lint.subprocess, "run") as run,
            patch("sys.stdout"),
        ):
            run.return_value = CompletedProcess([], 0, warning)
            self.assertEqual(lint.main([]), 1)
            flags = run.call_args.args[0]
            self.assertEqual(flags.count("--force-warn"), 3)
            self.assertIn("clippy::too_many_arguments", flags)
            self.assertIn("clippy::let_unit_value", flags)
            self.assertIn("clippy::manual_clamp", flags)

    def test_tracing_and_sample_checks_share_the_isolated_build(self):
        examples = Path("isolated") / "release" / "examples"
        rig = Reference(Path("media"), examples)
        with patch("codec_cases.reference.sp.run") as run:
            run.return_value.stderr = b'WMA_MODES ["voice"]'
            rig.check_modes("sample.wma", "voice")
            traced = run.call_args.args[0][0]
            self.assertEqual(traced.parent, examples)
            run.return_value.stderr = b""
            with self.assertRaises(AssertionError):
                rig.check_modes("sample.wma", "voice")
        with patch("codec_cases.reference.sp.check_output") as output:
            rig.example("pcm", "sample.wma")
            self.assertEqual(output.call_args.args[0][0], traced)

    def test_timing_uses_the_same_isolated_suite(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            rig = Reference(root, root / "executables")
            with (
                patch("sync.check") as check,
                patch.object(rig, "example", return_value=b""),
                patch("builtins.print"),
            ):
                avc.lifetime(rig)
            check.assert_called_once_with(root / "timing", rig.binary("sync"))

    def test_missing_or_slow_pcm_comparison_fails(self):
        expected = dict(cases=8, frames=20, differences=0, max_seconds=3)
        actual = dict(cases=8, frames=20, differences=0, seconds=3)
        pcm_reference.validate(expected, actual)
        for key, bad in dict(cases=7, frames=19, differences=1,
                             seconds=3.01).items():
            with self.subTest(key=key), self.assertRaises(ValueError):
                pcm_reference.validate(expected, {**actual, key: bad})


if __name__ == "__main__":
    unittest.main()
