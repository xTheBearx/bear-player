# Bear Player quality checks

Bear Player follows the [Bear Design coding standard][standard] at
`0d9b9008fae14649f4a53ebc18652979109e77ce`. The project adopted the
[existing-project rules][adopt] on 2026-12-30, starting from
[1dbd9d0 on main][base]. Retain public behaviour, enforce the maximums on
new code and reduce measured debt as each implementation changes.

## Setup

Run these commands from Bear Player. If a sibling checkout is already in
use, clone into another directory and set `BEAR_DESIGN` to that checkout.
Use a Python 3.10+ environment outside the source tree.

```sh
git clone https://github.com/xTheBearx/bear-design.git ../bear-design
git -C ../bear-design checkout --detach 0d9b9008fae14649f4a53ebc18652979109e77ce
export BEAR_DESIGN="$(cd ../bear-design && pwd)"
python3 -m venv ../player-checks
. ../player-checks/bin/activate
python -m pip install -r "$BEAR_DESIGN/tools/requirements-parsers.txt" numpy
rustup component add rustfmt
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

The normal check fails on **any** new or increased finding, including
recommendations and advisories, and on a stale [code map](CODE-MAP.md).
The raw command shows all outstanding items and returns 1 while any remain.

```sh
python tools/quality.py "$BEAR_DESIGN" --raw
```

The checker reads Rust, Python and C++ structurally. Its cycle analysis
covers Python and C++ here. Shell and PowerShell get text checks. Rust
module dependencies and platform-specific behaviour need separate review.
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

- Keep rustfmt's 100-column limit. The checker also reports columns 81–100.
  Use 80 when practical in new code. Keep full diagnostic messages and
  aligned data legible. The two spacing recommendations in
  `packaging/notices.py` are section gaps inside the generated licence text.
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

## Keeping the comparisons useful

[Bear measurements](../data/baselines/bear.json) identify each occurrence by the
upstream fingerprint and measured value. Each can match once. A moved
source file or a changed signature may need review even if smaller. Inspect
the old and new raw reports side by side before carrying a finding across a
move. Remove resolved entries in the same change. For a proposed reduction,
run the pinned checker with `--parsers --fail-on advisory --write-baseline`
and a **new temporary path**. Review every added occurrence before replacing
the tracked data. The normal checks never write baselines.

[Clippy measurements](../data/baselines/clippy.json) use relative path, warning
code and a hash of the primary source text. Multiple targets can emit the
same warning. The gate counts each source occurrence once, reports new
locations, and refuses compiler warnings in the baseline. Use
`rustup run 1.101.0 cargo clippy --locked --all-targets` to read the diagnostics. Review lint
changes separately when switching toolchains.

The [PCM comparison](../tests/pcm_reference.py) writes eight deterministic
stereo WAV files, including both amplitude limits and packet boundaries.
It compares all output bytes with independently scaled float samples on each
of three runs. The [reference](../data/baselines/pcm.json) fixes the seed, case and
frame counts, zero differences and a five-second limit per pass after build.
Reproduce a failure on the same workload before changing a time limit.
Run it directly after `cargo build --locked --release --example pcm`.

[standard]: https://github.com/xTheBearx/bear-design/blob/0d9b9008fae14649f4a53ebc18652979109e77ce/CODE_QUALITY.md
[adopt]: https://github.com/xTheBearx/bear-design/blob/0d9b9008fae14649f4a53ebc18652979109e77ce/CHECKS.md#adopting-the-standard-in-an-existing-project
[base]: https://github.com/xTheBearx/bear-player/commit/1dbd9d072ad020ebee91dcb07fa93207cc8a338d
[large]: LARGE-FILES.md
