#!/usr/bin/env python3
"""Measure Rust line coverage from unit tests and real playback scenarios."""

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HUNK = re.compile(r"^@@ -[0-9]+(?:,[0-9]+)? \+([0-9]+)(?:,([0-9]+))? @@")
LIMITS = {"overall": 80, "changed": 85}
SCENARIOS = {
    "desktop": ("bin",),
    "worker": ("bin", "worker"),
    "partial": ("lib",),
    "rtp": ("bin",),
    "repair": ("repair",),
    "vc1": ("rgb", "seek"),
    "survey": ("survey",),
}
TIMEOUTS = {
    "desktop": 900, "worker": 600, "partial": 1800, "rtp": 300,
    "repair": 2400, "vc1": 7200,
}
WRAPPER = """#!/usr/bin/env python3
import os
import sys

rustc, *args = sys.argv[1:]
if "--crate-name" in args:
    crate = args[args.index("--crate-name") + 1]
    if crate in ("bear_player", "survey", "repair", "rgb", "seek"):
        # Keep debug assertions and the same deadlines as ordinary playback.
        args.extend(["-C", "instrument-coverage", "-C", "opt-level=1"])
os.execvp(rustc, [rustc, *args])
"""


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def resolve(ref):
    return output(
        "git", "rev-parse", "--verify", "--end-of-options", ref + "^{commit}"
    )


def hunk(line):
    match = HUNK.match(line)
    if not match:
        raise ValueError("Cannot read Git hunk")
    start = int(match[1])
    count = int(match[2] or 1)
    return range(start, start + count)


def parse_diff(patch):
    changes = {}
    path = None
    for line in patch.splitlines():
        if line.startswith("diff --git "):
            path = None
        elif line.startswith("+++ "):
            name = line[4:].rstrip("\t")
            if name == "/dev/null":
                continue
            if not name.startswith("b/src/"):
                raise ValueError(f"Unrecognised Git path {name}")
            path = name[2:] if name.endswith(".rs") else None
        elif line.startswith("@@"):
            lines = hunk(line)
            if path and lines:
                changes.setdefault(path, set()).update(lines)
    return changes


def snapshot(base):
    untracked = output(
        "git", "ls-files", "--others", "--exclude-standard", "-z", "--", "src"
    )
    if any(p.endswith(".rs") for p in untracked.split("\0")):
        raise ValueError("Stage new Rust files so Git can measure their diff")
    patch = output(
        "git", "-c", "core.quotePath=false", "diff", "-U0", "--no-color",
        "--no-ext-diff", "--no-renames", "--dst-prefix=b/", base, "--", "src"
    )
    return parse_diff(patch), hashlib.sha256(patch.encode()).hexdigest()


def llvm_tools():
    host = next(
        (s[6:] for s in output("rustc", "-vV").splitlines()
         if s.startswith("host: ")), None
    )
    if not host:
        raise ValueError("Cannot identify the rustc host")
    root = Path(output("rustc", "--print", "sysroot"))
    folder = root / "lib" / "rustlib" / host / "bin"
    for tool in ("llvm-cov", "llvm-profdata"):
        if not os.access(folder / tool, os.X_OK):
            raise ValueError("Run rustup component add llvm-tools-preview")
    return host, folder


def binaries(messages):
    found = {}
    for line in messages.splitlines():
        item = json.loads(line)
        if item["reason"] != "compiler-artifact":
            continue
        if not item["profile"]["test"] or not item["executable"]:
            continue
        target = item["target"]
        kind = target["kind"][0]
        if target["name"].replace("-", "_") != "bear_player":
            continue
        if kind in found:
            raise ValueError(f"Duplicate {kind} test executable")
        found[kind] = Path(item["executable"])
    if set(found) != {"lib", "bin"}:
        raise ValueError("Missing library or player test executable")
    return found


def executable(messages, name, kind="example"):
    programs = []
    for line in messages.splitlines():
        item = json.loads(line)
        if item["reason"] != "compiler-artifact":
            continue
        target = item["target"]
        if target["kind"] != [kind] or target["name"] != name:
            continue
        if item["executable"] and not item["profile"]["test"]:
            programs.append(Path(item["executable"]))
    if len(programs) != 1:
        raise ValueError(f"Expected one {name} executable")
    return programs[0]


def survey_binary(messages):
    return executable(messages, "survey")


def compile_targets(env, *targets):
    args = ["cargo", *targets, "--locked", "--message-format=json"]
    result = subprocess.run(
        args, cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True, check=False
    )
    if result.returncode:
        for line in result.stdout.splitlines():
            item = json.loads(line)
            if item["reason"] == "compiler-message":
                print(item["message"]["rendered"], file=sys.stderr)
        result.check_returncode()
    return result.stdout


