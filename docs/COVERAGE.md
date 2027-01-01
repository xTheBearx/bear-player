# Rust line coverage

The full local suite runs this check last and writes `coverage.json` and
`measurements.json` under `target/local`. It uses the merge base with
`origin/main` on topic branches. Set `BEAR_COVERAGE_BASE` explicitly when
testing on main or when the fork point is unavailable. A missing base
leaves the full run incomplete.

Run this check separately on Linux with the Rust toolchain used for the build.
Install its matching LLVM tools and the normal desktop test dependencies.
The default run also needs NumPy, FFprobe and FFmpeg with the encoders
used by the [full survey](../tests/compat.py). Set `JOBS` to limit
concurrent comparisons if memory or temporary space is limited.
Use a checkout with a known base commit. Stage new Rust source files
before measuring so that Git includes them in the comparison.

```sh
rustup component add llvm-tools-preview
base=$(git merge-base origin/main HEAD)
mkdir -p target
python3 tools/coverage.py --base "$base" \
  --json target/coverage.json --measurements target/measurements.json
```

For a change already on main, replace `base` with the last commit before
the change. The tool resolves the given revision to a commit ID. Keep
the checkout unchanged during the run. Use the same test environment on
each comparison. With no display or audio driver selected, the tool uses
SDL's dummy drivers.

## Workloads

The wrapper instruments the player crate and the selected example
programs with LLVM coverage and Rust optimization level 1. This keeps
debug assertions enabled while reducing the cost of tracing decoder
loops. The normal playback and repair deadlines still apply.

Every run starts with the library and desktop unit tests. On Linux the
default run adds all seven workloads below. The other hosts run the last
three by default. Each workload runs in a temporary directory.

- `desktop` captures a hidden SDL window and checks the PNG signature.
  Seed 1 exercises menus and focus changes with generated videos and
  stand-ins for dialogs and network tools. A short stress test switches
  among video, animation, still images and audio. The display test runs
  at 720p, 1080p and 4K across six frame rates. The dummy drivers
  leave hardware acceleration and real window managers untested.
- `worker` runs the six decoder process tests and switches decoder modes
  through the Video menu. The sandbox clears its launch environment
  and restricts writes. The coverage report measures the instrumented
  parent and its communication with a real, uninstrumented worker.
  The tool builds a regular player for this purpose unless `--worker`
  supplies an executable from the same revision.
- `partial` compares playback before and after indexing AVI, MKV,
  MPEG-TS and WMV. It uses 96 × 64 pictures to reduce the cost of
  instrumentation. Each clip retains the full 60-second timeline,
  audio, seek sequence and delayed indexing checks. The separate
  `tests/quick.py` run still uses full-size test fixtures.
- `rtp` plays H.264 from four local senders on the loopback interface.
  One uses UDP and three use RTSP with interleaved TCP. They exercise
  packet loss, clock wrap and audio arriving before or after video.
- `repair` runs 15 comparisons with generated recordings. These include
  AVC and HEVC with a supplied reference, AVC with a nearby or absent
  reference, and recovery of disconnected pieces from MP4, MPEG-TS,
  AVI, MKV, WebM, FLV, MPEG program streams, MP3 and raw H.264.
  The AVI cases include a torn DivX 3 recording.
  Run this check without another build or playback suite on the host.
  The MP4 fragment recovery runs on its own after the other 14 cases,
  which run two at a time. To reduce contention when updating LLVM
  counters, each repair process defaults to three threads. An explicit
  `BEAR_THREADS` setting takes precedence. This default applies only to
  this workload. Each attempt still has its 200-second time limit.
- `vc1` compares RGB output with FFmpeg and checks seeking across Simple,
  Main and Advanced profile material, including interlaced pictures.
- `survey` runs every registered case with `tests/compat.py --program`.
  It logs progress and fails on skipped, missing or failed comparisons.
  Each encoder, probe and playback subprocess has a 400-second timeout.
  The survey defaults to four concurrent jobs. Set `JOBS` to adjust it.
  Keep the regular release survey as a separate check.

To diagnose a failure, repeat `--scenario` to select individual workloads.
Pass `--unit-only` by itself to omit all seven. Both modes keep the same
thresholds. Use the full run for the local gate.

```sh
python3 tools/coverage.py --base "$base" --scenario desktop \
  --scenario worker --worker target/release/bear-player
python3 tools/coverage.py --base "$base" --scenario repair --scenario vc1
python3 tools/coverage.py --base "$base" --unit-only
```

## Scope

A temporary workspace wrapper adds `-C instrument-coverage` to the
library, desktop and selected examples (`repair`, `rgb`, `seek` and
`survey`). Cargo builds these programs with locked dependencies.
The tool checks that selected ignored tests ran and that each workload
produced nonempty profiles. LLVM uses a pool of four profile files per
program for repair, VC-1 and survey comparisons to bound disk use.
The library tests, desktop tests and examples have separate profile
merges. This keeps functions built with different test configurations
from sharing incompatible counters. The tool combines their LCOV
records by source line and removes temporary files on exit. A reported
profile write error fails a comparison even if the process exits zero.

Each mapped Rust line under `src/` counts once. A hit from any executable
covers that line. The overall target is 80%. The changed target is 85% of
mapped lines added or replaced relative to the required base, using the
new-file line numbers from `git diff -U0`. Deleted lines are excluded.
The comparison disables rename detection so a moved file is checked at
its new path. Both thresholds use the exact counts before rounding.

The scope includes Rust unit test bodies. It excludes dependencies,
examples, external scripts, integration harnesses outside `src/` and
targets or features absent from the host binaries. Other ignored tests remain
excluded. Report platform-specific gaps separately and retain direct
regression tests for critical behaviour regardless of the percentage.

## Results

The optional JSON report gives the host, base, HEAD, diff digest,
programs, selected workloads and coverage counts for each target. It
also lists missed changed lines by filename and changed source files
without host mappings. The optional measurements file contains just the
percentages accepted by the Bear Design checker. Keep the report together
with the test log.

The command exits unsuccessfully if either target is missed, even when
the tests pass. It retains the measured counts in this case. Missing
tools, invalid revisions, incomplete profiles, failed tests, missing
binary mappings and changes during the run also fail the check. If the
diff adds Rust lines but none has an executable mapping, explain the gap
and investigate it. When Git reports no added Rust lines, only overall
coverage applies and the changed percentage is omitted.

Run the measurement regression tests independently with
`python3 -m unittest discover -s tests -p 'test_coverage*.py'`.
