#!/usr/bin/env python3
"""Play files with different numbers of decoding threads and compare what
comes out: pixels, inspector data, field order and lost packets.

  cargo build --release --example trace
  tests/threads.py [--threads 1,2,4,7] [--repeat N] [--damage N] FILE|DIR...

--damage also plays N copies of each file with random damage. A debug build
(--build debug) checks more and lets threads yield at random moments.
"""
import argparse
import concurrent.futures
import os
import pathlib
import random
import subprocess
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent


def play(program, file, threads, options):
    env = dict(os.environ, BEAR_THREADS=str(threads))
    r = subprocess.run(
        [program, *options, file],
        capture_output=True,
        text=True,
        env=env,
        timeout=600,
    )
    if r.returncode or "panicked" in r.stderr:
        return [f"exit code {r.returncode}: {r.stderr[:400]}"]
    return r.stdout.splitlines()


def damaged(file, seed, folder):
    """A copy with some changed bytes and a missing piece."""
    data = bytearray(file.read_bytes()[: 8 << 20])
    rng = random.Random(f"{file.name} {seed}")
    start = min(len(data) // 8, 4096)
    for _ in range(3 + seed % 5):
        data[rng.randrange(start, len(data))] = rng.randrange(256)
    if seed % 2:
        at = rng.randrange(start, len(data))
        del data[at : at + rng.randrange(1, 3000)]
    copy = folder / f"{seed}-{file.name}"
    copy.write_bytes(data)
    return copy


def _compare_threads(program, file, args, options):
    faults = []
    want = None
    for threads in args.threads:
        for _ in range(args.repeat):
            got = play(program, file, threads, options)
            want = want or got
            if got != want or got[:1] and got[0].startswith("exit code"):
                pairs = enumerate(zip(want + ["end"], got + ["end"]))
                line = next((p for i, p in pairs if p[0] != p[1]), got[:1])
                faults.append(f"{file} {threads} threads {options}: {line}")
                break
    return faults


def check(file, args):
    """Compare every way to play a file with a single thread."""
    program = ROOT / "target" / args.build / "examples" / "trace"
    faults = []
    for options in ([], ["--recover"], ["--recover", "--jumps", "8"]):
        faults.extend(_compare_threads(program, file, args, options))
    return faults


def _input_files(args):
    files = []
    for f in args.files:
        files += (
            sorted(x for x in f.rglob("*") if x.is_file())
            if f.is_dir()
            else [f]
        )
    text = {".md5", ".txt", ".sh"}
    files = [f for f in files if f.suffix not in text and f.stat().st_size]
    return files


def _compare_files(args, files, copies):
    bad = 0
    with concurrent.futures.ThreadPoolExecutor(args.jobs) as pool:
        for faults in pool.map(lambda f: check(f, args), files + copies):
            bad += bool(faults)
            for fault in faults:
                print(fault, flush=True)
    return bad


def main():
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument("files", nargs="+", type=pathlib.Path)
    p.add_argument("--threads", default="1,2,4,7")
    p.add_argument("--repeat", type=int, default=1)
    p.add_argument("--damage", type=int, default=0)
    p.add_argument("--build", default="release")
    p.add_argument("--jobs", type=int, default=2)
    args = p.parse_args()
    args.threads = [int(n) for n in args.threads.split(",")]
    files = _input_files(args)
    with tempfile.TemporaryDirectory() as folder:
        copies = [
            damaged(f, n, pathlib.Path(folder))
            for f in files
            for n in range(args.damage)
        ]
        bad = _compare_files(args, files, copies)
    print(f"{len(files)} files and {len(copies)} damaged copies, {bad} differ")
    raise SystemExit(bad > 0)


if __name__ == "__main__":
    main()
