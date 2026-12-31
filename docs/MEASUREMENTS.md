# Bear Player adoption measurements

This is the unfiltered comparison against [1dbd9d0](https://github.com/xTheBearx/bear-player/commit/1dbd9d072ad020ebee91dcb07fa93207cc8a338d) on 2026-12-30.
See the [quality guide](QUALITY.md) for reproduction, the review decisions
and the rule for reducing the baseline. These counts describe adoption.
Run the raw check again to see current locations after subsequent edits.

| Measurement | Before | Adopted |
|---|---:|---:|
| Files scanned | 353 | 445 |
| Repeated lines | 5080 / 158078 (3.214%) | 4598 / 160030 (2.873%) |
| Compiler warnings | 37 | 0 |
| Clippy warnings | 357 | 334 |
| **Required** | **3,343** | **378** |
| Cyclomatic complexity | 257 | 204 |
| Function lines | 172 | 123 |
| Control nesting | 38 | 26 |
| Parameters | 32 | 25 |
| File lines | 4 | 0 |
| Type or implementation lines | 3 | 0 |
| Line width | 2,836 | 0 |
| Consecutive blank lines | 1 | 0 |
| **Recommended** | **9,321** | **9,654** |
| Cyclomatic complexity | 485 | 642 |
| Function lines | 1,026 | 1,261 |
| Control nesting | 343 | 393 |
| Parameters | 297 | 349 |
| File lines | 113 | 126 |
| Type or implementation lines | 55 | 60 |
| Line width | 6,953 | 6,821 |
| Consecutive blank lines | 8 | 2 |
| Repeated lines | 1 | 0 |
| Missing description | 40 | 0 |
| **Advisory** | **41** | **23** |
| File above 1,000 lines | 41 | 23 |

The warning counts cover all Cargo targets on Linux x86-64. The additional
Linux ARM64 library check identified an unnecessary mutable variable on
targets without the x86-64 copy path. Only the x86-64 version needs to
advance that offset before copying the remaining bytes.

A function can have several measurements. Splitting the codec tests and
the playback code increased the number of smaller functions that exceed
a preferred threshold. See the [individual large-file reviews](LARGE-FILES.md).

## Pre-existing measurements above maximums

253 routines across 125 Rust files account for all 378 measurements.
Each was compared with its prior path, routine, rule and value, counting
repeated names separately. Code now under `av1/block/`, `avc/slice/` and
`vc1/` was compared with the corresponding original Rust file. None of
these measurements increased. Each number here limits just that metric
at that location. A dash means the maximum was met.

On the next edit, first test the affected input and its failure path.
For long routines, extract an independently testable stage. For complex
or nested ones, split independent decisions while keeping the order of
state changes. For long parameter lists, group values only when they
describe one operation with an invariant callers can check.

| Location at adoption | Routine | Complexity (>20) | Lines (>100) | Nesting (>5) | Arguments (>7) |
|---|---|---:|---:|---:|---:|
| [examples/compare_pcm.rs#6](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/examples/compare_pcm.rs#L6) | `main` | 21 | – | – | – |
| [examples/seek.rs#4](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/examples/seek.rs#L4) | `main` | 25 | 182 | – | – |
| [src/aac.rs#367](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/aac.rs#L367) | `parse` | 68 | 212 | 7 | – |
| [src/aac.rs#663](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/aac.rs#L663) | `parse` | – | – | 7 | – |
| [src/aac.rs#1020](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/aac.rs#L1020) | `block` | 45 | 175 | – | – |
| [src/aac.rs#1196](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/aac.rs#L1196) | `element` | 22 | – | – | – |
| [src/ac3.rs#102](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ac3.rs#L102) | `assign` | 24 | – | – | – |
| [src/ac3.rs#401](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ac3.rs#L401) | `coupling` | 49 | 141 | 6 | – |
| [src/ac3.rs#542](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ac3.rs#L542) | `block` | 89 | 218 | – | – |
| [src/ac3.rs#1001](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ac3.rs#L1001) | `enhanced` | 75 | 201 | – | – |
| [src/ac3/spectral.rs#32](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ac3/spectral.rs#L32) | `read` | 25 | – | – | – |
| [src/asf.rs#185](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/asf.rs#L185) | `packet` | 27 | 106 | – | – |
| [src/av1/block.rs#402](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/block.rs#L402) | `new` | – | – | – | 8 |
| [src/av1/block.rs#531](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/block.rs#L531) | `partition` | 39 | 106 | – | – |
| [src/av1/block.rs#637](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/block.rs#L637) | `block` | 21 | – | – | – |
| [src/av1/block/inter.rs#59](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/block/inter.rs#L59) | `inter_block_info` | 28 | – | – | – |
| [src/av1/block/transform.rs#35](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/block/transform.rs#L35) | `block_tx_size` | 22 | – | – | – |
| [src/av1/cdef.rs#17](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/cdef.rs#L17) | `filter` | 22 | – | – | 8 |
| [src/av1/deblock.rs#57](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/deblock.rs#L57) | `filter` | 32 | – | 7 | 8 |
| [src/av1/deblock.rs#187](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/deblock.rs#L187) | `average` | – | – | – | 8 |
| [src/av1/grain.rs#63](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/grain.rs#L63) | `apply` | 34 | 162 | – | – |
| [src/av1/header.rs#74](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/header.rs#L74) | `parse` | 34 | 129 | – | – |
| [src/av1/header.rs#382](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/header.rs#L382) | `parse` | 69 | 183 | – | – |
| [src/av1/header.rs#670](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/header.rs#L670) | `segmentation` | – | – | 6 | – |
| [src/av1/inter.rs#224](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/inter.rs#L224) | `predict_area` | 25 | – | – | – |
| [src/av1/inter.rs#377](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/inter.rs#L377) | `motion` | – | 143 | – | – |
| [src/av1/inter.rs#656](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/inter.rs#L656) | `put` | – | – | – | 8 |
| [src/av1/intra.rs#26](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/intra.rs#L26) | `predict_intra` | 27 | 126 | – | – |
| [src/av1/intra.rs#313](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/intra.rs#L313) | `recursive` | – | – | – | 8 |
| [src/av1/intra.rs#444](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/intra.rs#L444) | `angular` | – | – | – | 8 |
| [src/av1/mod.rs#608](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/mod.rs#L608) | `decode` | 31 | 148 | – | – |
| [src/av1/mvpred.rs#370](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/mvpred.rs#L370) | `find_mv_stack` | 21 | – | – | – |
| [src/av1/mvpred.rs#452](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/mvpred.rs#L452) | `extra_search` | – | – | 6 | – |
| [src/av1/paint.rs#57](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/paint.rs#L57) | `new` | – | – | – | 9 |
| [src/av1/residual.rs#184](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/residual.rs#L184) | `each` | – | – | 6 | – |
| [src/av1/residual.rs#413](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/residual.rs#L413) | `read_levels` | 31 | 121 | – | – |
| [src/av1/restore.rs#70](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/restore.rs#L70) | `filter` | – | 116 | – | 9 |
| [src/av1/transform.rs#107](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/transform.rs#L107) | `dct` | 46 | 126 | – | – |
| [src/av1/transform.rs#382](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/av1/transform.rs#L382) | `inverse` | – | – | – | 8 |
| [src/avc/deblock.rs#86](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/deblock.rs#L86) | `lanes_any` | – | 107 | – | – |
| [src/avc/deblock.rs#220](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/deblock.rs#L220) | `edge` | – | – | – | 9 |
| [src/avc/deblock.rs#404](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/deblock.rs#L404) | `macroblock` | 37 | – | – | – |
| [src/avc/header.rs#85](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/header.rs#L85) | `parse` | 84 | 208 | – | – |
| [src/avc/inter.rs#359](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/inter.rs#L359) | `literal_interpolation` | 21 | – | 6 | – |
| [src/avc/intra.rs#279](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/intra.rs#L279) | `chroma` | – | – | – | 8 |
| [src/avc/mod.rs#335](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/mod.rs#L335) | `slice` | 23 | 101 | – | – |
| [src/avc/params.rs#65](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/params.rs#L65) | `parse` | 30 | 116 | – | – |
| [src/avc/params.rs#369](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/params.rs#L369) | `map` | 29 | – | – | – |
| [src/avc/scan.rs#81](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/scan.rs#L81) | `scan` | 21 | – | – | – |
| [src/avc/slice.rs#238](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/slice.rs#L238) | `run` | 47 | 148 | – | – |
| [src/avc/slice/motion.rs#64](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/slice/motion.rs#L64) | `inter_b` | 29 | 130 | – | – |
| [src/avc/slice/residual.rs#82](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/slice/residual.rs#L82) | `residual` | 23 | – | – | – |
| [src/avc/slice/residual.rs#151](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/slice/residual.rs#L151) | `luma_residual` | 25 | 131 | – | – |
| [src/avc/tests.rs#83](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/tests.rs#L83) | `damaged_streams` | – | – | 7 | – |
| [src/avc/vlc.rs#121](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/avc/vlc.rs#L121) | `block` | 22 | – | – | – |
| [src/bitmap.rs#65](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/bitmap.rs#L65) | `pgs` | 22 | 109 | – | – |
| [src/bitmap.rs#180](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/bitmap.rs#L180) | `spu` | 23 | – | – | – |
| [src/camera/dv.rs#447](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/camera/dv.rs#L447) | `segment` | 27 | 115 | – | – |
| [src/camera/dv.rs#672](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/camera/dv.rs#L672) | `macroblock` | 21 | – | – | – |
| [src/codec.rs#142](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/codec.rs#L142) | `configure` | 24 | – | – | – |
| [src/codec.rs#280](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/codec.rs#L280) | `packet` | 25 | – | – | – |
| [src/codec.rs#338](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/codec.rs#L338) | `plain` | 32 | 148 | – | – |
| [src/dash.rs#47](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dash.rs#L47) | `manifest` | 21 | – | – | – |
| [src/demux/avi.rs#9](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/avi.rs#L9) | `picture` | 43 | – | – | – |
| [src/demux/avi.rs#348](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/avi.rs#L348) | `chunk` | 46 | 212 | – | – |
| [src/demux/flv.rs#75](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/flv.rs#L75) | `tag` | 55 | 201 | – | – |
| [src/demux/frames.rs#186](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/frames.rs#L186) | `split` | 29 | 115 | – | – |
| [src/demux/frames.rs#577](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/frames.rs#L577) | `close` | 40 | 129 | – | – |
| [src/demux/frames.rs#788](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/frames.rs#L788) | `mpeg` | 31 | – | – | – |
| [src/demux/frames.rs#1048](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/frames.rs#L1048) | `order_mpeg4` | 21 | – | – | – |
| [src/demux/frames.rs#1119](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/frames.rs#L1119) | `order` | 25 | – | – | – |
| [src/demux/mkv.rs#143](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mkv.rs#L143) | `describe` | 54 | 160 | – | – |
| [src/demux/mkv.rs#430](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mkv.rs#L430) | `step` | 77 | 320 | – | – |
| [src/demux/mod.rs#346](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mod.rs#L346) | `name` | 32 | – | – | – |
| [src/demux/mod.rs#675](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mod.rs#L675) | `open` | 50 | 102 | – | – |
| [src/demux/mp4.rs#457](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mp4.rs#L457) | `describe` | 24 | 109 | – | – |
| [src/demux/mp4.rs#567](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mp4.rs#L567) | `picture` | 48 | 109 | – | – |
| [src/demux/mp4.rs#708](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mp4.rs#L708) | `sound` | 47 | 132 | – | – |
| [src/demux/mp4.rs#841](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mp4.rs#L841) | `samples` | 23 | 142 | – | – |
| [src/demux/mxf.rs#290](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mxf.rs#L290) | `walk` | 33 | 166 | – | – |
| [src/demux/mxf.rs#569](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mxf.rs#L569) | `pictures` | 24 | – | – | – |
| [src/demux/mxf.rs#752](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mxf.rs#L752) | `video` | 41 | 156 | – | – |
| [src/demux/mxf.rs#924](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/mxf.rs#L924) | `sound` | 30 | 125 | – | – |
| [src/demux/ogg.rs#101](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ogg.rs#L101) | `describe` | – | 128 | – | – |
| [src/demux/ogg.rs#317](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ogg.rs#L317) | `page` | 51 | 208 | – | – |
| [src/demux/ts.rs#370](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ts.rs#L370) | `describe` | 33 | – | – | – |
| [src/demux/ts.rs#428](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ts.rs#L428) | `programs` | 24 | – | – | – |
| [src/demux/ts.rs#591](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ts.rs#L591) | `packet` | 23 | – | – | – |
| [src/demux/ts.rs#815](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/demux/ts.rs#L815) | `packet` | 26 | – | – | – |
| [src/dts/core.rs#486](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/core.rs#L486) | `set` | 22 | – | – | – |
| [src/dts/core.rs#922](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/core.rs#L922) | `wide` | 41 | 125 | – | – |
| [src/dts/express.rs#712](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/express.rs#L712) | `second_grid` | – | – | 6 | – |
| [src/dts/express.rs#770](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/express.rs#L770) | `samples` | 23 | – | – | – |
| [src/dts/express.rs#837](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/express.rs#L837) | `band` | 21 | – | – | – |
| [src/dts/lossless.rs#384](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/lossless.rs#L384) | `read` | 27 | – | – | – |
| [src/dts/lossless.rs#464](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/lossless.rs#L464) | `band` | 25 | – | – | – |
| [src/dts/substream.rs#109](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dts/substream.rs#L109) | `asset` | 22 | – | – | – |
| [src/dvd.rs#83](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dvd.rs#L83) | `parse` | 31 | – | – | – |
| [src/dvd.rs#758](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/dvd.rs#L758) | `collect_menu` | 24 | 187 | – | – |
| [src/ffv1.rs#168](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ffv1.rs#L168) | `read` | 29 | 106 | – | – |
| [src/ffv1.rs#310](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ffv1.rs#L310) | `line` | – | – | 6 | – |
| [src/ffv1.rs#387](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ffv1.rs#L387) | `decode` | 30 | 120 | – | – |
| [src/ffv1.rs#545](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/ffv1.rs#L545) | `picture` | 40 | 117 | – | – |
| [src/flac.rs#231](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/flac.rs#L231) | `header` | 23 | – | – | – |
| [src/font.rs#572](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/font.rs#L572) | `run` | 49 | 174 | – | – |
| [src/hevc/filter.rs#105](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/filter.rs#L105) | `luma` | – | – | – | 8 |
| [src/hevc/filter.rs#173](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/filter.rs#L173) | `chroma` | – | – | – | 8 |
| [src/hevc/filter.rs#278](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/filter.rs#L278) | `offset` | 25 | 107 | – | – |
| [src/hevc/intra.rs#130](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/intra.rs#L130) | `predict` | 28 | – | – | – |
| [src/hevc/mod.rs#523](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/mod.rs#L523) | `scan` | 21 | – | – | – |
| [src/hevc/mod.rs#622](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/mod.rs#L622) | `slice` | 32 | 126 | – | – |
| [src/hevc/mod.rs#982](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/mod.rs#L982) | `decode` | 24 | 109 | – | – |
| [src/hevc/motion.rs#140](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/motion.rs#L140) | `merge` | 35 | 139 | – | – |
| [src/hevc/params.rs#151](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/params.rs#L151) | `parse` | 48 | 149 | – | – |
| [src/hevc/params.rs#621](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/params.rs#L621) | `independent` | 55 | 187 | – | – |
| [src/hevc/probe.rs#392](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/probe.rs#L392) | `run` | – | 103 | – | – |
| [src/hevc/residual.rs#100](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/residual.rs#L100) | `read` | 65 | 210 | – | – |
| [src/hevc/unit.rs#93](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/unit.rs#L93) | `offsets` | 23 | – | 6 | – |
| [src/hevc/unit.rs#307](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/unit.rs#L307) | `directions` | 21 | – | – | – |
| [src/hevc/unit.rs#392](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/unit.rs#L392) | `transforms` | 53 | 126 | – | 8 |
| [src/hevc/unit.rs#586](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/unit.rs#L586) | `component` | – | – | – | 8 |
| [src/hevc/unit.rs#635](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/hevc/unit.rs#L635) | `coefficients` | 29 | – | – | – |
| [src/huffyuv.rs#157](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/huffyuv.rs#L157) | `new` | 25 | – | – | – |
| [src/images.rs#123](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/images.rs#L123) | `raw` | 38 | 128 | – | – |
| [src/images.rs#336](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/images.rs#L336) | `gif` | 29 | 102 | 6 | – |
| [src/inflate.rs#90](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/inflate.rs#L90) | `expand` | 25 | – | – | – |
| [src/isolation/windows.rs#385](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/isolation/windows.rs#L385) | `spawn` | – | 120 | – | – |
| [src/jpeg.rs#351](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/jpeg.rs#L351) | `scan` | 22 | – | – | – |
| [src/jpeg.rs#485](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/jpeg.rs#L485) | `refine` | 21 | – | – | – |
| [src/jpeg.rs#670](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/jpeg.rs#L670) | `picture` | 30 | – | – | – |
| [src/lib.rs#299](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/lib.rs#L299) | `decode` | 24 | – | – | – |
| [src/mp2.rs#97](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mp2.rs#L97) | `layer1` | 21 | – | – | – |
| [src/mp2.rs#172](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mp2.rs#L172) | `layer2` | 25 | – | – | – |
| [src/mp3.rs#199](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mp3.rs#L199) | `spectral` | 58 | 204 | 6 | – |
| [src/mp3.rs#527](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mp3.rs#L527) | `frame` | 21 | – | – | – |
| [src/mp3.rs#602](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mp3.rs#L602) | `stereo` | 28 | – | – | – |
| [src/mpeg.rs#182](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg.rs#L182) | `fetch` | – | – | – | 8 |
| [src/mpeg.rs#384](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg.rs#L384) | `block` | 22 | – | – | – |
| [src/mpeg.rs#571](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg.rs#L571) | `slice` | 51 | 151 | – | – |
| [src/mpeg.rs#926](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg.rs#L926) | `header` | – | 112 | – | – |
| [src/mpeg.rs#1429](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg.rs#L1429) | `scan` | 27 | 125 | – | – |
| [src/mpeg4/h263.rs#149](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/h263.rs#L149) | `standard` | 23 | 122 | – | – |
| [src/mpeg4/h263.rs#394](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/h263.rs#L394) | `h263_macroblock` | 24 | – | – | – |
| [src/mpeg4/headers.rs#254](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/headers.rs#L254) | `layer` | 40 | 137 | 6 | – |
| [src/mpeg4/headers.rs#563](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/headers.rs#L563) | `picture` | 35 | 130 | – | – |
| [src/mpeg4/headers.rs#702](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/headers.rs#L702) | `trajectory` | – | 123 | – | – |
| [src/mpeg4/layer.rs#155](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/layer.rs#L155) | `bidirectional` | 21 | – | – | – |
| [src/mpeg4/layer.rs#488](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/layer.rs#L488) | `next_part` | 21 | – | – | – |
| [src/mpeg4/ms.rs#146](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/ms.rs#L146) | `ms_header` | 21 | – | – | – |
| [src/mpeg4/x8.rs#332](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/mpeg4/x8.rs#L332) | `x8_block` | 33 | – | – | – |
| [src/opus/celt.rs#246](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L246) | `allocate` | 48 | 199 | – | – |
| [src/opus/celt.rs#592](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L592) | `angle` | 21 | – | – | – |
| [src/opus/celt.rs#673](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L673) | `partition` | 21 | – | – | – |
| [src/opus/celt.rs#794](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L794) | `band` | – | – | – | 8 |
| [src/opus/celt.rs#844](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L844) | `pair` | – | – | – | 11 |
| [src/opus/celt.rs#917](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L917) | `spectrum` | 41 | 147 | – | – |
| [src/opus/celt.rs#1151](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/celt.rs#L1151) | `decode` | 24 | – | – | – |
| [src/opus/mod.rs#219](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/mod.rs#L219) | `frame` | 29 | 120 | – | – |
| [src/opus/mod.rs#359](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/mod.rs#L359) | `decode` | 22 | – | – | – |
| [src/opus/mod.rs#595](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/opus/mod.rs#L595) | `packet` | 28 | 140 | – | – |
| [src/packets.rs#146](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/packets.rs#L146) | `index` | – | 104 | – | – |
| [src/pcm.rs#514](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/pcm.rs#L514) | `aiff` | 22 | – | – | – |
| [src/png.rs#82](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/png.rs#L82) | `decode` | 43 | 158 | – | – |
| [src/repair/avc.rs#146](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/avc.rs#L146) | `search` | – | 140 | – | – |
| [src/repair/avc.rs#452](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/avc.rs#L452) | `pictures` | 31 | 187 | – | – |
| [src/repair/clips.rs#408](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/clips.rs#L408) | `arrange` | – | 101 | – | – |
| [src/repair/hevc.rs#139](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/hevc.rs#L139) | `search` | 23 | 154 | – | – |
| [src/repair/hevc.rs#370](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/hevc.rs#L370) | `shapes` | 38 | 174 | 9 | – |
| [src/repair/hevc.rs#582](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/hevc.rs#L582) | `pictures` | – | 130 | – | – |
| [src/repair/matroska.rs#83](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/matroska.rs#L83) | `entry` | 33 | 108 | – | – |
| [src/repair/parts.rs#377](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/parts.rs#L377) | `scan` | 55 | 176 | – | – |
| [src/repair/scan.rs#249](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/scan.rs#L249) | `test` | 42 | 142 | – | – |
| [src/repair/sound.rs#211](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/sound.rs#L211) | `listen` | – | 106 | – | – |
| [src/repair/wrap.rs#361](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/wrap.rs#L361) | `cut` | 21 | 125 | – | – |
| [src/repair/wrap.rs#499](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/wrap.rs#L499) | `streams` | 26 | 101 | – | – |
| [src/repair/wrap.rs#811](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/wrap.rs#L811) | `invent` | – | 108 | – | – |
| [src/repair/wrap.rs#1261](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/wrap.rs#L1261) | `wrapped` | 24 | 155 | – | – |
| [src/rtp.rs#80](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/rtp.rs#L80) | `connect` | 23 | 160 | – | – |
| [src/sbr.rs#36](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr.rs#L36) | `parse` | 35 | 143 | – | – |
| [src/sbr.rs#191](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr.rs#L191) | `parse` | 23 | – | – | – |
| [src/sbr.rs#382](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr.rs#L382) | `parse` | 40 | 115 | 6 | – |
| [src/sbr.rs#689](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr.rs#L689) | `render` | 47 | 170 | 6 | – |
| [src/sbr/ps.rs#61](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr/ps.rs#L61) | `parse` | 27 | – | – | – |
| [src/sbr/ps.rs#154](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/sbr/ps.rs#L154) | `process` | 34 | 203 | 7 | – |
| [src/stream.rs#53](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/stream.rs#L53) | `probe` | 40 | 141 | – | – |
| [src/theora.rs#177](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/theora.rs#L177) | `new` | 24 | – | – | – |
| [src/theora.rs#344](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/theora.rs#L344) | `new` | – | – | 6 | – |
| [src/theora.rs#724](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/theora.rs#L724) | `tokens` | 28 | – | – | – |
| [src/vc1/field.rs#240](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/field.rs#L240) | `field_block` | 22 | – | – | – |
| [src/vc1/filter.rs#8](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/filter.rs#L8) | `smooth` | – | – | 6 | – |
| [src/vc1/inter.rs#12](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/inter.rs#L12) | `predicted` | 34 | 119 | – | – |
| [src/vc1/inter.rs#131](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/inter.rs#L131) | `bidirectional` | 22 | – | – | – |
| [src/vc1/inter.rs#269](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/inter.rs#L269) | `frame_block` | 39 | 132 | – | – |
| [src/vc1/mod.rs#113](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L113) | `bitplane` | 29 | – | – | – |
| [src/vc1/mod.rs#303](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L303) | `filter_edges` | 22 | – | 8 | – |
| [src/vc1/mod.rs#862](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L862) | `common` | 30 | – | – | – |
| [src/vc1/mod.rs#941](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L941) | `decode` | 21 | 126 | – | – |
| [src/vc1/mod.rs#1076](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L1076) | `picture` | 24 | 103 | – | – |
| [src/vc1/mod.rs#1351](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/mod.rs#L1351) | `fetch` | 22 | – | – | – |
| [src/vc1/prediction.rs#39](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/prediction.rs#L39) | `predict` | – | – | – | 8 |
| [src/vc1/residual.rs#66](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/residual.rs#L66) | `intra_block` | 42 | 132 | – | – |
| [src/vc1/residual.rs#224](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vc1/residual.rs#L224) | `residual` | 24 | – | – | – |
| [src/vorbis.rs#43](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vorbis.rs#L43) | `read` | 29 | 114 | – | – |
| [src/vorbis.rs#427](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vorbis.rs#L427) | `add` | – | – | 7 | – |
| [src/vorbis.rs#545](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vorbis.rs#L545) | `new` | 29 | – | – | – |
| [src/vorbis.rs#634](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vorbis.rs#L634) | `packet` | 29 | 109 | – | – |
| [src/vorbis.rs#979](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vorbis.rs#L979) | `scan_ogg` | 31 | 119 | – | – |
| [src/vp6/mod.rs#414](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp6/mod.rs#L414) | `packet` | 22 | – | – | – |
| [src/vp8/mod.rs#240](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp8/mod.rs#L240) | `prepare` | 48 | 219 | – | – |
| [src/vp8/motion.rs#121](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp8/motion.rs#L121) | `modes` | 32 | 123 | – | – |
| [src/vp8/motion.rs#268](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp8/motion.rs#L268) | `inter` | – | – | – | 8 |
| [src/vp9/block.rs#134](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/block.rs#L134) | `partition` | 24 | – | – | – |
| [src/vp9/block.rs#218](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/block.rs#L218) | `block` | 23 | – | – | – |
| [src/vp9/block.rs#375](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/block.rs#L375) | `inter_modes` | 25 | – | – | – |
| [src/vp9/block.rs#452](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/block.rs#L452) | `references` | 43 | 131 | – | – |
| [src/vp9/block.rs#633](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/block.rs#L633) | `candidates` | 23 | 106 | – | – |
| [src/vp9/header.rs#156](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/header.rs#L156) | `parse` | 42 | 159 | – | – |
| [src/vp9/inter.rs#170](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/inter.rs#L170) | `scaled` | – | – | – | 8 |
| [src/vp9/mod.rs#420](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/mod.rs#L420) | `decode` | 35 | 172 | – | – |
| [src/vp9/residual.rs#274](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vp9/residual.rs#L274) | `tokens` | – | – | – | 8 |
| [src/vvc/affine.rs#153](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/affine.rs#L153) | `model` | – | – | 6 | – |
| [src/vvc/alf.rs#281](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/alf.rs#L281) | `adapt` | – | 111 | – | – |
| [src/vvc/alf.rs#435](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/alf.rs#L435) | `luma` | – | – | – | 9 |
| [src/vvc/aps.rs#36](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/aps.rs#L36) | `parse` | 22 | – | – | – |
| [src/vvc/aps.rs#212](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/aps.rs#L212) | `parse` | 24 | – | – | – |
| [src/vvc/deblock.rs#336](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/deblock.rs#L336) | `luma` | 39 | 110 | – | – |
| [src/vvc/header.rs#282](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/header.rs#L282) | `parse` | 34 | – | – | – |
| [src/vvc/header.rs#433](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/header.rs#L433) | `parse` | 69 | 178 | – | – |
| [src/vvc/inter.rs#187](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/inter.rs#L187) | `merge_unit` | 31 | – | – | – |
| [src/vvc/inter.rs#337](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/inter.rs#L337) | `candidates` | 22 | – | – | – |
| [src/vvc/inter.rs#429](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/inter.rs#L429) | `sent_unit` | 38 | – | – | – |
| [src/vvc/intra.rs#317](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/intra.rs#L317) | `matrix` | 23 | – | – | – |
| [src/vvc/mod.rs#495](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/mod.rs#L495) | `part` | – | 129 | – | – |
| [src/vvc/palette.rs#11](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/palette.rs#L11) | `palette_unit` | 69 | 202 | – | – |
| [src/vvc/params.rs#356](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/params.rs#L356) | `parse` | 43 | 147 | – | – |
| [src/vvc/params.rs#572](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/params.rs#L572) | `tools` | 31 | – | – | – |
| [src/vvc/params.rs#793](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/params.rs#L793) | `parse` | 30 | – | – | – |
| [src/vvc/params.rs#886](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/params.rs#L886) | `divide` | 31 | 115 | – | – |
| [src/vvc/params.rs#1060](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/params.rs#L1060) | `new` | 27 | 118 | 6 | – |
| [src/vvc/predict.rs#146](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/predict.rs#L146) | `predict_whole` | 21 | – | – | – |
| [src/vvc/residual.rs#122](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/residual.rs#L122) | `levels` | 71 | 216 | – | – |
| [src/vvc/residual.rs#339](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/residual.rs#L339) | `plain` | 34 | 109 | 6 | – |
| [src/vvc/sao.rs#55](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/sao.rs#L55) | `offset` | 22 | – | – | – |
| [src/vvc/texture.rs#30](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L30) | `residuals` | 24 | – | – | – |
| [src/vvc/texture.rs#159](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L159) | `transform_unit` | 54 | 116 | – | – |
| [src/vvc/texture.rs#332](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L332) | `rebuild` | 27 | – | – | – |
| [src/vvc/texture.rs#446](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L446) | `residual` | 23 | – | – | – |
| [src/vvc/texture.rs#749](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L749) | `predict_linear` | – | 103 | – | – |
| [src/vvc/texture.rs#898](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/texture.rs#L898) | `matrix_scale` | – | – | – | 8 |
| [src/vvc/tree.rs#239](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/tree.rs#L239) | `<closure_expression>` | 32 | – | – | – |
| [src/vvc/tree.rs#355](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/tree.rs#L355) | `node` | 29 | 137 | – | – |
| [src/vvc/unit.rs#183](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/unit.rs#L183) | `unit` | 64 | 137 | – | – |
| [src/vvc/unit.rs#368](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/vvc/unit.rs#L368) | `luma_mode` | 25 | – | – | – |

## Local verification at adoption

These results are for Linux x86-64 with dummy SDL drivers. They describe
one environment. The [quality guide](QUALITY.md) gives the commands.

| Check | Observation |
|---|---|
| Rust unit and integration tests | 340 passed in debug and 340 in release. Each had 22 ignored tests, some exercised separately by the local drivers. |
| Toolchain and targets | Rust 1.93.0 checked all host targets. The Linux ARM64 library cross-check also passed. No ARM64 device was used. |
| Project checks | Nine Python regression tests, code map, Bear Design with parsers, rustfmt and the Clippy comparison passed. |
| Playback | Three process isolation tests, 30 quick-start cases, 16 stall cases and eight menu and focus runs passed. |
| Independent comparisons | All 111 lossless files, the codec script, 19 lifetime checks, the playback matrix and 21 timing comparisons passed. |
| Generated compatibility survey | 352 passed and one x265 encode was skipped on the first run. The two-slice case passed separately with an explicit two-thread pool. Stream inspection confirmed two slices in each of 50 frames. |
| PCM reference | Three passes of 71,972 stereo frames each matched exactly. |
| Partial recordings | All checks passed, including expected refusals for missing headers. |
| Coverage | No coverage percentage was collected. |

### Results that need follow-up

- **Timing under load.** During concurrent runs one damaged-file case
  exceeded the four-second limit. Another run with one worker exceeded it
  on two different inputs. All 3,000 cases completed without faults in a
  separate run using the original limit. The loopback RTP test timed out
  once. The complete network suite passed separately. Track both as
  intermittent until the cause is confirmed. To reproduce, run
  `python tests/local.py "hostile files" network` and compare the per-step
  logs with a run during a CPU-intensive build.
- **Unavailable integrations.** This machine denied Unix socket creation,
  preventing D-Bus from starting. Docker distribution checks, the Windows
  build and Wine tests lacked their platform tools. The SDL focus exercise
  does not cover physical display, audio hotplug or native Windows Alt+Tab.
- **HEVC repair.** The default repair suite passed 91 of 96 available
  cases. FFmpeg lacked libopenh264 and libkvazaar for four other inputs.
  The five failures were reproduced individually. On identical damaged
  inputs, both the original `1dbd9d0` executable and the new one reported
  that no settings fit without a reference. The recording with gaps
  recovered ten seconds in three parts on both builds when supplied a
  healthy clip. See the [follow-up below](#hevc-repair-follow-up) for
  the resolution of these five cases.

To repeat the five comparisons, build the repair example on each revision
and use the same FFmpeg build for both. The `alone` cases have no healthy
recording, `search` tests missing settings and `islands` tests separated
pieces with and without a healthy file.

```sh
cargo build --locked --release --example repair
python tests/repair.py alone hevc-aac.mp4 hevc-pcm.mov
python tests/repair.py search hevc-1080p25 hevc-2160p24-10
python tests/repair.py islands hevc-aac.mp4
```

## HEVC repair follow-up

The [x265 recovery path](../DEVELOPMENT.md#hevc-repair) tests ultrafast
settings together. On a recording without its index, the previous search
could drop that combination before decoding a single picture with it.
The inferred settings also have to pass the picture-order check so that
repeated fragments from an older recording do not win by frame count.

On Linux with FFmpeg 7.1.6, all 15 cases selected by
`python3 tests/repair.py hevc -v` passed, including the five failures
recorded above. The comparison thresholds are unchanged. The release
test run passed 345 tests, including the five new regression tests,
with 22 ignored.

The damaged MP4 containing parts of two recordings yielded the same
three sections with and without a healthy file. Both runs recovered 287
of about 290 expected pictures. Every recovered picture matched the
original and sound stayed in sync.

The 4K comparison allows an approximate match when the bit depth is
unknown. At `770a8cf`, the 10-bit source without a reference yielded 72 frames at
24 fps in 8 bits. With a separate 10-bit recording made using the same
settings, all 72 decoded frames matched the original at 10 bits.

## HEVC bit depth without a reference

The [depth regression suite](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/tests/repair_depth.py) uses a separate
directory for each damaged recording. The original is available to the
comparison code only. FFmpeg reports the decoded pixel format and a
checksum for every frame. The tests also check the compressed packet
bytes, so converting the video to the expected format cannot pass.

On Linux with FFmpeg 7.1.6, a 10-bit x265 clip with no surviving index
was identified automatically with each of the three decoded picture
hash formats. A matching picture hash took precedence over stale 8-bit
encoder notes from another recording of the same size. A separate test
kept only the fixed fields of the MP4 decoder configuration at the end
of the recording and recovered the correct depth.

The 3840×2160 sample with its settings and encoder notes removed has
two plausible interpretations. Automatic repair reported uncertainty.
With **Save both if uncertain**, the 10-bit copy matched all 72 original
decoded frames. The 8-bit copy decoded all 72 but matched none. On the
1920×1080 8-bit sample the 8-bit copy matched all 125 original frames.
These comparisons show why automatic repair offers a second copy.

### Damaged headers, audio gaps and verification

On Linux with FFmpeg 7.1.6, a 320 × 180 Main 10 clip with a picture
hash and a stale but complete 8-bit configuration produced zero matching
frames out of 30 on `9e5461e`. With the hash checked first, all 30 match.
With only an 8-bit neighbour and no decisive evidence, the repair reports
uncertainty and offers a comparison. A damaged hash also leaves the result
uncertain in this example.

The [packet tests](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/tests/repair_packets.py) keep all 30 video packets
in decode order, their presentation times, every AAC packet and all
decoded pictures. They cover MD5, CRC, checksum and a manual 10-bit
choice. Replacing the AAC bytes with noise still leaves all 30 video
packets intact, including their suffix messages.

The [repair option tests](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/tests/repair_options.py) use a separate
healthy reference for six-channel 24-bit PCM at 48 kHz. The first test
at 25 fps recovered only 18 of 25 video frames. Allowing wider gaps for
aligned PCM blocks and accounting for delayed audio in the last run now
preserves every frame and all 864,000 audio bytes. Comparisons at
24000/1001 and 60000/1001 fps also match, including channel order.

The [writer test](https://github.com/xTheBearx/bear-player/blob/9d0a1a2ae2ec8b28191d0e6df0f2f98915e3d56c/src/repair/depth/output/tests.rs) counts reads for
three separate input packets while saving two interpretations. It records
three input reads and six key-picture checks across the reopened copies.
This measures the write phase. Scanning and inferring settings require
their own reads. The sparse-file test exercises offsets beyond 4 GiB
without claiming a throughput measurement for a dense 4 GiB recording.
