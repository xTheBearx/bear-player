# Rust line coverage

The full local suite runs this check last and writes `coverage.json` and
`measurements.json` under `target/local`. It uses the merge base with
`origin/main` on topic branches. Set `BEAR_COVERAGE_BASE` explicitly when
testing on main or when the fork point is unavailable. A missing base
leaves the full run incomplete.

Run this check separately on Linux with the Rust toolchain used for the build.
Install its matching LLVM tools and the normal desktop test dependencies.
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

## Scope

A temporary Cargo workspace wrapper instruments the local Rust library
and player binary with `-C instrument-coverage`. Cargo builds the two
locked test executables. Each runs in the repository root with a separate
profile destination. The script merges their profiles and asks LLVM for
LCOV line records using both executables. Temporary profiles and the
wrapper are removed on exit.

Each mapped Rust line under `src/` counts once. A hit from either binary
covers that line. The overall target is 80%. The changed target is 85% of
mapped lines added or replaced relative to the required base, using the
new-file line numbers from `git diff -U0`. Deleted lines are excluded.
The comparison disables rename detection so a moved file is checked at
its new path. Both thresholds use the exact counts before rounding.

The scope includes Rust unit test bodies. It excludes dependencies,
examples, external scripts, integration harnesses outside `src/` and
targets or features absent from the host binaries. Ignored tests remain
ignored. Report platform-specific gaps separately and retain direct
regression tests for critical behaviour regardless of the percentage.

## Results

The optional JSON report gives the host, base, HEAD, diff digest, and
covered and total counts for each target. It also lists missed changed
lines by filename and changed source files without host mappings. The
optional measurements file contains just the percentages accepted by
the Bear Design checker. Keep the report together with the test log.

The command exits unsuccessfully if either target is missed, even when
the tests pass. It retains the measured counts in this case. Missing
tools, invalid revisions, incomplete profiles, failed tests, missing
binary mappings and changes during the run also fail the check. If the
diff adds Rust lines but none has an executable mapping, explain the gap
and investigate it. When Git reports no added Rust lines, only overall
coverage applies and the changed percentage is omitted.

Run the measurement regression tests independently with
`python3 tests/test_coverage.py`.
