"""Keep non-interactive player coverage tied to real, successful workloads."""

import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from test_coverage import artifact, coverage, survey_artifact

TOOL = coverage.ROOT / "tools" / "coverage_scenarios.py"
spec = importlib.util.spec_from_file_location("workloads", TOOL)
jobs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(jobs)


def arguments(*args):
    argv = ["coverage", "--base", "HEAD", *args]
    with patch.object(sys, "argv", argv):
        return coverage.arguments()


def example(name):
    return survey_artifact().replace("survey", name)


class Options(unittest.TestCase):
    def test_linux_default_exercises_worker_ui_and_reference_programs(self):
        with patch.object(sys, "platform", "linux"):
            self.assertEqual(
                arguments().scenarios,
                [
                    "desktop", "worker", "partial", "rtp",
                    "repair", "vc1", "survey",
                ],
            )
        with patch.object(sys, "platform", "darwin"):
            self.assertEqual(arguments().scenarios, ["repair", "vc1", "survey"])
        self.assertEqual(arguments("--unit-only").scenarios, [])

    def test_selecting_individual_jobs_checks_for_conflicting_options(self):
        args = arguments(
            "--scenario",
            "worker",
            "--scenario",
            "vc1",
            "--scenario",
            "worker",
            "--worker",
            "player",
        )
        self.assertEqual(args.scenarios, ["worker", "vc1"])
        self.assertEqual(args.worker, Path("player"))
        for other in [("--unit-only",), ("--worker", "player")]:
            with contextlib.redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    arguments("--scenario", "desktop", *other)

    def test_instrument_only_the_selected_examples(self):
        both = artifact("lib") + "\n" + artifact("bin")
        expected = ["repair", "rgb", "seek"]
        examples = "\n".join(example(name) for name in expected)
        with (
            tempfile.TemporaryDirectory() as temp,
            patch.object(coverage, "compile_targets") as targets,
        ):
            targets.side_effect = [both, examples]
            paths = coverage.build(
                Path(temp), scenarios=[
                    "desktop", "worker", "partial", "rtp", "repair", "vc1",
                ]
            )
            self.assertEqual(list(paths), ["lib", "bin", *expected])
            self.assertEqual(
                targets.call_args.args[1:],
                (
                    "build",
                    "--example",
                    "repair",
                    "--example",
                    "rgb",
                    "--example",
                    "seek",
                ),
            )

    def test_scenarios_choose_the_correct_instrumented_tests(self):
        paths = {"lib": "library", "bin": "desktop", "rgb": "a", "seek": "b"}
        self.assertEqual(coverage.command("vc1", paths)[-2:], ["a", "b"])
        self.assertEqual(coverage.command("partial", paths)[-1], paths["lib"])
        self.assertEqual(coverage.command("rtp", paths)[-1], paths["bin"])

    def test_profile_errors_fail_even_when_unit_tests_passed(self):
        error = b"LLVM Profile Error: cannot write counters"
        result = subprocess.CompletedProcess([], 0, b"", error)
        with (
            tempfile.TemporaryDirectory() as temp,
            contextlib.redirect_stderr(io.StringIO()),
            patch.object(subprocess, "run", return_value=result),
        ):
            folder = Path(temp)
            for kind in ("lib", "bin"):
                (folder / f"{kind}-1.profraw").write_bytes(b"old")
                with self.assertRaisesRegex(ValueError, "Profile write"):
                    coverage.run_suite(folder, kind, {kind: "tests"})

    def test_worker_binary_gets_no_coverage_wrapper_or_export_object(self):
        item = json.loads(artifact("bin"))
        item["target"]["name"] = "bear-player"
        item["profile"]["test"] = False
        item["executable"] = sys.executable
        programs = {"lib": "library", "bin": "tests"}
        with (
            patch.dict(os.environ, clear=True),
            patch.object(coverage, "compile_targets") as compile_worker,
            patch.object(coverage, "run_suite", return_value=[]) as run,
        ):
            compile_worker.return_value = json.dumps(item)
            coverage.run_tests(Path("."), programs, ["worker"])
        compile_worker.assert_called_once_with(
            {}, "build", "--bin", "bear-player"
        )
        paths = run.call_args.args[2]
        self.assertNotIn("worker", programs)
        expected = ["tests", Path(sys.executable).resolve()]
        self.assertEqual(coverage.command("worker", paths)[-2:], expected)
        with self.assertRaises(ValueError):
            coverage.worker_binary(Path("."))

    def test_repair_threads_are_local_and_respect_user_settings(self):
        with (
            tempfile.TemporaryDirectory() as temp,
            patch.dict(os.environ, clear=True),
            contextlib.redirect_stdout(io.StringIO()),
            patch.object(subprocess, "run") as run,
        ):
            folder = Path(temp)
            run.return_value = subprocess.CompletedProcess([], 0, b"", b"")
            paths = {"repair": "repair", "bin": "player"}
            for name in paths:
                (folder / f"{name}-0.profraw").write_bytes(b"data")
            coverage.run_suite(folder, "repair", paths)
            self.assertEqual(run.call_args.kwargs["env"]["BEAR_THREADS"], "3")
            coverage.run_suite(folder, "bin", paths)
            self.assertNotIn("BEAR_THREADS", run.call_args.kwargs["env"])
            os.environ["BEAR_THREADS"] = "2"
            coverage.run_suite(folder, "repair", paths)
            self.assertEqual(run.call_args.kwargs["env"]["BEAR_THREADS"], "2")

    def test_every_selected_suite_requires_its_own_nonempty_profile(self):
        roles = ("lib", "bin", "worker", "repair", "rgb", "seek", "survey")
        paths = {role: role for role in roles}
        with (
            tempfile.TemporaryDirectory() as temp,
            contextlib.redirect_stdout(io.StringIO()),
            patch.object(subprocess, "run") as run,
        ):
            folder = Path(temp)
            for name in coverage.SCENARIOS:
                profile = folder / f"{name}-0.profraw"
                profile.touch()
                with self.assertRaisesRegex(ValueError, f"Missing {name}"):
                    coverage.run_suite(folder, name, paths)
                profile.write_bytes(b"data")
                self.assertEqual(
                    coverage.run_suite(folder, name, paths), [profile]
                )
                options = run.call_args.kwargs
                self.assertTrue(options["check"])
                self.assertGreater(options["timeout"], 0)
                pattern = options["env"]["LLVM_PROFILE_FILE"]
                compact = name in ("repair", "vc1", "survey")
                ending = "%4m.profraw" if compact else "%m-%p.profraw"
                self.assertEqual(pattern, str(folder / f"{name}-{ending}"))


