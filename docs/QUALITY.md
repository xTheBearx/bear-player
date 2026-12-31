# Bear Player quality checks

Bear Player targets the [Bear Design coding standard][standard] at
`45834831a91a5b81e32444c74bb15ed4ea2ec37d`. The project adopted the
[existing-project rules][adopt] on 2026-12-30, starting from
[1dbd9d0 on main][base]. The current checks supersede that adoption policy.
See [review status](CONFORMANCE.md) for remaining work.

## Setup

Run these commands from Bear Player. If a sibling checkout is already in
use, clone into another directory and set `BEAR_DESIGN` to that checkout.
Use a Python 3.11+ environment outside the source tree.

```sh
git clone https://github.com/xTheBearx/bear-design.git ../bear-design
git -C ../bear-design checkout --detach 45834831a91a5b81e32444c74bb15ed4ea2ec37d
export BEAR_DESIGN="$(cd ../bear-design && pwd)"
python3 -m venv ../player-checks
. ../player-checks/bin/activate
python -m pip install -r "$BEAR_DESIGN/tools/requirements-parsers.txt" numpy
rustup component add rustfmt llvm-tools-preview
rustup toolchain install 1.101.0 --profile minimal -c clippy
python tests/local.py --list
python tests/local.py
```

The [developer guide](../DEVELOPMENT.md) lists the SDL, FFmpeg and platform
prerequisites. Check the summary for skipped steps. The source and lint
commands below are also useful independently. The minimum build compiler
is still Rust 1.93.0. The lint command selects Rust 1.101.0 through rustup
or accepts a matching standalone Clippy 0.1.101. It leaves your default
compiler unchanged. When that version is absent, the local suite reports
the missing prerequisite and the standalone lint command exits with code 2.

```sh
python tools/code_map.py
python tools/quality.py "$BEAR_DESIGN"
python tools/lint.py
cargo fmt --check
```

## Reading the results

The project uses 100 columns for Rust and 80 for other languages.
The local gate prints the number of Rust lines from 81 to 100 columns
separately. Add `--upstream` to the quality command to reproduce the
unmodified upstream counts. Neither mode accepts a baseline. Every
required, recommended and advisory finding is blocking. The pinned
Clippy run forces warnings for excessive parameters, unit bindings and
manual clamps even inside previously suppressed code. The tools do
not load allowance files. The local runner uses the explicit `--raw`
option so the intent is visible in the command log.

The local runner exits with 1 for failed checks or 2 for an incomplete
selection, including missing required tools. Read each row in the
summary when both occur. The full compatibility survey requires every
case in [the case register](../data/baselines/compat.json), including
repeated names. An unavailable encoder fails the comparison. A filtered
run supports troubleshooting and cannot establish full coverage.
The [repair register](../data/baselines/repair.json) preserves 100 cases
across five groups. The same filename in different groups represents
different recovery conditions. Without FFmpeg encoders `libopenh264`
and `libkvazaar`, four cases are unavailable. The runner still exercises
the other cases and exits unsuccessfully. Set `FFMPEG` to the encoder
executable for all fixtures. If you have a separate FFmpeg build with
both optional encoders, set `BEAR_REPAIR_EXTRA_FFMPEG` to its path.
Only the four OpenH264 and Kvazaar cases use this override. Both builds
must support the test inputs and AAC. The system FFmpeg remains the
independent decoder used to compare the results.

The full run [measures Rust line coverage](COVERAGE.md) against the
fork point with `origin/main`. On main or without the remote reference,
set `BEAR_COVERAGE_BASE` to the revision before the changes. Keep the
JSON report with the test summary and tested tree ID. Check native
behavior on the [platform matrix](CONFORMANCE.md).

## Generated files

Run these checks after editing inputs. Use Inkscape and ImageMagick 7
for the icons. Git preserves exact fixture bytes on all platforms.

```sh
python3 tools/code_map.py
python3 packaging/notices.py --check
sh packaging/icons.sh --check
cargo rustdoc --lib --locked -- -D missing_docs
cargo test --locked --lib calibrated_tables_are_unchanged
```

Regenerate the map with `--write` or rerun the relevant packaging
command without `--check`. To retake the screenshot, set
`BEAR_SCREENSHOT_MEDIA` to the absolute path of a shareable demonstration
video at least 43 seconds long. Use SDL dummy video and audio drivers.
Run `cargo test --locked --bin bear-player -- --ignored documentation_window`
and inspect `target/player-dark.png` before copying it to `docs/images/`.

## Scope

The checker reads Rust, Python and C++ structurally. Its cycle analysis
covers Python and C++ here. Shell and PowerShell get text checks. Inspect
[Rust module references](MODULES.md) separately and verify platform
behavior on the native systems.
Use the unmodified policy and default exclusions. The three generated WMA
coefficient banks are under `src/generated/`. Their [calibration scripts
and verification](WMA-TABLES.md) stay in scope.