def build(folder, unit_only=False, scenarios=("survey",)):
    wrapper = folder / "coverage-rustc"
    wrapper.write_text(WRAPPER)
    wrapper.chmod(0o700)
    env = dict(os.environ, RUSTC_WORKSPACE_WRAPPER=str(wrapper))
    tests = compile_targets(
        env, "test", "--no-run", "--lib", "--bin", "bear-player"
    )
    programs = binaries(tests)
    if unit_only:
        return programs
    examples = sorted({
        target for suite in scenarios for target in SCENARIOS[suite]
        if target not in ("worker", "bin", "lib")
    })
    if examples:
        flags = [arg for name in examples for arg in ("--example", name)]
        results = compile_targets(env, "build", *flags)
        for name in examples:
            programs[name] = executable(results, name)
    return programs


def worker_binary(path):
    # The sandbox intentionally strips launch variables and bars file writes.
    # Measure the Rust parent. Give the sandbox a regular desktop executable.
    if path is None:
        plain = compile_targets(
            dict(os.environ), "build", "--bin", "bear-player"
        )
        path = executable(plain, "bear-player", "bin")
    path = path.resolve(strict=True)
    if not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"Invalid decoder worker {path}")
    return path


def command(kind, paths):
    if kind in ("lib", "bin"):
        return [paths[kind]]
    if kind == "survey":
        return [
            sys.executable, ROOT / "tests/compat.py", "--program", paths[kind],
        ]
    return [
        sys.executable, "-u", ROOT / "tools/coverage_scenarios.py", kind,
        *(paths[role] for role in SCENARIOS[kind]),
    ]


def execute_suite(kind, paths, env):
    capture = subprocess.PIPE if kind in ("lib", "bin") else None
    try:
        run = subprocess.run(
            command(kind, paths), cwd=ROOT, env=env, check=True,
            timeout=TIMEOUTS.get(kind, 7200), stderr=capture,
        )
    except subprocess.CalledProcessError as exc:
        if exc.stderr:
            print(exc.stderr.decode(errors="replace"), file=sys.stderr)
        raise
    if capture and run.stderr:
        print(run.stderr.decode(errors="replace"), file=sys.stderr)
        if b"LLVM Profile Error:" in run.stderr:
            raise ValueError(f"Profile write failed for {kind}")


def run_suite(folder, kind, paths):
    env = dict(os.environ)
    env.setdefault("SDL_VIDEODRIVER", "dummy")
    env.setdefault("SDL_AUDIODRIVER", "dummy")
    pattern = f"{kind}-%m-%p.profraw"
    if kind in ("survey", "repair", "vc1"):
        pattern = f"{kind}-%4m.profraw"
    if kind == "repair":
        # Two repair jobs run together. Limit the number of threads that
        # update the same coverage counters while scanning damaged media.
        env.setdefault("BEAR_THREADS", "3")
    if kind == "survey":
        env["BEAR_SURVEY_PROGRESS"] = "1"
        env.setdefault("JOBS", "4")
    env["LLVM_PROFILE_FILE"] = str(folder / pattern)
    print(f"Measuring {kind}", flush=True)
    execute_suite(kind, paths, env)
    files = sorted(folder.glob(f"{kind}-*.profraw"))
    if not files or not all(p.stat().st_size for p in files):
        raise ValueError(f"Missing {kind} coverage data")
    return files


def run_tests(folder, programs, scenarios=None, worker=None):
    paths = dict(programs)
    if scenarios is None:
        scenarios = ["survey"] if "survey" in programs else []
    if "worker" in scenarios:
        paths["worker"] = worker_binary(worker)
    units = [name for name in ("lib", "bin") if name in paths]
    return {
        name: run_suite(folder, name, paths) for name in [*units, *scenarios]
    }


def build_group(name):
    role = SCENARIOS.get(name, (name,))[0]
    return role if role in ("lib", "bin") else "examples"


def inputs_for(group, programs, profiles):
    files = []
    for name, paths in profiles.items():
        if build_group(name) == group:
            files.extend(paths)
    binaries = {
        name: path for name, path in programs.items()
        if build_group(name) == group
    }
    return binaries, files


def collect(folder, tools, programs, profiles):
    # The same name can map to different counters under cfg(test). Export
    # each build separately, then count the union of source lines hit.
    hits = {}
    for group in ("lib", "bin", "examples"):
        binaries, files = inputs_for(group, programs, profiles)
        if not binaries and not files:
            continue
        if not binaries or not files:
            raise ValueError(f"Incomplete coverage for {group}")
        trace = export(folder, tools, binaries, files)
        for line, hit in parse_lcov(trace).items():
            hits[line] = hit or hits.get(line, False)
    return hits


