# Rust module dependencies

Run this review from the repository root with Python 3.11+ and the
[review parsers](QUALITY.md#setup). The tool works offline. It reads the
source directly and skips build scripts' effects.

```sh
python3 tools/rust_graph.py
python3 tools/rust_graph.py --json > ../bear-player-modules.json
python3 -m unittest discover -s tests -p test_rust_graph.py
```

The command lists groups whose modules can reach one another through
source references. It shows one closed path per group. In JSON, follow
each pair of module names through `edges` to find the source path, first
location and occurrence count for each reference kind. `modules` maps
logical names to files. A successful run means the inventory completed.
Cycles remain review findings. Inspect `coverage` for omissions.

## Compliance branch findings

The latest scan followed 20,856 references in 947 Rust files. It found
1,014 logical modules and 2,923 distinct directed edges. Every visited
file parsed. Two groups still contain cycles, involving 289 library and
104 desktop modules. Dropping wildcard imports and paths inferred from
them leaves one group of 164 library modules. Both results are useful
for review. The full graph counts against the standard.

- The library still passes `Media` into decoders while owning the concrete
  movie, network and stream implementations. Decoding should eventually
  accept a smaller output interface that only exposes frames, samples,
  timing and format information. Keep the public `Media` entry points
  stable and use the [decoder comparisons](QUALITY.md) on each change.
- The desktop player owns the active layout and playback state. Input
  handlers and presentation modules also implement methods on `Player`.
  Separate queue and transport decisions from rendering before replacing
  the remaining wildcard imports. SDL and audio device work must stay
  on the desktop thread. Check focus, pending seeks, restarts and queue
  transitions together.

The decoder worker, Linux bus adapter, texture uploads, text measurement,
repair output, recovered packet readers and interruptible indexing now
have separate owners outside both cyclic groups. Tests pin decoder
request and end-of-stream message bytes across the refactor. The check
does not execute platform-specific code.

## Decoder and launcher follow-up

The scan after the decoder split found 781 Rust files, 844 logical
modules and 2,417 directed edges. Sixteen groups involving 440 modules
contained cycles. Without wildcards and paths inferred from them,
fourteen groups involving 215 modules contained cycles. These are
static references across parent and child modules as well as independent
services. Splitting a file can introduce edges without changing any
runtime dependencies.

The executable now owns dispatch to the decoder worker. Isolation and
the engine both use `playback_failure` for failure reporting. Keep the
startup callback one-way. The library root and AAC shared header and
limit definitions at this stage. The three generated WMA tables use `include!`
and still need the [calibration checks](WMA-TABLES.md).

## Earlier desktop and import review

The scan visited 583 files and identified 646 logical modules with
2,097 distinct directed edges. Eleven groups contained cycles involving
358 modules. The two largest contained 207 library modules and 127
application modules. Removing wildcard imports and inferred references
left 1,412 edges and split some groups. Twelve groups involving 198
modules still contained cycles. These counts describe static coupling
across configurations.

Two examples appeared without wildcards in the earlier review.

- `src/engine/isolated.rs` imports session and timeout definitions from
  `isolation`. The reverse call from the isolation module into the engine
  was removed. Startup now passes the worker entry point to the launcher.
- `src/lib.rs` calls `aac::header`. The AAC module imports shared limits
  from its parent. Moving shared codec contracts to a lower-level module
  would reduce this dependency on the library entry point.

## Ownership during review

Paths in this table are relative to `src/`.

| Owner | Responsibility |
|---|---|
| `desktop/events`, `desktop/commands` | Apply input and worker replies. |
| `desktop/view` | Draw controls and report actions and hit areas. |
| `desktop/library/edits.rs` | Track queue identity and revision. |
| `desktop/storage.rs` | Order file jobs and return replies to the event loop. |
| `desktop/updates.rs` | Track checks, downloads and installer handoff. |
| `engine` | Schedule decode work and deliver frames. |
| `isolation` | Launch workers and enforce platform restrictions. |
| `lib.rs` and codec modules | Parse containers and decode or repair media. |

Use the [code map](CODE-MAP.md) to locate each owner and its tests.
Validate a save reply against both queue identity and revision. Keep
player mutation on the event thread when moving work between modules.

## Coverage limits

- Roots follow this package's conventional Cargo layout for the library,
  binaries, build script, integration tests and examples. The scan follows
  inline modules, file modules and literal `#[path]` overrides. It combines
  all `cfg` branches, including tests and mutually exclusive platforms.
- Edges follow imports, reexports and qualified paths to the longest
  known module prefix. The scan resolves `crate`, `self`, repeated `super`,
  grouped imports, direct module aliases and references to `bear_player`.
  A declaration alone adds no edge. Same-module edges are omitted.
- A wildcard adds an edge to its source. An unambiguous immediate child
  reached through that wildcard gets a separate `via_glob` edge. The scan
  cannot determine every symbol introduced by a wildcard or reexport.
  It does not type-check, resolve method calls, track local shadowing or
  expand macros. Missing edges and apparent cycles are both possible.
- At the reviewed revision, every visited file parsed. The three generated
  WMA tables loaded by `include!` are listed as unvisited. The report groups
  15,383 external or unresolved paths by their first segment. These include
  standard-library names and associated functions on types.
