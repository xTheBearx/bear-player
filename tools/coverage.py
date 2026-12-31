#!/usr/bin/env python3
"""Measure Rust lines exercised by unit tests and complete codec playback."""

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
WRAPPER = """#!/usr/bin/env python3
import os
import sys

rustc, *args = sys.argv[1:]
if "--crate-name" in args:
    crate = args[args.index("--crate-name") + 1]
    if crate in ("bear_player", "survey"):
        args.extend(["-C", "instrument-coverage"])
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


def survey_binary(messages):
    programs = []
    for line in messages.splitlines():
        item = json.loads(line)
        if item["reason"] != "compiler-artifact":
            continue
        target = item["target"]
        if target["kind"] != ["example"] or target["name"] != "survey":
            continue
        if item["executable"] and not item["profile"]["test"]:
            programs.append(Path(item["executable"]))
    if len(programs) != 1:
        raise ValueError("Expected one survey executable")
    return programs[0]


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


def build(folder, unit_only=False):
    wrapper = folder / "coverage-rustc"
    wrapper.write_text(WRAPPER)
    wrapper.chmod(0o700)
    env = dict(os.environ, RUSTC_WORKSPACE_WRAPPER=str(wrapper))
    tests = compile_targets(
        env, "test", "--no-run", "--lib", "--bin", "bear-player"
    )
    programs = binaries(tests)
    if not unit_only:
        survey = compile_targets(env, "build", "--example", "survey")
        programs["survey"] = survey_binary(survey)
    return programs


def run_tests(folder, programs):
    inputs = []
    for kind, path in programs.items():
        env = dict(os.environ)
        env.setdefault("SDL_VIDEODRIVER", "dummy")
        env.setdefault("SDL_AUDIODRIVER", "dummy")
        pattern = f"{kind}-%m-%p.profraw"
        command = [path]
        if kind == "survey":
            # Merge processes into a pool instead of one file per codec.
            pattern = "survey-%4m.profraw"
            command = [
                sys.executable, ROOT / "tests/compat.py", "--program", path,
            ]
        env["LLVM_PROFILE_FILE"] = str(folder / pattern)
        subprocess.run(command, cwd=ROOT, env=env, check=True)
        files = sorted(folder.glob(f"{kind}-*.profraw"))
        if not files or not all(p.stat().st_size for p in files):
            raise ValueError(f"Missing {kind} coverage data")
        inputs.extend(files)
    return inputs


def export(folder, tools, programs, profiles):
    data = folder / "tests.profdata"
    subprocess.run([
        tools / "llvm-profdata", "merge", "-sparse", "-failure-mode=any",
        "-o", data, *profiles,
    ], cwd=ROOT, check=True)
    objects = ["-object", programs["bin"]]
    if "survey" in programs:
        objects.extend(["-object", programs["survey"]])
    return output(
        tools / "llvm-cov", "export", "-format=lcov", "-skip-functions",
        f"-instr-profile={data}", programs["lib"], *objects,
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
    parser.add_argument(
        "--unit-only", action="store_true",
        help="Measure Rust unit tests alone for local diagnosis",
    )
    return parser.parse_args()


def main():
    args = arguments()
    base = resolve(args.base)
    head = resolve("HEAD")
    changes, digest = snapshot(base)
    host, tools = llvm_tools()
    print(f"Coverage for {head} on {host} against {base}", flush=True)
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        programs = build(folder, unit_only=args.unit_only)
        print("Coverage programs", ", ".join(programs), flush=True)
        profiles = run_tests(folder, programs)
        hits = parse_lcov(export(folder, tools, programs, profiles))
    if resolve("HEAD") != head or snapshot(base)[1] != digest:
        raise ValueError("Sources changed during coverage measurement")
    report = measure(hits, changes)
    report.update(
        base=base, head=head, host=host, diff_sha256=digest,
        programs=list(programs),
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
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from None
