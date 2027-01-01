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

import compat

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


def survey_artifact():
    item = json.loads(artifact("example"))
    item["target"]["name"] = "survey"
    item["profile"]["test"] = False
    item["executable"] = "/tmp/instrumented-survey"
    return json.dumps(item)


class SurveyCoverageTests(unittest.TestCase):
    def test_native_reference_commands_are_bounded(self):
        for tool in ("ffmpeg", "ffprobe", "survey"):
            with patch.object(compat.sp, "run") as run:
                compat.run([tool, "media"])
                self.assertEqual(run.call_args.kwargs["timeout"], 400)

    def test_reference_timeouts_fail_the_named_case(self):
        case = {"name": "fragment.mp4", "path": Path("video")}
        for tool in ("ffmpeg", "ffprobe", "survey"):
            error = subprocess.TimeoutExpired([tool, "video"], 400)
            with patch.object(compat, "_compare", side_effect=error):
                row = compat.compare(case, Path("."))
            self.assertFalse(row["ok"])
            self.assertEqual(row["name"], case["name"])
            self.assertIn(tool + " timed out", row["error"])

    def test_only_the_non_test_survey_binary_is_accepted(self):
        survey = survey_artifact()
        answer = coverage.survey_binary(survey + "\n" + artifact("lib"))
        self.assertEqual(answer, Path("/tmp/instrumented-survey"))
        duplicate = survey + "\n" + survey
        harness = survey.replace("false", "true")
        other = survey.replace('"survey"', '"seek"')
        for invalid in ("", duplicate, harness, other):
            with self.assertRaises(ValueError):
                coverage.survey_binary(invalid)

    def test_builds_share_the_wrapper_unless_unit_only_is_requested(self):
        both = artifact("lib") + "\n" + artifact("bin")
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            with patch.object(coverage, "compile_targets") as targets:
                targets.side_effect = [both, survey_artifact(), both]
                programs = coverage.build(folder)
                self.assertEqual(set(programs), {"lib", "bin", "survey"})
                first, second = targets.call_args_list
                key = "RUSTC_WORKSPACE_WRAPPER"
                self.assertEqual(first.args[0][key], second.args[0][key])
                self.assertIn("--example", second.args)
                self.assertIn("survey", second.args)
                unit = coverage.build(folder, unit_only=True)
                self.assertEqual(set(unit), {"lib", "bin"})
                self.assertEqual(targets.call_count, 3)

    def test_coverage_requires_a_survey_profile_and_propagates_failure(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            programs = {"survey": Path("/tmp/instrumented-survey")}
            with patch.object(subprocess, "run") as run:
                with self.assertRaisesRegex(ValueError, "Missing survey"):
                    coverage.run_tests(folder, programs)
                command = run.call_args.args[0]
                self.assertEqual(command, [
                    sys.executable, coverage.ROOT / "tests/compat.py",
                    "--program", programs["survey"],
                ])
                self.assertTrue(run.call_args.kwargs["check"])
                pattern = run.call_args.kwargs["env"]["LLVM_PROFILE_FILE"]
                self.assertEqual(pattern, str(folder / "survey-%4m.profraw"))
                run.side_effect = subprocess.CalledProcessError(1, command)
                with self.assertRaises(subprocess.CalledProcessError):
                    coverage.run_tests(folder, programs)

    def test_separate_profiles_for_distinct_rust_test_builds(self):
        programs = {
            "lib": "library", "bin": "player",
            "repair": "repair", "rgb": "rgb", "seek": "seek",
        }
        cases = ["partial", "desktop", "rtp", "vc1", "repair"]
        traces = [
            "SF:src/lib.rs\nDA:1,0\nend_of_record",
            "SF:src/main.rs\nDA:2,1\nend_of_record",
            "SF:src/lib.rs\nDA:1,7\nend_of_record",
        ]
        root = Path("coverage")
        with (
            patch.object(coverage, "run_suite") as run,
            patch.object(coverage, "export", side_effect=traces) as export,
        ):
            run.side_effect = lambda folder, name, paths: [name + ".profraw"]
            profiles = coverage.run_tests(root, programs, cases)
            hits = coverage.collect(root, root, programs, profiles)
        self.assertEqual(hits, {
            ("src/lib.rs", 1): True, ("src/main.rs", 2): True,
        })
        self.check_groups(export.call_args_list)

    def check_groups(self, calls):
        lib, bin_test, examples = calls
        self.assertEqual(lib.args[2], {"lib": "library"})
        self.assertEqual(lib.args[3], ["lib.profraw", "partial.profraw"])
        self.assertEqual(bin_test.args[2], {"bin": "player"})
        self.assertEqual(bin_test.args[3], [
            "bin.profraw", "desktop.profraw", "rtp.profraw",
        ])
        self.assertEqual(set(examples.args[2]), {"repair", "rgb", "seek"})
        self.assertEqual(examples.args[3], ["vc1.profraw", "repair.profraw"])

    def test_empty_builds_and_profiles_cannot_be_combined(self):
        for info in [({}, {"lib": ["data"]}), ({"bin": "test"}, {})]:
            with self.assertRaisesRegex(ValueError, "Incomplete coverage"):
                coverage.collect(Path("."), Path("."), *info)

    def test_export_uses_all_objects_and_preserves_profile_errors(self):
        programs = {"lib": "library", "bin": "player", "survey": "survey"}
        with (
            patch.object(subprocess, "run") as merge,
            patch.object(coverage, "output") as export,
        ):
            folder = Path("coverage")
            coverage.export(folder, folder, programs, ["a", "b", "c"])
        self.assertEqual(merge.call_args.args[0][-3:], ["a", "b", "c"])
        self.assertIn("-failure-mode=any", merge.call_args.args[0])
        self.assertEqual(export.call_args.args[-5:], (
            "library", "-object", "player", "-object", "survey",
        ))

    def test_supplied_program_skips_build_and_keeps_missing_case_failure(self):
        args = ["compat.py", "--program", sys.executable]
        cases = [{"name": "a"}]
        with (
            patch.object(sys, "argv", args),
            patch.object(compat.sp, "run") as run,
            patch.object(compat, "select_cases") as select,
            patch.object(compat, "compare") as compare,
            contextlib.redirect_stdout(io.StringIO()),
        ):
            select.return_value = cases, ["a", "b"]
            compare.return_value = {"name": "a", "ok": True}
            self.assertTrue(compat.main())
            select.assert_called_once_with([])
            run.assert_not_called()
            expected = Path(sys.executable).resolve()
            self.assertEqual(compare.call_args.args[2], expected)

    def test_profile_write_errors_in_a_single_process_fail_the_survey(self):
        error = b"LLVM Profile Error: cannot write profile"
        result = subprocess.CompletedProcess([], 0, b'{}', error)
        case = {"name": "one", "path": Path("one")}
        with patch.object(compat, "run", return_value=result):
            row = compat.compare(case, Path("."))
        self.assertFalse(row["ok"])
        self.assertEqual(row["error"], error.decode())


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
        local = ["bear_player", "survey", "repair", "rgb", "seek"]
        crates = [*local, "build_script_build", "dependency", "pcm"]
        for name in crates:
            args = ["wrapper", "rustc", "--crate-name", name]
            with (
                patch.object(sys, "argv", args),
                patch.object(os, "execvp") as run,
            ):
                exec(coverage.WRAPPER, {})
            command = run.call_args.args[1]
            self.assertEqual("opt-level=1" in command, name in local)
            self.assertNotIn("debug-assertions=no", command)
            self.assertEqual(
                "instrument-coverage" in command,
                name in local,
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
