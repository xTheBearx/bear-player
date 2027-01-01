# Reviewing large Bear Player files

Bear Design recommends 500 lines per source file, calls for a review above
1,000 and sets a maximum of 2,500. The 23 entries below record the earlier
ownership review. See the updated splits below and run the unfiltered
checker for current sizes. An entry here grants no exemption.

## Splits on 2026-12-31

- AC-3 block decoding and transient correction now live in `src/ac3/`.
- DTS Express separates the residual grid and synthesis stages under
  `src/dts/express/`.
- MPEG separates the slice, indexed reader and tests in `src/mpeg/`.
- DVD menu composition lives in `src/dvd/buttons.rs`.
- Opus splits framing, SILK parameters and hybrid resampling under
  `src/opus/`. The later CELT split is described below.
- VC-1 separates plane handling, picture syntax, field interpolation,
  reconstruction and frame handling under `src/vc1/`.

## Follow-up work on the compliance branch

- The MP4 reader separates descriptions, metadata, sample tables and
  fragments. DVD title and register logic live beside the menu code.
- AAC separates layout, channel syntax and synthesis. The DTS core,
  lossless and extension readers have distinct modules. CELT separates
  its decoding stages under `src/opus/celt/`.
- HEVC separates picture setup from coding tree decoding. Sequence,
  scaling and slice parameters live under `src/hevc/params/`.
- AV1 groups probability tables by syntax element. MPEG-4, Theora and
  VP9 keep their own packet and reconstruction state.
- The Windows Media test driver delegates fixture creation, comparison
  and self-checks to `tests/wma_cases/`.

Run the checker after moving a responsibility. Its file review threshold
and preferred length are independent.

## Earlier review

## How to decide where to split

For files above 500 lines, start with the [code map](CODE-MAP.md) and the
recent changes to the file. A decoder often passes the same bit reader,
reference pictures or sample history through several steps. Keeping those
steps together makes it easier to check what a seek resets and what the
next frame inherits. Likewise, keeping a table beside its dimensions makes
indexing errors easier to spot.

Prefer a split when two changes repeatedly compete for the same file or
when one part can take a small input and be tested on its own. A busy file
below 500 lines can deserve that work first. Move the code in a separate
commit, preserve its callers and run the relevant regression cases before
changing behavior. Revisit the decisions below when the indicated work
comes up.

## Containers, discs and repair

### [src/demux/frames.rs](../src/demux/frames.rs)

Elementary stream framing produces packets and assigns display times when
the container supplies only decode times. If picture ordering needs new
codec rules, extract the ordering pass with tests for packed B pictures
and hidden reference frames. Keep byte boundary detection in the framer.

### [src/demux/mp4.rs](../src/demux/mp4.rs)

The MP4 and QuickTime reader builds tracks from sample descriptions,
tables and fragments. If a new codec adds sample entry variants, move
`picture`, `sound` and the descriptor reader together. They can be tested
with individual entries independently of the file's sample offsets.

### [src/demux/mxf.rs](../src/demux/mxf.rs)

The MXF reader connects package metadata to the recorded video and audio
packets. If more recorder channel layouts need support, separate the
audio track builder and its `mates` and `pair` logic. Exercise that split
with a recording missing packets from one of two mono tracks.

### [src/demux/ts.rs](../src/demux/ts.rs)

The transport and program stream readers share packet assembly and clock
handling. If the two readers need different recovery rules, move `Program`
and its DVD packet handling into a sibling module. Keep clock wrap and
discontinuity handling shared.

### [src/dvd.rs](../src/dvd.rs)

DVD navigation ties title sectors and register state to the destinations
of menu buttons. If animation or hover rendering changes independently,
extract `MenuPicture`, its overlay and animation. Test that advancing a
picture leaves button destinations unchanged.

### [src/repair/wrap.rs](../src/repair/wrap.rs)

Repair joins surviving stretches of a recording by matching packet formats,
track descriptions and timing. If support for another damaged container
requires reconstructing its header, separate header recovery from packet
copying. Test the recovered description against a known good header.

## Audio

### [src/aac.rs](../src/aac.rs)

AAC decoding uses the stream configuration to route channel elements
through prediction and synthesis. If transport support grows, move LOAS
length detection and the `Latm` reader together. Test consecutive packets
where the second reuses the first packet's configuration.

### [src/ac3.rs](../src/ac3.rs)