def export(folder, tools, programs, profiles):
    data = folder / "tests.profdata"
    subprocess.run([
        tools / "llvm-profdata", "merge", "-sparse", "-failure-mode=any",
        "-o", data, *profiles,
    ], cwd=ROOT, check=True)
    first, *others = programs.values()
    objects = [arg for path in others for arg in ("-object", path)]
    return output(
        tools / "llvm-cov", "export", "-format=lcov", "-skip-functions",
        f"-instr-profile={data}", first, *objects,
    )


def source(path):
    file = (ROOT / path).resolve()
    if file.is_relative_to(ROOT / "src") and file.suffix == ".rs":
        return file.relative_to(ROOT).as_posix()
    return None


def covered_line(line):
    fields = line[3:].split(",")
    if len(fields) < 2:
        raise ValueError("Incomplete LCOV line count")
    number, count = map(int, fields[:2])
    if number <= 0 or count < 0:
        raise ValueError("Invalid LCOV line count")
    return number, count > 0


def parse_lcov(text):
    hits = {}
    active = None
    for line in text.splitlines():
        if line.startswith("SF:"):
            if active:
                raise ValueError("Unterminated LCOV record")
            active = source(line[3:])
        elif line == "end_of_record":
            active = None
        elif active and line.startswith("DA:"):
            number, covered = covered_line(line)
            key = (active, number)
            hits[key] = hits.get(key, False) or covered
    if active or not hits:
        raise ValueError("Incomplete or empty project coverage")
    return hits


def measure(hits, changed):
    paths = {file for file, _ in hits}
    if not {"src/lib.rs", "src/main.rs"}.issubset(paths):
        raise ValueError("Missing library or desktop coverage mapping")
    subset = {
        key: hit for key, hit in hits.items()
        if key[1] in changed.get(key[0], ())
    }
    if changed and not subset:
        raise ValueError("No changed Rust lines were measured")
    missed = {}
    for (name, number), hit in sorted(subset.items()):
        if not hit:
            missed.setdefault(name, []).append(number)
    return {
        "missed_changes": missed,
        "overall": (sum(hits.values()), len(hits)),
        "changed": (sum(subset.values()), len(subset)),
        "unmapped_files": sorted(set(changed) - paths),
    }


def passed(report):
    ok = True
    for label, minimum in LIMITS.items():
        count, total = report[label]
        if not total:
            print(f"{label} has no added Rust lines")
            continue
        percent = count / total
        print(f"{label} {count}/{total} ({percent:.2%}), target {minimum}%")
        if 100 * count < minimum * total:
            ok = False
    for name in report["unmapped_files"]:
        print(f"No host mapping for {name}")
    return ok


def measurements(report):
    percentages = {}
    for key in LIMITS:
        count, total = report[key]
        if total:
            percentages[f"{key}_coverage_percent"] = 100 * count / total
    return percentages


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base", required=True)
    parser.add_argument("--json", type=Path)
    parser.add_argument("--measurements", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument(
        "--unit-only", action="store_true",
        help="Measure Rust unit tests alone for local diagnosis",
    )
    group.add_argument(
        "--scenario", choices=SCENARIOS, action="append",
        help="Include this workload with unit tests. Repeat to combine.",
    )
    parser.add_argument("--worker", type=Path, help="Built Linux player path")
    args = parser.parse_args()
    args.scenarios = workloads(args)
    if args.worker and "worker" not in args.scenarios:
        parser.error("--worker requires the worker scenario")
    return args


def workloads(args):
    if args.unit_only:
        return []
    if args.scenario:
        return list(dict.fromkeys(args.scenario))
    if sys.platform == "linux":
        return list(SCENARIOS)
    return ["repair", "vc1", "survey"]


def main():
    args = arguments()
    base = resolve(args.base)
    head = resolve("HEAD")
    changes, digest = snapshot(base)
    host, tools = llvm_tools()
    print(f"Coverage for {head} on {host} against {base}", flush=True)
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        programs = build(folder, args.unit_only, args.scenarios)
        print("Coverage programs", ", ".join(programs), flush=True)
        profiles = run_tests(folder, programs, args.scenarios, args.worker)
        hits = collect(folder, tools, programs, profiles)
    if resolve("HEAD") != head or snapshot(base)[1] != digest:
        raise ValueError("Sources changed during coverage measurement")
    report = measure(hits, changes)
    report.update(
        base=base, head=head, host=host, diff_sha256=digest,
        programs=list(programs), scenarios=args.scenarios,
    )
    if args.measurements:
        text = json.dumps(measurements(report), indent=2)
        args.measurements.write_text(text + "\n")
    if args.json:
        args.json.write_text(json.dumps(report, indent=2) + "\n")
    return 0 if passed(report) else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        raise SystemExit(str(error)) from None