The [adoption measurements](MEASUREMENTS.md) compare the original source
with the integrated change. They include the remaining Rust routines and
their limits by location. The initial debug test run on Linux had 323 passes
and 22 ignored tests. Check ignored cases individually with the appropriate
drivers in [DEVELOPMENT.md](../DEVELOPMENT.md). A passing baseline comparison
does not certify coverage. The goals are 85% of changed code and 80% overall.
Record the coverage tool, platform and comparison revision when measuring.

### Why tests may be ignored

Some Rust tests run only under the corresponding Python drivers. They need
generated media, dummy SDL, a separate worker, a local streaming server or a
particular test duration. See the reason printed by Cargo and the commands
in the developer guide. The desktop association child runs under its parent
test. The ClamAV comparison requires an installed scanner. The large soak
cases require extra disk space and sustained playback time.

The external VVC header, checksum and damage tests need directories of
`.bit` files in `BEAR_VVC_STREAMS`. The speed test reads `BEAR_VVC_FILE`.
The external signature-list test needs a matching release certificate,
list and file in `BEAR_CERT`, `BEAR_LIST` and `BEAR_FILE`. Keep these out of
the ordinary unit run because an absent external input cannot prove a pass.

## Review decisions

- Keep Rust within 100 columns, matching rustfmt. For other source
  files count every line over 80 columns. Shorten expressions and
  separate responsibilities as code changes. Preserve user messages, notices and reference tables.
- Review files above 500 lines for ownership. The [large-file review][large]
  records the reason and next split for every file above 1,000 lines.
  Separate independent changes first. Keep related implementation blocks
  together where they maintain the same decoder state.
- Keep established reader, transform and recovery routines in bitstream
  order while they still share input position or reference history.
  Extract a stage when a test can establish the bytes consumed, the output
  and the next state. Keep exhaustive format choices together when a split
  would hide which inputs are handled. Revisit each measured routine on its
  next change. Check a truncated input and a valid reference before moving
  branches or replacing a parameter group. For tests and examples, keep
  fixture setup with the assertions that depend on its intermediate state.
- A split can turn one very large function into several smaller functions
  above the preferred size. Recommendations therefore count locations,
  not independent bugs. The stricter 100-line maximum still applies to all
  new functions. Avoid artificial wrappers or unrelated whole-file rewrites.

## Comparing results

Compare raw output from two checkouts using the same checker and compiler.
Do not add exceptions to hide differences. The old allowance files are
available only in [Git history][old]. Functional expectations for media
and PCM output stay in [data/baselines](../data/baselines/).

Clippy counts the same warning at one path, line and column once across
Cargo targets. It counts the same warning at different locations separately.
Use `rustup run 1.101.0 cargo clippy --locked --all-targets` to read the
diagnostics. Compare lint changes separately when switching toolchains.

[old]: https://github.com/xTheBearx/bear-player/tree/95502a1a36c48ebf1f759eabd48100f8cba4b617/quality

The [PCM comparison](../tests/pcm_reference.py) writes eight deterministic
stereo WAV files, including both amplitude limits and packet boundaries.
It compares all output bytes with independently scaled float samples on each
of three runs. The [reference](../data/baselines/pcm.json) fixes the seed, case and
frame counts, zero differences and a five-second limit per pass after build.
Reproduce a failure on the same workload before changing a time limit.
Run it directly after `cargo build --locked --release --example pcm`.

[standard]: https://github.com/xTheBearx/bear-design/blob/45834831a91a5b81e32444c74bb15ed4ea2ec37d/CODE_QUALITY.md
[adopt]: https://github.com/xTheBearx/bear-design/blob/45834831a91a5b81e32444c74bb15ed4ea2ec37d/CHECKS.md#adopting-the-standard-in-an-existing-project
[base]: https://github.com/xTheBearx/bear-player/commit/1dbd9d072ad020ebee91dcb07fa93207cc8a338d
[large]: LARGE-FILES.md

## Compare decoder changes with a frozen build

Build the survey example from the recorded base in its own worktree.
Keep its executable outside the current target folder. Rebuild the
example at the proposed revision and run the following comparison.

```sh
cargo build --locked --release --example survey
python3 tests/codec_parity.py ../base/target/release/examples/survey
```

Each of 32 generated media samples is used unchanged, cut to its header,
truncated and damaged. Each pair of runs sees the same bytes. The check
compares the decoded metadata, refusal result and the SHA-256 digests
of all RGB and PCM output. A missing encoder, crash, timeout, changed
answer or refusal of the intact reference prevents a pass. Preserve
the separate FFmpeg comparison. Parity can repeat an older decoder bug.