AC-3 and enhanced AC-3 share channel allocation and block decoding. If
support for dependent substreams expands, separate frame identification,
word ordering and extension sizes. A test can check the boundaries of a
complete audio unit before decoding its blocks.

### [src/dts/core.rs](../src/dts/core.rs)

The DTS core decoder applies extensions to the channels and bands of the
same frame. If X96 high frequency reconstruction changes independently,
extract the widening routines with tests that compare the original core
bands and the added bands.

### [src/dts/express.rs](../src/dts/express.rs)

DTS Express reconstructs tones and residual bands on a shared sample grid.
If the tone envelopes change, move `add_tones` and `add_group` together
with the tone state. Check phase continuity across a frame boundary.

### [src/opus/mod.rs](../src/opus/mod.rs)

Opus packet framing and channel mapping determine which decoded samples
belong to each logical stream. If chained Ogg playback changes, extract
`Link` and `Track` with tests for gaps and final granule trimming. Keep
the packet decoder usable by other containers.

### [src/opus/celt.rs](../src/opus/celt.rs)

CELT reconstructs spectral bands under a shared bit budget and transforms
them into overlapping audio frames. If another synthesis path is added,
separate the window, inverse transform and overlap handling. Compare
consecutive frames to catch differences at the join.

### [src/vorbis.rs](../src/vorbis.rs)

Vorbis packet decoding relies on codebooks and floor and residue mappings
from the setup header. If Ogg page handling changes across codecs, move
`scan_ogg`, the page checksum and page events together. Verify the shared
reader with both Vorbis and Opus streams.

## Video

### [src/avc/mod.rs](../src/avc/mod.rs)

The H.264 decoder coordinates slice work, field pairing and reference
pictures. If more supplemental messages need support, move `messages` and
`recovery` into a parser that can be tested on individual payloads. Leave
the decision about when to present a recovered picture in the decoder.

### [src/hevc/mod.rs](../src/hevc/mod.rs)

HEVC picture assembly tracks active parameter sets, slice work and the
references needed for output. If inspection needs additional block data,
separate `info` and its conversion to `FrameInfo`. Check that inspection
leaves decoded pictures and presentation order unchanged.

### [src/hevc/params.rs](../src/hevc/params.rs)

HEVC slice headers use defaults supplied by the sequence and picture
parameter sets. If tile support grows, extract the `Tiles` calculations
and the nonuniform tile tests. Keep the bitstream reader responsible for
selecting the applicable parameter sets.

### [src/mpeg.rs](../src/mpeg.rs)

MPEG-1 and MPEG-2 video share picture headers and reference ordering.
If file seeking needs further indexing work, move `Indexed`, its entries
and timeline construction together. Check that a seek to a field pair
shows the same picture as decoding from the beginning.

### [src/mpeg4/mod.rs](../src/mpeg4/mod.rs)

The MPEG-4 Part 2 and H.263 family share macroblock state and reference
frames across several header formats. If another variant needs its own
resynchronization rules, extract the slice recovery decisions and test
where decoding resumes after a damaged packet.

### [src/theora.rs](../src/theora.rs)

Theora and VP3 use the same reconstruction steps with different setup
data. If the VP3 code assignments need revision, move the fixed VP3
tables beside their setup routine. Test the resulting codebooks before
passing them to the shared picture decoder.

### [src/vc1/mod.rs](../src/vc1/mod.rs)

VC-1 coordinates progressive pictures, interlaced frames and field pairs
through one decoder. If transform work changes independently of picture
handling, extract `four`, `eight` and `inverse` together. Test each block
shape against known coefficients and reconstructed samples.

### [src/vvc/params.rs](../src/vvc/params.rs)

VVC picture partitions depend on the sequence's subpictures and block
sizes. If another slice layout is needed, separate `Layout` and its tile
and raster calculations. Check the coverage of each subpicture from
parsed parameters without reading a bitstream again.

## AV1 reference tables

### [src/av1/cdf_tables/base.rs](../src/av1/cdf_tables/base.rs)

This file holds one coefficient probability table. `split_contexts` keeps
unused context positions aligned across transform sizes. If the table
is generated in separate parts, divide it by quantizer group and verify
every index of the assembled table against the original.

### [src/av1/tables.rs](../src/av1/tables.rs)

These constants map AV1 specification indices to decoder values. If
interpolation filters need independent updates, move the subpixel and
warped prediction filters into a prediction table module. Preserve the
filter order and check each phase against the original rows.
