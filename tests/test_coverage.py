"""Guard line counting, Git diff selection and missing coverage inputs."""

import contextlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

TOOL = Path(__file__).resolve().parents[1] / "tools" / "coverage.py"
spec = importlib.util.spec_from_file_location("player_coverage", TOOL)
coverage = importlib.util.module_from_spec(spec)
spec.loader.exec_module(coverage)


def artifact(kind):
    return json.dumps({
        "reason": "compiler-artifact",
        "target": {"name": "bear_player", "kind": [kind]},
        "profile": {"test": True},
        "executable": f"/tmp/{kind}",
    })


class CoverageTests(unittest.TestCase):
    def test_diff_uses_new_line_numbers_for_changes_and_ignores_deletions(self):
        patch_text = """diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -8,2 +8 @@
-old
-text
+new
@@ -21,0 +20,3 @@ fn other()
@@ -40,3 +42,0 @@
diff --git a/src/old.rs b/src/old.rs
--- a/src/old.rs
+++ /dev/null
@@ -1,2 +0,0 @@
diff --git a/src/extra.rs b/src/extra.rs
--- /dev/null
+++ b/src/extra.rs
@@ -0,0 +1,2 @@
"""
        expected = {"src/lib.rs": {8, 20, 21, 22}, "src/extra.rs": {1, 2}}
        self.assertEqual(coverage.parse_diff(patch_text), expected)
        with self.assertRaises(ValueError):
            coverage.parse_diff("+++ b/src/lib.rs\n@@ broken @@")

    def test_untracked_rust_fails_and_changed_content_is_identified(self):
        with patch.object(coverage, "output", return_value="src/new.rs\0"):
            with self.assertRaises(ValueError):
                coverage.snapshot("HEAD")
        patch_text = "+++ b/src/lib.rs\n@@ -1 +1 @@\n+"
        replies = ["", patch_text + "alpha", "", patch_text + "beta"]
        with patch.object(coverage, "output", side_effect=replies):
            before, after = coverage.snapshot("HEAD"), coverage.snapshot("HEAD")
        self.assertEqual(before[0], after[0])
        self.assertNotEqual(before[1], after[1])

    def test_merge_line_mappings_only_once_across_binaries(self):
        trace = f"""SF:{coverage.ROOT / 'src/lib.rs'}
DA:8,0
DA:9,0
end_of_record
SF:src/lib.rs
DA:8,1,checksum
DA:20,4
end_of_record
SF:src/main.rs
DA:2,1
end_of_record
SF:../another/src/lib.rs
DA:20,3
end_of_record
"""
        changed = {"src/lib.rs": {8, 9, 200}, "src/windows.rs": {10}}
        report = coverage.measure(coverage.parse_lcov(trace), changed)
        self.assertEqual(report["overall"], (3, 4))
        self.assertEqual(report["changed"], (1, 2))
        self.assertEqual(report["missed_changes"], {"src/lib.rs": [9]})
        self.assertEqual(report["unmapped_files"], ["src/windows.rs"])
        self.assertEqual(coverage.measurements(report), {
            "overall_coverage_percent": 75, "changed_coverage_percent": 50,
        })

    def test_both_limits_apply_before_rounding(self):
        with contextlib.redirect_stdout(io.StringIO()):
            for all_hits, new_hits, ok in [
                (80000, 85000, True),
                (79999, 85000, False),
                (80000, 84999, False),
            ]:
                report = {
                    "overall": (all_hits, 100000),
                    "changed": (new_hits, 100000),
                    "unmapped_files": [],
                }
                self.assertEqual(coverage.passed(report), ok)

    def test_missing_profiles_and_incomplete_mappings_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            with patch.object(subprocess, "run"):
                with self.assertRaisesRegex(ValueError, "Missing lib"):
                    coverage.run_tests(Path(tmp), {"lib": "lib"})
        for line in ["", "DA:1", "DA:0,2", "DA:1,-2", "DA:1,bad"]:
            with self.assertRaises(ValueError):
                coverage.parse_lcov(f"SF:src/lib.rs\n{line}\nend_of_record")
        with self.assertRaises(ValueError):
            coverage.parse_lcov("SF:src/lib.rs\nDA:1,1")
        hits = {("src/lib.rs", 1): True}
        with self.assertRaises(ValueError):
            coverage.measure(hits, {})
        hits["src/main.rs", 1] = True
        with self.assertRaises(ValueError):
            coverage.measure(hits, {"src/new.rs": {1}})

    def test_require_exactly_one_of_each_cargo_test_target(self):
        lib = artifact("lib")
        both = lib + "\n" + artifact("bin")
        self.assertEqual(set(coverage.binaries(both)), {"lib", "bin"})
        for incomplete in [lib, "", both + "\n" + lib]:
            with self.assertRaises(ValueError):
                coverage.binaries(incomplete)

    def test_only_workspace_player_crates_receive_instrumentation(self):
        for name in ["bear_player", "build_script_build", "dependency"]:
            args = ["wrapper", "rustc", "--crate-name", name]
            with (
                patch.object(sys, "argv", args),
                patch.object(os, "execvp") as run,
            ):
                exec(coverage.WRAPPER, {})
            command = run.call_args.args[1]
            self.assertEqual(
                "instrument-coverage" in command, name == "bear_player"
            )

    def test_missing_llvm_tools_and_omitted_base_fail(self):
        with tempfile.TemporaryDirectory() as tmp:
            answers = ["host: test-host", tmp]
            with patch.object(coverage, "output", side_effect=answers):
                with self.assertRaisesRegex(ValueError, "llvm-tools"):
                    coverage.llvm_tools()
        with contextlib.redirect_stderr(io.StringIO()):
            with patch.object(sys, "argv", ["coverage"]):
                with self.assertRaises(SystemExit):
                    coverage.main()


if __name__ == "__main__":
    unittest.main()