class Scenarios(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.home = Path(temporary.name)
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def exercise(self, label, lines, error="", code=0):
        result = subprocess.CompletedProcess([], code, "\n".join(lines), error)
        with patch.object(subprocess, "run", return_value=result) as run:
            jobs.exercise("binary", label, self.home, {})
        return run.call_args.args[0]

    def test_require_real_successes_for_rust_ignored_test_groups(self):
        lines = [f"test {jobs.PROCESS}case{i} ... ok" for i in range(6)]
        with self.assertRaisesRegex(RuntimeError, "5 of at least 6"):
            self.exercise(jobs.PROCESS, lines[:-1])
        command = self.exercise(jobs.PROCESS, lines)
        self.assertIn("--ignored", command)
        self.assertNotIn("--exact", command)
        with self.assertRaises(RuntimeError):
            self.exercise(jobs.MENU, ["running 0 tests"])
        ok = [f"test {jobs.MENU} ... ok"]
        self.assertIn("--exact", self.exercise(jobs.MENU, ok))
        with self.assertRaisesRegex(RuntimeError, "Profile write"):
            self.exercise(jobs.MENU, ok, "LLVM Profile Error: disk full")
        with self.assertRaises(subprocess.CalledProcessError):
            self.exercise(jobs.MENU, ok, code=1)

    def test_real_worker_uses_private_settings_and_dummy_drivers(self):
        env = {
            "DBUS_SESSION_BUS_ADDRESS": "session",
            "BEAR_TEST_WORKER": "stale",
            "SDL_VIDEODRIVER": "x11",
            "LLVM_PROFILE_FILE": "wanted",
        }
        with patch.dict(os.environ, env), patch.object(jobs, "exercise") as run:
            jobs.worker(self.home, "tests", Path("player"))
        self.assertEqual(
            [call.args[1] for call in run.call_args_list],
            [jobs.PROCESS, jobs.MENU],
        )
        private = run.call_args.args[3]
        self.assertEqual(private["BEAR_TEST_WORKER"], "player")
        self.assertEqual(private["HOME"], str(self.home))
        self.assertEqual(private["SDL_VIDEODRIVER"], "dummy")
        self.assertEqual(private["LLVM_PROFILE_FILE"], "wanted")
        self.assertNotIn("DBUS_SESSION_BUS_ADDRESS", private)

    def test_desktop_requires_a_new_window_capture_before_stress_tests(self):
        settings = {
            "PATH": "",
            "BEAR_PLAY": "input",
            "BEAR_SEED": "1",
            "BEAR_SECONDS": "6",
            "BEAR_FOCUS": "12",
        }

        def render(binary, label, folder, env):
            if label == jobs.SNAPSHOT:
                self.assertEqual(env["BEAR_SCREENSHOT_MEDIA"], "input")
                (folder / "target" / "player-dark.png").write_bytes(data)

        with (
            patch("restless.environment", return_value=settings),
            patch.object(jobs, "exercise", side_effect=render) as run,
        ):
            data = b"invalid"
            with self.assertRaisesRegex(ValueError, "not captured"):
                jobs.desktop(self.home, "tests")
            self.assertEqual(run.call_count, 1)
            run.reset_mock()
            data = b"\x89PNG\r\n\x1a\n"
            jobs.desktop(self.home / "target", "tests")
            labels = [call.args[1] for call in run.call_args_list]
            self.assertEqual(
                labels, [jobs.SNAPSHOT, jobs.FOCUS, jobs.MIXED, jobs.DISPLAY]
            )

    def test_repair_requires_all_reference_comparisons(self):
        with (
            patch("repair_cases.media.TOOL", None),
            patch("repair.exercise") as run,
        ):
            for results in ([13], [14, 0]):
                run.side_effect = results
                with self.assertRaisesRegex(RuntimeError, "Incomplete"):
                    jobs.repair(self.home, Path("repair"))
            run.reset_mock()
            run.side_effect = [14, 1]
            jobs.repair(self.home, Path("repair"))
            concurrent, alone = run.call_args_list
            self.assertEqual(alone.args[0], [("islands", "avc-aac.mp4")])
            cases = concurrent.args[0] + alone.args[0]
            self.assertEqual(len(set(cases)), 15)
            self.assertEqual(len(cases), 15)
            self.assertIn(("islands", "sound.mp3"), cases)
            self.assertIn(("islands", "avc.h264"), cases)
            self.assertIn(("islands", "divx3-torn.avi"), cases)
            self.assertIn(("islands", "avc-aac.mkv"), cases)
            self.assertIn(("islands", "vp9-opus.webm"), cases)
            self.assertIn(("given", "hevc-pcm.mov"), cases)
            self.assertIn(("given", "avc-aac.mp4"), cases)
            self.assertIn(("islands", "avc-aac.ts"), cases)


if __name__ == "__main__":
    unittest.main()
