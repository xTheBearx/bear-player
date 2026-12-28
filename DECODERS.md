# Decoder scope and verification

The playback code is Rust. It does not invoke or link FFmpeg, libVLC, an operating system media decoder or a third-party codec crate. SDL receives RGB frames and stereo floating-point samples.

## Audio

- MPEG-1/2/2.5 Layer III uses side information, a bit reservoir, Huffman pairs and count1 groups, scalefactors, requantization, mid/side reconstruction, alias reduction, short and long IMDCT windows, overlap and polyphase synthesis. The low sampling frequency path reads one 576-sample granule per frame with separate scalefactor partitions at 8, 11.025, 12, 16, 22.05 and 24 kHz. No free format, intensity stereo, gapless tag trimming or CRC verification. Encoder padding and the Xing frame can be audible as silence at track boundaries.
- AAC-LC supports one mono or stereo element per packet, 1024/128 spectral lines, grouped short windows, scalefactors, spectral Huffman coding, pulse data, noise substitution, intensity and mid/side stereo, temporal noise shaping, sine/KBD windows and overlap. No 960-sample transforms, program configuration elements or multiple raw blocks per ADTS frame. Synthesized noise is deterministic per packet and can differ from other decoders. Files using unsupported extensions are outside the tested profile.
- HE-AAC v1 doubles the AAC-LC core rate and outputs 2048 samples per channel. The SBR path reconstructs upper bands using complex QMF analysis and synthesis, envelope and noise data, inverse filtering, harmonics and stereo coupling. Band limiting, gain smoothing, transient handling and a fixed complex noise sequence improve high-frequency reconstruction. Limiter grouping remains approximate. Single-rate SBR is unsupported.
- HE-AAC v2 supports parametric stereo with a mono core. The decoder reads IID and ICC deltas, splits low QMF bands, decorrelates with fractional delays and all-pass filters, suppresses transients in the diffuse path and interpolates stereo mixing matrices. IPD/OPD extensions use differential phase decoding, circular smoothing and complex rotations. Phase handling has a synthetic bit-level test. End-to-end phase conformance remains unverified. Type B mixing and changes of resolution use approximations. Tests focus on ordinary stereo ADTS and M4A signals.

## Video

H.264 supports a subset of Baseline, Main, High and High 10 profiles plus selected 12-bit streams with 8–12 bit 4:2:0 pictures. It decodes CAVLC and CABAC, intra 4×4, 8×8 and 16×16 prediction, CAVLC I_PCM, P and B partitions, spatial and temporal direct prediction with 8×8 inference, fractional motion compensation, weighted P prediction and both implicit and explicit weighted biprediction. Reconstruction includes 4×4 and 8×8 transforms, cropping and deblocking. Short-term references include B pictures, P and B list reordering and MMCO 1. Input must use constant parameters and parameter set IDs zero. The player assumes limited-range BT.601. Raw video defaults to 25 fps without timing information.

- Samples stay at coded precision through prediction, transforms, filtering and reference storage. The RGB display uses the top eight bits. Tests exercise 8 and 10 bits plus a generated 12-bit 4:2:0 CAVLC stream with PCM and DC prediction. There is no HDR tone mapping.
- Consecutive progressive slices can start on any macroblock. MBAFF slices require pair rows. The player groups Annex B slices during indexing, resets predictors and entropy state at slice boundaries and filters after assembly. Slices must share picture type, list order and filter settings. Out-of-order slices and flexible macroblock ordering are unsupported.
- MBAFF I, P and B pictures can mix frame and field pairs with CABAC or CAVLC. Neighbor mapping accounts for the signalled pair layout, including the top-left predictor across a mixed edge. Direct prediction selects the colocated block in the reference pair and converts vertical motion and field parity following ITU-T H.264 §8.4.1.2 and Table 8-8. Field-specific picture order counts drive temporal weights.
- Separately coded complementary fields use half-height reference planes. Annex B indexing groups consecutive opposite parities as a display unit. For length-prefixed input both fields must share a sample. Tests cover CAVLC field pairs in both orders, spatial and temporal B direct modes, L0/L1 and bidirectional motion, short-term list modification and explicit weights. Separate-field CABAC tests include skipped macroblocks plus nonzero signed coefficients for I, P and B pictures in both field orders. The test encoder uses the project’s probability tables and independently emits arithmetic intervals. FFmpeg decodes the same bytes for comparison. Fixtures exercise luma and chroma DC and AC, 4×4 and 8×8 field scans and direct prediction.
- PAFF transitions split a frame into parity-specific planes or weave a complementary reference pair. Frame motion metadata survives a round trip, including odd vertical quarter-pel displacements. Tests switch both ways without a new IDR and compare both playback paths. Missing field partners and arbitrary field timing remain unsupported.
- The desktop applies motion-adaptive deinterlacing to the displayed RGB picture. It detects line extrema and temporal change, then chooses vertical or diagonal interpolation. A seek resets temporal history. The first picture uses spatial detection alone. Fine patterns and uncertain field order can still produce artifacts. D switches back to weaving. The raw decoder API retains both original fields for comparison and subsequent prediction.

Other unsupported features include long-term references, SP/SI pictures, custom scaling lists, CABAC PCM, depths above 12 bits and other chroma formats. Unsupported media can stop partway through playback. The decoder has no hardware acceleration or throughput guarantee.

## File access

- WAV, RF64, BW64 and AU seek by byte stride. Fixed Y4M frames use a six-byte FRAME header including LF. Native FLAC builds a progressive offset index and can decode intervening frames on a first forward seek.
- MP3 and ADTS scan frame headers before playback, retaining one seek checkpoint per 256 frames. A cache holds at most 12 decoded packets. A seek warms preceding transform and reservoir state. SBR seeks replay audio from the beginning to recover filter history, so distant seeks can be slow. Annex B scans start codes and seeks to IDR slices.
- MP4 uses ordinary sample tables, AVC sample durations and signed or unsigned composition offsets and simple AAC start trims from edit or iTunSMPB metadata. The moov box and individual packets are capped at 64 MiB. Matroska indexes unlaced SimpleBlocks and BlockGroups with known sizes and a declared frame duration. Multiple AAC tracks can be selected by reopening the stream and seeking to the old position. The player supports MP4 tx3g and Matroska text BlockGroups with duration, up to 16 MiB of text packet data per MP4 track or Matroska file. No timestamp discontinuities. Indexes are capped at four million packets per MP4 track or Matroska file. Video seeks decode forward from a sync sample. Streaming buffers up to 16 future frames. MP4 and Matroska map packets to unique sorted presentation timestamps relative to the first picture. A lone zero final MP4 sample delta uses the smallest earlier positive step. Annex B uses picture order counts (types 0 and 2), assuming regular two-count steps.
- MP3 and ADTS checkpoints and progressive FLAC anchors can persist locally. Cache entries are keyed by path, modification time, length and file edges. Checksums detect accidental damage. A shared writable cache is unsuitable for untrusted users.
- After a strict initial probe the desktop enables recovery. For intact packet boundaries, failed MP3, ADTS and movie AAC packets can become silence. For configured AVC in MP4 or Matroska a failed packet can trigger black frames up to a verified IDR sync sample. Corrupt headers, initial probe failures, lost packet boundaries or missing later sync points can still stop playback. Strict library calls and the benchmark leave recovery disabled.
- Planar 8-bit 4:2:0 display conversion dispatches to AVX2 or SSE4.1 on x86-64 and NEON on AArch64, with scalar fallback. Other supported sampling patterns use scalar conversion. SIMD comparison tests exercise the backends available on the test host.
- Whole-file decoding remains available for existing formats such as AVI, AIFF and Ogg FLAC. Playlist and subtitle files are read in full.

## Numerical data provenance

The decoding algorithms and parsers were written for Bear Player. Standard numerical data was transcribed and reformatted using the following FFmpeg and x264 table files as machine-readable references. No decoder functions are imported. The [standards index](STANDARDS.md) links to the specifications.

| Numerical data | Specification and transcription reference |
|---|---|
| Layer III Huffman pairs, quadruples and synthesis coefficients | ISO/IEC 11172-3 Annex B, [codebooks](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/mpegaudiodec_common.c), [half window](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/mpegaudiodsp_data.c) |
| AAC scalefactor and spectral codebooks, band edges | ISO/IEC 14496-3, [tables](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/aactab.c) |
| AVC coefficient tokens, zero counts, run lengths and filter thresholds | ITU-T H.264 sections 8.7 and 9.2, [CAVLC](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_cavlc.c), [filter](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_loopfilter.c) |
| AVC context initialization, arithmetic transitions, significance maps and 8×8 scaling | ITU-T H.264 sections 8 and 9.3, [initialization](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_cabac.c), [probability and scan tables](https://github.com/mirror/x264/blob/master/common/tables.c), [scaling](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264data.c) |
| SBR QMF prototype with sign normalization, band offsets and Huffman codes | ISO/IEC 14496-3, [filter and offsets](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/aacsbrdata.h), [codebooks](https://github.com/FFmpeg/FFmpeg/blob/n5.1/libavcodec/aacsbrdata.h) |
| Low sampling frequency band widths and scalefactor partitions | ISO/IEC 13818-3 and the informal MPEG-2.5 extension, [tables](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/mpegaudiodec_common.c) |
| Field scans and CABAC significance offsets | ITU-T H.264 sections 8 and 9.3, [scans](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_slice.c), [contexts](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_cabac.c) |
| SBR noise sequence, PS Huffman codes, mappings and filter coefficients | ISO/IEC 14496-3, [noise](https://github.com/FFmpeg/FFmpeg/blob/n5.1/libavcodec/aacsbrdata.h), [PS tables](https://github.com/FFmpeg/FFmpeg/blob/n5.1/libavcodec/aacpsdata.c), [hybrid filter constants](https://github.com/FFmpeg/FFmpeg/blob/n5.1/libavcodec/aacps_tablegen.h) |

In src/vlc.txt each line holds one variable-length codebook. Each pair is hexadecimal, with a sentinel one bit before the codeword to preserve leading zeroes, followed by the decoded symbol. Lines 1–17 cover Layer III, 18–29 cover AAC, 30–59 cover AVC, 60–69 cover SBR and 70–79 cover PS. The prefix trees are built once by src/bits.rs.

## Test interpretation

The codec tests generate short deterministic signals and video patterns. They compare MP3 after compensating for the specific encoder delay, AAC-LC with noise substitution disabled for sample comparisons, and H.264 after applying identical RGB rounding to reference YUV. A separate AAC fixture exercises noise substitution across seeks. Sparse files test addressing beyond the old limit without storing gigabytes of footage. The optional desktop soak test uses fully allocated media and a real-time SDL audio queue. It pauses at 135 seconds and checks the playback clock, write position and queued bytes for one second. It requires all 5,480 frames in sequence through the last frame, a maximum tick gap below one second and matching frame hashes on four paused seeks followed by resume. The generated movie uses moving I_PCM video and AAC audio. This isolates large-file playback from inter-frame prediction performance, which the smaller codec tests exercise separately. Dummy drivers do not measure physical presentation or speaker timing.

The Base64 fixtures under tests/fixtures are synthetic 16-bit stereo WAV signals encoded with fdkaac 1.0.6 (libfdk 2.0.3) using `-p 5 -b 48000` and additionally `-f 2` for ADTS. The expressions below use FFmpeg aevalsrc syntax.

- he.aac and he.m4a use `0.6*sin(300*t)|0.4*cos(533*t):s=44100:d=0.55`.
- hf.aac uses `0.24*sin(2*PI*725*t)+0.13*sin(2*PI*15400*t)|0.28*sin(2*PI*1200*t)+0.1*sin(2*PI*13700*t):s=48000:d=0.4`. Both upper tones exceed the core Nyquist frequency. This case exercises actual high-band reconstruction and shows a larger waveform error than the low tones.

For HE-AAC v2 the same encoder uses `-p 29 -b 32000` and additionally `-f 2` for ADTS. These tests compare both channels against a reference and check that the output preserves separation.

- ps.aac and ps.m4a use `0.3*sin(2*PI*440*t)|0.3*cos(2*PI*2200*t):s=44100:d=0.8`.
- wide.aac uses `0.3*sin(2*PI*440*t)+0.2*sin(2*PI*460*t)|0.3*cos(2*PI*440*t)+0.2*cos(2*PI*460*t):s=44100:d=0.8`.

### Transport streams

Open .ts, .mts and .m2ts files with 188-byte TS or 192-byte timestamped packets. The first PAT program and first supported video and audio tracks are used. AVC, MPEG-1 and MPEG-2 video, ADTS AAC and Layer II and III audio are supported. The reader checks PSI CRCs, continuity counters and PES bounds, aligns audio onset and uses presentation timestamps when one is present per frame. Desktop playback keeps one checkpoint per PES and reads audio and video through separate seekable cursors. Scrambled streams, discontinuities and program changes are unsupported.

### MPEG video, systems and Layer II

The original frame-picture decoder implements MPEG-1 and MPEG-2 4:2:0 sequence and picture headers, GOP reordering, I/P/B slices, skipped macroblocks, bidirectional half-pel frame prediction, both coefficient VLC tables, linear and nonlinear quantizers, zigzag and alternate scans, field DCT in frame pictures and mismatch control. Interlaced field prediction, field pictures, scalability, pulldown cadence, changing geometry and damaged video are outside this subset. The cosine transform is shared with baseline JPEG. The four 24-frame synthetic comparisons allow at most eight RGB codes of difference per channel and less than 0.1 mean absolute error per frame for IDCT rounding.

The systems reader also accepts MPEG-1 and MPEG-2 program packs and MPEG video in TS. It selects the first standard video and audio stream IDs. Unencrypted DVD folders support linear chapters, direct jumps and separate or interleaved angle cells. For interleaved cells, the first NAV pack identifies the selected VOB and cell. The reader follows VOBU lengths, skipping other cells, with a 131,072-unit limit per title. Switching cameras restarts playback. Encrypted discs are unsupported. Desktop playback indexes each picture and restarts at sequence headers, accounting for open GOPs. Full diagnostic decoding still has independent 512 MiB input and decoded RGB limits. Desktop indexing caps each PES at 64 MiB and each track at four million PES entries.

Layer II uses ISO 11172-3 subband allocation, grouped and ungrouped quantization and the shared synthesis filter bank. The low sample rate extension uses ISO 13818-3. Standalone MP2 files use the bounded playback path with cached seek anchors. The tests check seven stereo rate/bitrate combinations from 16 to 48 kHz and compare the timing of program stream audio against packet timestamps. Free-format frames and CRC verification are unsupported.

### Vorbis I

The decoder handles ordered or sparse codebooks, lookup types 0–2, floor 1, residue 0–2, mapping 0, channel coupling and variable block overlap. Ogg playback validates page sequence and CRC, indexes continued packets and uses the final granule position as the sample count. A seek primes overlap from the preceding packet. WebM and Matroska accept Xiph-laced private headers and unlaced audio blocks. The default test suite checks mono and stereo PCM at five rates, including seeks in Ogg and WebM. Floor 0, multichannel streams, chained or multiplexed Ogg, nonzero initial granules and WebM discard padding are unsupported.

### AC-3 and Enhanced AC-3

Raw .ac3, .eac3 and .ec3 use the indexed audio reader. MPEG-TS supports native stream types and descriptor-signaled private audio. Matroska accepts unlaced AC-3 and E-AC-3 with one presentation interval per audio block. Program streams support the first DVD AC-3 private substream. Output is mono duplicated to stereo or stereo, with a fixed stereo fold-down for multichannel content that omits LFE. Dynamic range metadata and dialogue normalization are not applied.

E-AC-3 can include an optional table of audio block offsets. Sequential decoding consumes the table and locates blocks from their syntax, so seeking still starts on a sync frame.

Transient pre-noise processing uses per-channel sample history and complementary Hann fades before the stereo mix. The indexed readers replay earlier frames to recover signalled onsets after a seek. Samples before the start of a stream are treated as silence.

AC-3 uses integer bit allocation, exponent reuse, grouped and signed quantizers, channel coupling, rematrixing and windowed overlap. Dither is seeded per frame so a seek produces repeatable samples. The short-block transform still needs independent transient fixtures. E-AC-3 accepts full-rate streams using conventional or enhanced coupling and fixed frame duration. Up to eight dependent streams can follow program zero. Each has its own transform overlap. The decoder uses the speaker map to replace core channels or add new channels to the stereo mix. Indexing, streaming and seeking count the whole group as one interval. Mixing metadata is parsed but the fixed fold-down remains in effect. Spectral extension uses band translation, wrap attenuation and energy-matched deterministic noise. Enhanced coupling uses the E.2.5 speaker gain tables. Its regression compares a recoded synthetic frame to conventional coupling at the same gain and checks attenuation and muting separately. Additional independent programs are unsupported. Frame CRC validation is pending.

Adaptive hybrid transform decoding reads six-block vectors, applies gain-adaptive scalar dequantization and runs a six-point inverse transform per bin. The tests compare eight synthetic streams against an independent decoder and exercise seeking, all four gain modes and both signs of escaped levels. One low-rate case differs from the local FFmpeg reference. For five-bit vector index zero, Bear Player follows [ETSI TS 102 366 Table E.3.4](https://www.etsi.org/deliver/etsi_ts/102300_102399/102366/01.04.01_60/ts_102366v010401p.pdf) and [ATSC A/52 Table E4.4](https://www.atsc.org/wp-content/uploads/2021/04/A52-2018.pdf). A unit test checks all six coefficients against that entry. Very low-rate dither can also differ.

The suite compares stereo tone output at 32, 44.1 and 48 kHz. A separate low-bitrate test checks energy and correlation because the reference decoder and player use independent random sequences. The six-channel test checks seeking through the stereo downmix, not speaker routing.

## ASF video

The WMV1 and WMV2 decoder handles single-slice intra pictures with frame-level or macroblock
run/level tables, predicted DC and coded-block patterns, all three coefficient
escape forms, and 8×8 inverse transforms. The prefix assignments shared with
SMPTE ST 421 are listed by table number in src/wmv.rs. Synthetic tests compare
the rendered pictures against reference YUV using the MPEG IDCT tolerance.

Indexed playback reads one picture at a time (32 MiB compressed limit) and
can read supported audio alongside it. Picture timestamps must increase.
The first ASF payload timestamps set the relative start of the two tracks.
For WMA Standard, the first decoded sample follows two startup blocks.
The decoder uses the corresponding ASF timestamp when it falls within
one millisecond of the calculated time. Delayed audio starts with silence rounded to the nearest sample. Delayed
video holds black until its first picture. Later audio discontinuities and
other codec-specific latency corrections are outside this timing model.
The last picture uses the mean interval, or 40 ms for a single picture.
For P pictures the decoder predicts half-sample motion vectors, interpolates
luma and chroma, and adds 8×8 residuals. It keeps the complete padded reference
until the next picture. Seeking starts at the nearest key picture, retaining
the previous reference on forward seeks. Fully skipped WMV1 pictures and
recognized WMV2 repeats can share a reference directly.

Books 102–107 were measured with synthetic test packets. Controlled changes
to six blocks identified the macroblock prefixes. A textured reference and
half-sample shifts identified both motion difference tables. Single-coefficient
patterns established the inter scan. The regression suite compares moving
crops at three quantizers with independent reference output.

WMV2 P pictures support explicit skip maps grouped by macroblock, row or
column and all three quantizer-dependent CBP choices. Extended motion
uses a separable four-tap luma filter with intermediate clipping and
optional horizontal quarter offsets. Chroma stays at half-sample precision.
Inter residuals support 8×8, 8×4 and 4×8 transforms selected per picture,
macroblock or coded block. Each half has its own run and level sequence.
Intra AC prediction uses directional scans and adds the selected neighbor’s
quantized edge before dequantization. Both scan orders were measured with
isolated coefficients.

WMV3 supports progressive Simple and Main profile intra pictures following
[SMPTE ST 421](https://pub.smpte.org/doc/st421/20060224-pub/st0421-2006.pdf),
sections 6–8 and Annex A. It uses differential DC, directional AC prediction,
inverse quantization and the integer 8×8 transform. Tests use custom packets
with nonzero luma and chroma coefficients and compare every RGB sample
through ASF playback. Complete, unfragmented all-skip P pictures and
Advanced skipped frames reuse the preceding reference during indexed seeks.
High-rate AC coding uses ST 421 tables 219–232 for small quantizer indices.
Progressive P pictures support one or four motion vectors per macroblock, bilinear
half-pixel prediction, bicubic half- and quarter-pixel luma prediction,
integer displacements and picture-level 8×8, 8×4, 4×8 and 4×4 transforms.
Subblock filtering checks coded quadrants on each side of an edge. Two-dimensional bicubic
filtering rounds after each axis and clips after the horizontal pass.
Intra overlap smoothing preserves signed corner values until both edges
have been processed. Advanced profile supports conditional overlap maps.
In-loop deblocking processes horizontal boundaries before vertical ones.
Inter blocks sharing a motion vector and carrying no residual skip the filter.
The decoder retains the full padded reference for motion compensation.
Advanced profile sampling extends the coded edges instead of reading
macroblock padding. All four progressive motion ranges support signed
literal displacements, predictor pullback and explicit hybrid selection.
Intensity compensation remaps luma and chroma before motion interpolation.
It also applies when all macroblocks are skipped.
Four-vector blocks derive chroma motion from the middle two luma vectors
on each axis. Deblocking uses the nominal vector before FASTUVMC rounding.
In one-vector P pictures, intra macroblocks support differential DC, AC
prediction, overlap smoothing and deblocking beside inter blocks.
Four-vector macroblocks can mix intra and inter blocks. Chroma motion uses
only inter predictors and switches to intra when fewer than two remain.
Transform sizes can also be selected per macroblock or per coded inter block.
Advanced sequences with INTERLACE set accept progressive pictures (FCM=0),
including UVSAMP and skipped-picture syntax. Interlaced intra frames
(FCM=10) support raw or compressed field transform maps, interlaced scans,
field-aware deblocking and vertical overlap smoothing. B/B, BI/B and B/BI pairs
support direct B fields, including
raw and compressed FORWARDMB maps. Stationary B fields also support
forward, backward and interpolated macroblocks in the same field. The second
field uses the already reconstructed first field for forward prediction.
B fields accept residuals with all four transform sizes. The loop filter
checks every eight-pixel boundary and uses coded subblocks for internal
edges. Direct prediction extends the last visible line of each field.
Direct and explicit predictions can share a field. A direct block uses
the same field parity. Explicit blocks select the majority parity of
available inter neighbors and break ties in favor of the opposite field.
Two-reference P fields select the dominant or alternate reference per
macroblock and scale neighboring vectors for the signaled reference distance.
Tests cover all eight two-reference tables, both field positions and the
four distance ranges. B fields decode signed motion differences in all eight two-reference tables
and maintain independent forward and backward vector histories. The first
backward field uses the distinct scaling constants in ST 421 Table 115.
P fields accept intensity compensation on the top, bottom or both
reference fields. The decoder carries any adjustment to the previous
anchor across both fields while preserving the displayed picture.
Mixed P and B fields switch between one vector and four 8×8 luma
vectors. Chroma and direct prediction use the median of the vectors
with majority reference parity, favoring the current parity on ties.
A B macroblock fills the unused direction with one dominant predictor.
Direct B fields retain the top and bottom anchor vectors in quarter-sample
units and their reference parity. Each B macroblock scales the vector from
the corresponding anchor field by its temporal fraction. Tests cover I/P,
P/I and P/P anchors, both field orders and half- and quarter-sample motion.
Intra refresh in P and B fields supports all eight one-vector mode
tables, optional coded patterns, DC and AC prediction, field-local
coefficient scans and filtering. Intra blocks consume no FORWARDMB bit.
Separate I/I and BI/BI fields
(FCM=11) decode with independent predictors and quantizers before weaving
luma and chroma in field order. P/I and P/P pairs can predict from the
previous picture or from the first field in the current picture. Both field
orders support single-reference selection. I/P pairs support a second field referencing
the first with one motion vector per macroblock. All four single-reference
motion tables support signed differences, half- and quarter-pixel prediction
and FASTUVMC rounding after the field parity offset. P fields accept
coded residuals in all four transform sizes and all eight 1-MV and coded
block pattern tables. Filtering uses the coded subblock masks.
The parity offset uses bilinear or bicubic luma interpolation and bilinear
chroma interpolation, clamped at the visible field boundaries. Interlaced P frames with every macroblock skipped
support intensity compensation. Fully skipped interlaced B frames accept
forward, backward, interpolated or direct prediction with zero motion.
Interlaced frame P and B pictures also support one motion vector per
direction with optional field deblocking. Frame or field transform blocks
accept all eight coded block pattern tables. The tests include 8×8 residuals,
8×4, 4×8 and 4×4 split transforms, and direct B residuals. Tests exercise all four
IMVTAB and 2MVBP tables, signed fractional motion, direct scaling,
and parity-preserving vertical edge extension. ST 421 section 10.7.3.7
requires ignoring FASTUVMC on interlaced frames. The reference decoder
changes some chroma samples for interpolated B blocks with that flag set.
The regression compares against the reference with FASTUVMC clear and
requires both flag values to produce identical output in Bear Player.
Interlaced frame P and B macroblocks can switch between frame prediction
and independent top and bottom vectors. B blocks can change direction
between fields or interpolate both references. Direct prediction uses the
top anchor vector for frame motion and both anchor vectors for field motion.
Four-vector P macroblocks in interlaced frames support both frame and field
motion. Each vector predicts an 8×8 luma and two 4×4 chroma regions.
Direct B prediction uses the left column of the co-located macroblock.
Intra-coded macroblocks in interlaced P and B frames support field or
frame transforms, differential DC, AC prediction and skipped neighbors.
The motion predictor excludes intra neighbors. Inter blocks clear their
DC and AC predictor slots before the next intra block.
WMV3 Main and WVC1 Advanced profiles support progressive B and BI pictures.
ASF playback reorders coded anchors and keeps both available for direct,
forward, backward and interpolated prediction. Tests cover scaled motion,
nonzero vector differences, intra macroblocks, split residual transforms,
in-loop filtering, intensity compensation and reverse seeking. Intra blocks
in B pictures bypass overlap smoothing per ST 421 section 8.4.5.15.
Progressive P and B pictures and Advanced intra pictures accept edge,
bilevel and explicit macroblock quantizers. Predictor coefficients are
rescaled using ST 421 section 8.1.3.9. For DQUANT=2 the test compares
against the equivalent explicit four-edge profile because the reference
decoder produced identical output with and without the implicit edge change.
Combined variable quantization and deblocking still need validation.
Range reduction and scaled pictures
are unsupported. WVC1 requires a fixed sequence and entry point. The decoder removes
start code emulation prevention and reads all seven bitplane modes including
NORM6 and differential AC prediction. Slices, HRD, range mapping,
and changing headers remain unsupported.

## ASF audio

The first supported unencrypted audio stream in a finite, fixed-packet ASF file is indexed using 64-bit physical and logical offsets. A seekable reader reconstructs individual payloads on demand. The player accepts up to four million payload ranges and skips unrelated streams. It supports PCM, floating-point PCM, A-law, μ-law, MP2, MP3 and AC-3 with the same limits as the elementary decoders. Fragment offsets must be contiguous. Audio spreading across multiple packets and discontinuous timelines remain unsupported.

WMA Standard v1 and v2 support fixed-size mono and stereo blocks in ASF and WAV.
A 16-byte format header or an 18-byte header with zero extra bytes selects
fixed LSP windows with no reservoir. Partial extensions are rejected.
Both accept 8, 11.025, 12, 16, 22.05, 24, 32, 44.1 and 48 kHz.
WMA1 uses 1024 samples at 24 and 32 kHz, WMA2 uses 2048.
Noise substitution follows the version, rate and per-channel bit budget.
Both versions accept VLC and line spectral pair (LSP) exponents. The ten
LSP tables were estimated from synthetic packets using normalized spectral
envelopes. LSP output is approximate. Both versions accept streams from 8 kb/s
at all nine rates. Tests below the encoder's 24 kb/s minimum use synthetic
packets with explicit LSP indices and compare decoded samples against FFmpeg.
For WMA1 at 12, 24, 32 and 48 kHz the per-channel bit budget selects 50%, 60% or
75% of Nyquist at thresholds of 0.6 and 0.8 bits per sample. At 8 kHz
the cutoff is 50% through 0.625 bits per channel sample and 65% through
0.75, with substitution disabled above that. At 16 kHz the cutoff is 30%
through 0.5 bits per channel sample and 50% above that. At 22.05 kHz
the stereo-adjusted budget selects 60%, 70% or no substitution.
WMA2 chooses the noise cutoff at 12 kHz using the 11.025 kHz rule,
at 24 and 32 kHz using the 22.05 kHz rule, and at 48 kHz using the
44.1 kHz rule. The actual sample rate still controls the bit budget
and frequency grid. Tests include mono and stereo encoder output at
24 and 28 kb/s at every supported rate.
At 32, 44.1 and 48 kHz the decoder selects among three pairs of coefficient tables,
restores high-frequency bands using the transmitted differential gains
and tracks dither phase across seeks. Books 108 through 111 were measured
with isolated coefficients of opposite sign, and book 112 with pairs of
substituted bands. The tests include explicitly selected noise bands.
Both versions support a bit reservoir. The reader indexes the number of
frames and the bit offset in each packet, then joins the split frame to the
continuation in the next packet before applying overlap. The first frame
can be split across packets. Each packet must declare at least one frame
start. The index accepts a maximum of four million packets. For mono,
the split startup tests compare against FFmpeg on the repacked stream.
For stereo without a silent lead-in, FFmpeg loses frames on the repacked
stream. The tests compare against FFmpeg on the original encoder output
and require identical Bear Player PCM before and after repacking. WMA v1 stereo aligns each channel to a byte boundary.
WMA2 also accepts variable transforms from 128 to 2048 samples at
all nine rates with
flags 4–7, 12–15, 20–23 and 28–31. WMA2 option 13 (0x0D) is a
compatibility exception. With at least eight bytes of codec data the
decoder uses fixed VLC blocks. Six- and seven-byte extensions keep
variable windows. Tests compare extended profiles with the same
fixed-window encoder output at five rates. Adjacent window sizes
control the overlap ramps.

In both versions an escaped coefficient transmits a zero run using
the full frame width (9, 10 or 11 bits). Its destination still has to
fit the current block. Tests follow the escape with two coefficients
to check bit alignment. WMA2 is compared with independent output and
WMA1 with direct cosine sums at 128 through 1024 samples.
Short-block band boundaries were measured with synthetic stepped exponents.
Playback saves size and exponent history every 128 packets (up to 4096
checkpoints). A first seek can scan earlier packets without running their
inverse transforms. WMA1 accepts variable blocks with LSP or VLC exponents. Short-window noise substitution uses the current
window’s band boundaries and retains the noise sequence across seeks. Both versions sample short LSP envelopes on the full frame
frequency grid.

For WMA1 variable LSP or VLC streams, the player initially checks
up to 16 packets for a second layout observed with synthetic reference
decodes. If both layouts fit, or the alternate layout alone fits with
fewer than two active packets, the decoder doubles the prefix until
it resolves the ambiguity, reaches the end of the stream or hits
256 packets or 1 MiB, whichever comes first.
Both layouts reuse the buffered bytes. If a probe ends in silence,
playback or a seek can trigger another bounded read when it reaches the
untested packet. A lone active packet near the edge is reconsidered
with the following packets before rendering it. For reservoir packets,
the last packet supplies continuation bits and becomes the next starting
point. This preserves the startup limit even on long silent recordings.
The choice is fixed before the first active packet is rendered. Tests
include 514 silent frames followed by 32 ambiguous VLC frames, 255
silent frames before LSP audio and split reservoir packets with one
or two frames per packet. Short blocks omit the high-band flags.
Dither stops after the
low bands and a short noise tail. Higher positions retain the last
spectral values written there, including across full-to-short transitions.
The seek cache tracks these values and the dither phase. The compact
interpretation requires at least two active packets and zero padding
in every probed packet. The ordinary grid takes precedence when both
layouts still fit at the read limit. Nonzero padding or a single active packet with no other
activity in the following lookahead can prevent detection. Synthetic mono WAV and ASF samples cover 11.025, 12, 16,
24, 32 and 48 kHz, including seeks after packet 128. This heuristic
has not been validated with an original encoder.

Experimental WMA1 variable VLC defaults to the WMA1 single-bin grid
for each block size. Synthetic 128, 256, 512 and 1024 sample blocks match a direct
cosine sum. Full-size mono VLC payloads repacked with variable-window headers
match the original fixed-window PCM at nine rates from 8 to 48 kHz.
Two 132-packet fixtures reuse one stepped exponent envelope while changing
between 512- and 1024-sample windows. Their overlapping samples match a
direct cosine sum in both size orders before the final window drains.
Repacking the same 132 frames with each gain split across a packet
boundary produces identical PCM through the seek checkpoint at packet 128.
With flat exponents, 512- and 1024-point encoder coefficient payloads
repacked as short windows match independently decoded fixed transforms.
One-bit window indices at 28 kb/s per channel are checked at 22.05 kHz
with mono and right-channel-only stereo, including byte alignment after
an uncoded channel. These tests cover WAV and ASF playback and seeking.
At 32 and 48 kHz the short-window tests also compare stepped VLC envelopes
and alternating high-band replacement with independent fixed-window PCM at
half the rate. The control and test packets use different band counts but
place the exponent step and noise cutoff at the same transform bins.

A 44.1 kHz zero-delta sweep isolated a packet parsing difference with
FFmpeg 7.1.6. For 2048, 1024, 512, 256 and 128 samples under variable
headers, its first silent end-of-block marker followed 126, 101, 76, 51
and 26 zero deltas respectively. With fixed headers it followed 24 for
2048 samples. Moving the marker and six unit coefficients to the measured
positions in the reference packets gives matching PCM at all five sizes.
The alternative VLC layout uses four-bin widths in short windows until
the final band covers the remaining bins. A full window starts with
widths measured on the shortest enabled transform. Coincident edges
consume four bins. Tests vary the exponent step, sign, gain and window
size and reuse envelopes at all nine rates. These are synthetic inputs.
A stream of uniform windows can parse under both layouts even though
the resulting audio differs. The player keeps the ordinary frequency
grid in that case. Original encoder examples are still needed to
resolve ambiguous streams.

When WMA1 uses a bit reservoir, the probe joins the last frame in
each packet to its continuation in the next packet. The last packet
in the probe supplies only continuation bits. The repeated window
sizes must match the transition announced by the preceding packet.
This prevents a false match when a decoder reads padding as coefficients.
Tests split 16 compact LSP streams and nine alternate VLC streams at
varying bit offsets. The VLC tests also group two frames per packet.
All 34 variants check full playback and seeking in WAV and ASF
against the equivalent unsplit PCM.
Run `python3 tests/wma1_windows.py` after building the release `pcm` example
to compare both layouts against the local FFmpeg build. The diagnostic
prints the error for each layout and requires one match per window size.
The reader reconstructs overlap from one preceding packet, discards two
startup blocks and drains the final window at EOF.

WMA Lossless (experimental) accepts literal blocks and a subset of
predictive blocks in WAV and ASF, tag 0x0163, options 0x40, 0x42, 0x44
or 0x46 plus an optional subdivision field in bits 3–5. Values one
through four allow frames divided into two, four, eight or sixteen
minimum units of at least 128 samples. Each block can span any positive
number of remaining units. The last single unit has implicit length.
Channels can use shared or independent boundaries. Explicit masks select
a nonempty group among the channels at the earliest unfinished position.
Channels that rejoin at the same position and length share one payload.
The decoder reads every coded plane for prediction and mixes only the
channels assigned to that interval. Tests cover both stereo orders,
mid-frame joins and unequal groups for three to eight channels.
Reset, continuation and literal blocks can occur in the same frame.
Literal channel planes contain 16- or 24-bit signed samples,
optionally with a common number of trailing zero bits omitted.
Length-prefixed streams share the WMA Professional packet index and
continuation handling. Windows profile 0x01a1 instead supplies a DRC
byte and no frame lengths. The reader joins the continuation bits from
successive packets until it has all frames beginning in the first
packet, with a 1 MiB bound per group. It decodes the group to locate
each trailer, retaining frame positions and reset and trim information.
Opening a large file of this profile therefore costs a full decode pass.
Playback reloads groups on demand. DRC metadata is consumed without
gain adjustment. LPC remains unsupported. The first frame has no priming delay. Optional frame positions
can span packet boundaries. The second position is a tail count. A sparse
index accumulates the removed samples so duration and random seeks follow
the playable timeline. A partially trimmed frame still updates all predictor
history. A fully discarded frame advances neither the history nor the clock.
The reader rejects tail counts larger than the frame.
Each active predictive plane may carry an optional field with a width
of floor(log₂(block length)) (nine bits at 512 samples).
Varying this field did not change the reference PCM in synthetic tests.

Predictive sequences begin with a reset and use one to eight adaptive filters per
channel (8 to 256 taps in multiples of eight) with independent channels
or joint stereo. The channel header lists all filter lengths followed
by their individual shifts. The decoder reverses the filter cascade,
maintaining independent weights and history for each stage. A reset can
supply initial weights for a prefix of each stage. The decoder aligns
the transmitted values to each stage’s shift and interprets the low
16 bits as signed. It rejects counts that exceed the filter order. It reads an initial magnitude and signed
sample, then decodes signed Rice residuals with an escape for large
quotients. All eight decay settings update an integer running estimate
of the folded residual. Previous sample and residual signs control the
filter updates. After prediction the decoder restores the common factor
(1 through 256) and any omitted low bits. Continuation frames retain
the residual estimate, filter weights and unscaled sample history. New history
adapts at half the reset rate. Windows profile 0x01a1 rescales the whole active delay
line. In the prefixed profiles older entries in a partially filled delay
line retain the reset rate until replaced. Filter history saturates to the
source precision. Each following stage receives the full difference. Seeking replays from the nearest
indexed reset or cached predictor state. Up to 256 checkpoints spaced
128 frames apart supplement the most recent playback position. A first
seek into a long chain can require decoding from its beginning.
Inactive and literal planes leave existing predictor state intact.
A channel silent at reset can become active on a continuation. It starts
with empty history and a Rice estimate of zero. Its first sample is
a residual, with no separate initial sample field.
Joint stereo adds a bit to the signed initial sample and predictor range
for each plane. The decoder subtracts half the right-minus-left difference
(rounded down) from the midpoint to recover the left sample, then adds
the difference to recover the right. Scaling follows stereo reconstruction.
An optional adaptive filter uses two to 32 prior sample times for one to
eight channels. It reconstructs each sample in channel order before undoing joint
stereo. Each predictor can use earlier channels at the same sample time. An inactive
plane contributes zeros to the shared history without adapting its weights.
This filter can also carry its own initial weights in channel order,
with all previous sample times followed by the coefficients for earlier
channels at the current sample time. Tests include a six-channel stream
with 87 explicit starting weights.
A fixed predictor can follow stereo reconstruction, alone or in combination
with the adaptive filter. Its one to 16 coefficients use a shared shift
of zero to 15 bits. The fixed filter interprets the incremented coefficient
as a signed 16-bit word, so the maximum code at shift 15 gives −32768.
It keeps the low 32 bits of the dot product before the signed shift.
Tests include one- and two-tap filters with positive and negative
24-bit impulses, resets and continuation frames. A single unit coefficient with no shift integrates
first differences. A step between two valid PCM samples can require
an extra bit in the difference. Intermediate values retain signed 32-bit
precision through the adaptive stages and stereo reconstruction. The
decoder checks the output bit depth after the fixed filter and scaling.
Tests switch between positive and negative 75% amplitude on reset and
continuation frames at both bit depths, with and without the interleaved
filter. Both filters preserve history across reads and seeks.
Tests compare three through eight channels with a separate downmix of
reference PCM. This includes inactive planes, resets, both sample depths
and LFE contributions to prediction before the stereo downmix.
In both adaptive filters the field giving the seed precision uses the bit
length of the filter shift. A zero shift implies two bits per seed and
omits the precision field. For shifts 1, 2–3, 4–7 and 8–15 the field
occupies one, two, three and four bits respectively. Add two to its
value to get the number of bits per seed. Generated streams check all
16 shifts for both filters, including continuation frames and seeks.

Both adaptive filters wrap the dot product, including the rounding bias,
at 32 bits. Each prediction uses the previous signed 16-bit weights.
Weight updates wrap at 16 bits, including when a unit residual pushes
an extreme seed past either endpoint. Tests use 24-bit impulses with
16-bit cross-channel seeds and 17-bit stage seeds.

Arithmetic-coded residuals remain unsupported. The arithmetic flag is
checked before reading any Rice data. [US7328150B2](https://patents.google.com/patent/US7328150B2/en)
describes a quotient probability table and uniform remainders. The
exact table, interval initialization and bitstream termination still
need independent verification. FFmpeg 7.1.6 rejects arithmetic mode.
The decoder rejects reconstructed samples outside the signed output range.

Tests check literal samples against known inputs and predictive frames
against independent PCM, including both bit depths, silent channels,
escaped residuals and indexed seeks. Three to eight channels use the
WMA Professional stereo downmix. The predictive fixtures end on a packet
boundary because the reference decoder interpreted trailing padding as
another frame.

For Windows profile validation, see the [bitstream measurements](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/docs/notes/wma-lossless-bitstream.md)
and [original encoder test signals](https://github.com/ColeSpringer/WaxFlow/tree/689f5a78b526cf996a783dae16ff93848e9cf969/codec/wmalossless/testdata/corpus).
Build release examples pcm and seek, then run
`python tests/wma_corpus.py --lossless /path/to/codec/wmalossless/testdata/corpus`.
The test requires exact stereo output for five 16/24-bit files and
checks the 5.1 downmix within 0.000002. It also checks sample counts
and indexed seeks. A generated literal regression varies packet size
to cover full continuation packets and multiple starts per packet.

WMA Professional (experimental) accepts tag 0x0162 in WAV and ASF with
8- to 32-bit audio with one to eight channels, 18 bytes of codec data and base options 0x40, 0x42, 0x44 or 0x46.
The reader accepts the standard tag and the WAVEFORMATEXTENSIBLE subtype.
Both WMA Professional and Lossless accept integer sample rates from
8,000 through 192,000 Hz. The default frame length changes at these cutoffs.

| Sample rate in Hz | Samples per frame |
| --- | ---: |
| 8,000–16,000 | 512 |
| 16,001–22,050 | 1,024 |
| 22,051–48,000 | 2,048 |
| 48,001–96,000 | 4,096 |
| 96,001–192,000 | 8,192 |

Options 0x42, 0x44 and 0x46 request double, half and quarter length
respectively. Double length above 96 kHz exceeds the supported maximum of
8,192 samples. WMA Professional tests cover 76 combinations at 36 distinct
rates, including both sides of each cutoff and 128-sample frames.
The same length controls overlap, indexed
seeking and ASF startup compensation. It decodes length-prefixed frames in each
packet, including silence, extended signed quantizers, four scale
steps, vector groups and run/level coding. The first frame primes the overlap.
Subsequent frames can specify leading and trailing sample counts to omit.
The index accounts for both counts, even when a header spans packets.
All transforms still contribute to the overlap, including those in a
fully trimmed frame. Tests compare mono and stereo WAV and ASF output
and seeks with the reference waveform.
The extended header supplies the valid bit count, even when the nominal
WAV depth is 16. Measured pulse levels give a base gain in dB of
floor(90 × valid bits / 16), normalized by 2 to the power of (valid bits − 1).
Quantizer endpoints −32 and +31 introduce five-bit increments in the
same direction. A value of 31 continues the chain. Bear Player rejects
absolute quantizers above 255 to bound synthesis gain. Tests compare
each overlapping block separately, including quiet frames and mixed
nominal and valid depths at 44.1 and 48 kHz.
The index stores up to four million frame locations. Packets can hold
multiple frames. A frame may span multiple packets and its length prefix
may straddle a boundary. Intermediate packets must use their full payload
for the continuation. When a continuation ends, the rest of that packet
can hold another frame or zero padding. If fewer than a full length
field of zeros remain, the next packet's continuation count distinguishes
padding from a split length. A zero length followed by nonzero data
is rejected. Tests compare 150 frames with zero, three, six, nine and
216 padding bits against both aligned packets and reference PCM.
The index keeps one entry per frame, and the reader
joins only the indicated bits, bounded by the frame length. Tests repack
identical frames into three and four packets and compare WAV and ASF
playback and seeking. Reference PCM comes from the same frames repacked
with a larger stride because the local reference decoder reports bit
errors on the small packets. Seeking reads one predecessor and up to 16 output
frames, capped at 65,536 samples per channel.

The two coefficient tables (books 123 and 124) contain 270 and 242
run/level pairs measured with isolated synthetic pulses of both signs.
The test suite checks every pair against independent PCM. Each table
also contains an end marker and an escape for 8-, 16- or 24-bit magnitudes.
Escapes support zero runs, two-bit short runs and long runs sized to the
transform. Truncated fields and reserved run prefixes are rejected.
Book 125 stores all 121 scale differences from −60 to +60 with a bias
of 60. Pulse levels on either side of a band boundary identify each
difference. The regression compares the resulting waveform for all codes.
Stepped spectra locate the 17 to 28 scale bands at each size and rate.
The top three boundaries measure 20,675, 28,575 and 41,375 Hz to the
nearest integer. For each boundary the tests use a pair of sample rates
where changing the frequency by one hertz in either direction moves
the rounded edge by four bins. Each test compares the complete waveform
against reference PCM.
The regression streams exercise both tables, scaling, overlap, silence
and seeking against independent PCM. Stereo supports independent channels,
full-band sum/difference and a per-band coupling mask. Both transmitted
scale envelopes apply after the channel transform, including when only
one channel has coded coefficients. Comparisons at six rates vary the
mask, signed vector groups, gain offsets, channel activity and silence
across seek windows.

For three to eight speakers the decoder reads groups from the remaining
channels. It supports independent channels, coupled pairs, fixed matrices
for groups of three to six, and transmitted rotations for groups of three
to eight. Each matrix may apply to a subset of bands. The stereo output
routes left and right directly, mixes center and back center to both
sides at 1/√2, mixes side and rear speakers to the corresponding side
at 1/√2 and omits LFE. Multichannel input requires a speaker mask.
Tests compare this mix with independently decoded channels in WAV and ASF.
For two-channel groups, mode 11 uses the generic unitary transform
described in [US7299190B2, Fig. 25](https://patents.google.com/patent/US7299190B2/en).
It uses the larger groups' six-bit angle syntax, two column signs and
a band mask. Inactive bands pass through unchanged. This interpretation
is experimental. The local reference decoder rejects this mode, so the
test rotates independently decoded PCM for constant matrices and uses
single-band signals to check mask selection. A second test embeds all
256 combinations of angle and signs in a three-channel matrix with a
silent center and compares both output channels across changing masks.
The same stereo frames are repacked across two or three packets each.
WAV and ASF playback and seeking must match the aligned stream exactly.
Windows encoder validation uses the [WaxFlow test signals](https://github.com/ColeSpringer/WaxFlow/tree/689f5a78b526cf996a783dae16ff93848e9cf969/codec/wmapro/testdata/corpus)
and [published packet measurements](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/docs/notes/wma-pro-bitstream.md).
Build the release examples pcm and seek, then run
`python tests/wma_corpus.py /path/to/codec/wmapro/testdata/corpus`.
Seven original ASF files cover stereo, 5.1 and 7.1 at 44.1–96 kHz.
The test checks sample counts, peak error after stereo mixing and seeks.
For all eight files the test also repacks compressed Windows frames into
smaller WAV packets so at least one frame spans three packets in
each file. Only length prefixes, link bits and packet headers change.
Decoded PCM must match the original ASF exactly, including after seeks.
For the low-rate file this comparison covers the base layer alone.
The new boundaries are synthetic. Native three-packet streams and
custom stereo matrices still need Windows encoder validation.
FFmpeg reports a frame-size warning on the long 5.1 case. Both decoders
return all 16,384 frames listed in the [signal inventory](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/docs/notes/wma-pro-oracle-corpus.md).
The eighth file uses 32 kHz stereo at 32 kb/s. Bear Player accepts its
0x20c6 extension word and reads the variable payload lengths before
decoding the base spectrum. The test checks 49,152 stereo sample frames
and seeks against FFmpeg. Both paths omit the extension, so this check
only verifies the base audio. High-frequency and channel reconstruction
are missing. The file may sound noticeably different from Windows
playback even at lower frequencies. Tracing reports `pro-base-only`.
The generated stereo test inserts side data of seven different length
encodings and requires identical base PCM in WAV and ASF.

[US8255229B2, section IV](https://patents.google.com/patent/US8255229B2/en)
describes a base layer and optional reconstruction tools. The example
syntax has multiple versions. The mapping of all reconstruction parameters
and codebooks to this profile needs independent validation.

Custom stereo rotations and frames spanning three or more packets remain
unverified against Windows output.

Packet sync and splice indicators are accepted. Option 0x80 adds a
per-frame dynamic range byte which is consumed without adjusting gain.
The final continuation can declare the entire packet size, including
unused fill. A saturated length can extend into the assembled continuation.
If the frame reaches its nominal length inside a full continuation,
the index can keep assembling complete packets up to a final fill
marker. The assembly buffer is limited to 1 MiB. A missing marker, a
gap in the continuations or a whole unused packet causes rejection.
The bit reader excludes alignment bits in the last byte.
Tests cover a mono frame spanning one to four packets in WAV and ASF.
The long 5.1 Windows signal has a 50,294-bit final frame in two packets.
Repacking it into 4,096-, 2,048-, 1,024- and 560-byte packets makes
that frame span 3, 4, 7 and 12 packets respectively. Each version
must match the original PCM and pass indexed seeks.

When scaling between subframes, the midpoint uses the first and last
included frequency bins.

Bits 3–5 of the encode options select up to 2, 4, 8 or 16 subframes.
The decoder accepts shared and independent channel layouts, including unequal
transform lengths down to 128 samples. Adjacent transforms overlap on
the shorter window, even across packet boundaries. Reused envelopes
map each new band midpoint to the original scale grid. The gain and the
run width for escaped coefficients follow the current subframe.
Tests compare 8-, 16- and 24-bit escapes in 128-, 256-, 512- and
1024-sample subframes against reference PCM.
Tests include 128–2048 sample transitions, mixed layouts, silent leading
blocks, stereo coupling, six-channel input and random seeks. Channels with the same
start and length share a block header. Each channel retains its own scale
history and overlap tail until the windowed samples are mixed. Tests vary
the mask order, exchange short and long windows between stereo channels
and combine a coupled front pair with an independently tiled center.
Another test rejoins unequal channel layouts at the midpoint of a frame
and alternates one and two coupled blocks after the join.

Book 129 updates individual scale bands in later subframes. It contains
118 run and magnitude pairs, an end marker and an escape carrying an
eight-bit magnitude and a five-bit run. Each change has a sign and uses
the channel's original step size. Reaching the final band ends the list
without a marker. A change commits the mapped grid for subsequent reuse.
Gain normalization uses the peak of the current grid because resizing
can discard a peak. Tests cover both signs of every pair, explicit runs,
multiple changes, truncation and changes between different block sizes.

The vector decoder reads groups of four coefficients. Book 126 contains
126 groups and a prefix that switches to two pairs. Book 127 contains
136 pairs and a prefix for two individual magnitudes. Book 128 covers
magnitudes 0 through 99 and an extension using 8, 16 or 24 bits. Sign
bits follow the entire group and occur only for nonzero coefficients.
An explicit group count can precede the run/level tail. In adaptive mode
a run longer than the transform size divided by 256 triggers the switch
after the current group. Tests vary the position of that transition at
each of the five transform sizes.

The two run/level tables in books 89 and 90 were measured with synthetic
packets. Each candidate prefix was tested with opposite signs and an end
marker. The position and magnitude of the isolated transform coefficient
identify the symbol. Regression tests compare complete waveforms and random
seeks using generated tones and noise.

## VP8

The Rust decoder reads the frame header, segmentation map, range-coded mode and coefficient partitions, split motion vectors, reference updates, inverse Walsh and cosine transforms, subpixel predictions and loop filters. It accepts 8-bit 4:2:0 pictures of constant dimensions. The IVF and Matroska indexes group hidden references with the next visible picture. Seek restarts at the previous VP8 keyframe. Separate frame scaling hints are ignored. Tests compare RGB converted from independently decoded YUV against the player and seek between keyframes with and without Vorbis audio.

## VP9

The decoder handles profiles 0–3 with 8, 10 and 12 bits per sample. It supports 4:2:0, 4:2:2, 4:4:4 and planar RGB. Features include keyframes and inter frames, single and compound motion compensation, sub-8×8 blocks, interpolation, tiles, 4–32 pixel transforms, lossless coding and in-loop deblocking. IVF and Matroska handle hidden references and indexed superframes. It requires a constant coded size. It supports frame-parallel and backward-adaptive probability updates and error-resilient context reset. Segment maps support temporal prediction, per-segment quantizer and filter adjustments, forced references and skip. Scaled references and 4:4:0 sampling are unsupported. The output surface is 8-bit RGB. Prediction, reconstruction and deblocking retain the coded precision.

### Opus

The native decoder supports SILK (TOC configurations 0–11), hybrid (12–15) and CELT (16–31)
with channel mapping families 0 and 1. It decodes narrowband, medium-band and
wideband speech with 10, 20, 40 or 60 ms frames. Ogg and unlaced WebM
use indexed packets, pre-skip, header gain and end trimming. Seeking
decodes up to a packet boundary before a 240 ms warm-up interval.
The floating-point synthesis and windowed sinc interpolation can differ
from other decoders. Tests compare sample counts and channel waveforms.

CELT supports 2.5, 5, 10 and 20 ms frames. It decodes band energy,
pulse vectors, stereo coupling and time-frequency changes, then applies
the inverse MDCT, overlap-add, pitch filter and de-emphasis. The regression
suite checks final entropy ranges on synthetic vectors. Spectral folding
is approximate and transient anti-collapse noise injection is pending.
The decoder reads the anti-collapse flag to preserve bit alignment.

Hybrid frames share a range decoder between wideband SILK and the upper
CELT bands. Mode changes use redundant CELT audio when available. Without
redundancy, switching modes may produce an audible discontinuity.

Family 1 accepts up to eight coded channels. Each stream maintains its own
decoder state. The player checks packet durations across streams and applies
the RFC 7845 stereo downmix before gain and clipping.

Other mapping families, chained Ogg,
packet loss concealment and recovery from missing frames remain unsupported.
References include [RFC 6716](https://www.rfc-editor.org/rfc/rfc6716.html)
and [RFC 7845](https://www.rfc-editor.org/rfc/rfc7845.html).

### HEVC

The native H.265 decoder handles 4:2:0 I, P and B pictures, including Main 10
samples, CABAC, planar/DC/angular prediction, inverse transforms, adaptive
quantization, spatial and temporal motion candidates, fractional-sample
interpolation, weighted prediction, wavefront rows, deblocking and sample adaptive offsets.
Indexed input supports Annex B, MP4 (hvc1/hev1) and Matroska. Use independent
slices and flat, default or custom scaling lists. Tile layouts support uniform
spacing and explicit dimensions. The tiled regression uses two independent
slices, one per column. Use closed GOPs for reliable random access. The B-slice significance contexts follow
[ITU-T H.265 (01/2026)](https://www.itu.int/rec/T-REC-H.265-202601-I/en),
Table 9-29. Regression coverage includes rectangular and asymmetric
partitions with 4×4 residuals in B pictures. Dependent slice segments, long-term references, PCM and
range extensions remain unsupported. The RGB display reduces decoded
samples to eight bits per channel. The tests compare reconstructed pixels
against independent 8-bit and 10-bit decodes and seek through each container.

## AV1 development

The library parses low-overhead OBUs from bounded samples and decodes tile symbols with adaptive Q15 cumulative distributions. The test uses a lossless 64×64 mid-gray tile encoded by libaom, checks its unsplit partition, skip flag, luma and chroma prediction modes and 384 all-zero transform flags, and verifies the trailing bits. IVF, WebM, Matroska, MP4 and fragmented MP4 playback accepts self-contained 8-, 10- and 12-bit 4:2:0 lossless key frames with a sequence header per sample, one or more tiles, 64×64 or 128×128 superblocks and odd or even visible dimensions. The player crops reconstructed planes independently and keeps the last chroma row and column. The decoder handles square, rectangular and asymmetric partitions, DC, smooth, Paeth, directional and filtered intra prediction, and chroma from luma. It reconstructs palette indices, signed coefficient levels and 4×4 inverse Walsh-Hadamard residuals. The regression suite compares independently decoded pixels for solid colors and palette data and checks indexed seeking. Additional tests encode moving patterns and deterministic random samples, then compare decoded pixels with the raw source and verify seeking. Both combined frame OBUs and a frame header followed by ordered tile groups are supported. Single-tile lossless inter frames support translational motion, one reference per block and 4×4 residuals. Blocks in the same picture may select different references. A regression changes scattered luma and chroma samples over four frames. The decoder validates partition and reference choices and carries the adapted symbol probabilities between pictures. Seeking in IVF restarts at a sequence header. Tests alternate two groups of five frames with different colors and compare forward playback and backward seeks in IVF, MP4 and WebM. Lossless screen content supports intra block copy with tile-local displacement prediction, chroma interpolation and source availability checks. The tests include a 384×64 repeated strip pattern and invalid source locations. Film grain synthesis follows section 7.18.3 for the supported 4:2:0 pictures. It filters and overlaps deterministic noise stripes after cropping, leaving stored prediction references untouched. A five-frame test checks changing grain seeds, inheritance of key-frame probabilities, playback and seeking. The decoder reads global motion parameters, predicts translations from nearby blocks and past reference fields, and applies fixed subpixel filters with replicated edges. Scrolling-bar regressions check motion, seeking and intra-coded blocks within inter pictures. Key and inter pictures share the intra prediction and reconstruction routines. Local warp estimation fits an affine transform to neighboring motion samples. A diagonal pan over noise exercises local warp prediction and reference fallback. The player supports independent horizontal and vertical interpolation filters, overlapped motion compensation and intra/inter blends using wedge or directional masks. Opposing translations with blended edges are compared with original samples. Motion support is partial. The lossless path still requires single-reference prediction. The quantized path includes compound prediction as described below.

The quantized key-frame path accepts 4×4 through 128×128 blocks with aspect ratios up to 4:1, DC, directional, smooth and Paeth prediction, filtered luma and chroma-from-luma prediction, palette maps and optional single-tile deblocking and directional enhancement (CDEF). It decodes DC and AC coefficients, including magnitude extensions, end-of-block positions and adaptive neighbor contexts. It applies separable integer inverse DCTs of length 4, 8, 16, 32 or 64 and 4-, 8- or 16-point asymmetric sine transforms, identity transforms and single-axis DCTs at 8, 10 and 12 bits. The fixed regression vectors cover the three depths, including rectangular blocks at the right edge, two-dimensional gradients, split 8×8 luma transforms, filtered diagonal predictors, independent chroma changes, test patterns and Mandelbrot renders. Four-pixel blocks share chroma prediction across the corresponding 8×8 luma region. The decoder supports signed frame-header DC offsets for luma and shared or independent DC and AC offsets for chroma. Quantizer changes at superblock boundaries carry forward within the tile. Reference and mode deblocking adjustments are inherited from the primary reference and updated selectively. Superblocks support a shared loop-filter adjustment or four independent adjustments for the two luma directions and two chroma planes. The decoder rejects quantization matrices, segmentation and unsupported transforms. CDEF strength selection is per 64×64 region. Quantized key frames pass adaptive probability tables to subsequent single-tile inter pictures. The inter path handles mixed intra and single-reference prediction, recursive transform partitions, quantized residuals, flipped transforms and per-reference deblocking. Fixed four-frame gradients and a 12-frame moving test pattern exercise playback and seeking. A temporal unit may include up to 32 hidden single-reference inter pictures before the displayed picture. A show-existing-frame header can display a showable stored inter picture. The motion field accepts future references. Quantized skip mode predicts two moving references from spatial and temporal candidates. It preserves extra precision through subpixel interpolation and averaging. Global compound prediction evaluates both affine models at the current block and retains fractional precision through blending. Explicit compound blocks can select past and future references, predict or code motion for each, and combine them with equal, distance or difference-based weights. Wedge masks use the same index tables as inter/intra prediction. Motion candidates are clamped before applying coded differences and saving vectors for future pictures. Single-tile restoration supports Wiener and self-guided filtering in stripes, including access to deblocked pixels across stripe boundaries. Restoration is limited to single-tile pictures. Multi-tile inter pictures, super-resolution, monochrome and 4:2:2 or 4:4:4 input remain unsupported. See [AV1 sections 5.3, 7.12–7.15 and 8.2](https://aomediacodec.github.io/av1-spec/).

### WMA Voice speech and comfort noise

The experimental tag 0x000a reader accepts mono ten- and sixteen-pole
comfort noise, fixed and adaptive pulse frames in WAV and ASF with either spectral
offset. It checks the entire stream before playback. Embedded music remains unsupported.
Windows metadata in the upper bits of the format word is accepted. The
decoder still rejects reserved denoise strengths 12–15.

The [Voice measurements](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/docs/notes/wma-voice-bitstream.md)
describe the frame counter, noise offset and format fields. To check
[seven Windows test signals](https://github.com/ColeSpringer/WaxFlow/tree/689f5a78b526cf996a783dae16ff93848e9cf969/codec/wmavoice/testdata/corpus)
from 8 to 22.05 kHz, build release examples pcm and seek and run
`python tests/voice_corpus.py /path/to/codec/wmavoice/testdata/corpus`.
The test repacks each encoded superframe into a separate short WAV
packet because the [large packet tail issue](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/docs/notes/wma-voice-oracle-corpus.md)
affects the reference decoder. It requires identical player output from
the original ASF and repacked WAV, verifies the original frame counts,
and checks seeks and reference waveforms with and without enhancement.
Across these seven files, peak absolute error without enhancement is
below 0.000011. With enhancement, relative RMS error stays below
0.015% and peak absolute error below 0.00063. These measurements cover speech and silence only.

Frame codes can occupy any of the 22 slots in the eight prefix groups.
The seventh escape pair terminates a fourteen-bit code. Unassigned
slots and duplicate assignments beyond a group's capacity are rejected.
With the postfilter switched off, valid preset and loop hints do not
change synthesis.

The postfilter runs twice per 160-sample frame. The first half uses the
midpoint spectral parameters and the second uses the end of the frame.
The ordinary synthesis filter continues to interpolate at each block
centre. Enhancement operates on its output, leaving the excitation
used for future predictions unchanged.

The decoder whitens the signal with the half-frame LPC coefficients.
For adaptive speech it searches for a positive correlation within three
samples of the first block lag, bounded by the sample rate's pitch range.
For asymmetric modes the lag is interpolated at the first block centre.
After blending in up to 37.5% of the delayed signal, it reconstructs
speech with a separate LPC history.

The Wiener filter derives a logarithmic power envelope from the tilted
LPC polynomial on a 128-point Fourier grid. The selected strength maps
the envelope to magnitudes. A type-I cosine transform followed by a
type-I sine transform supplies phase. Section 10.5 of the Voice
measurements above describes two reference-specific details. The
decoder uses the real part of bin 32 at the packed endpoint and computes
the auxiliary phase from the odd extension explicitly. Both choices
match the measured reference convention. Their precise equivalence
to Microsoft playback remains unverified.

The inverse transform supplies 47 taps. Direct convolution includes the
transform normalization and carries the tail into the next half-frame.
Comfort noise absorbs the previous tail without adding a new one.
Gain starts at zero and moves 1% per sample toward the ratio of input
and filtered absolute sample sums. DC settings 9–15 enable the final
two-pole high-pass filter. Seeking restores both synthesis histories,
the whitening and pitch histories, gain, overlap and high-pass state.

Synthetic regressions compare 24 fixed speech settings, 36 mixed
adaptive speech cases and 60 windowed speech cases. The tests cover
sustained pitch, abrupt changes, both spectral orders and sample-exact
seeks across transitions. Numerical differences remain possible at
quantization and pitch-selection boundaries.

Packets can select independent or shared spectral parameters. Shared
coding uses 48 or 60 bits for the three frames. The first two interpolate
between the preceding filter and the raw third-frame anchor, then add
residual corrections. The decoder enforces minimum spectral gaps after
interpolation. A packet boundary inside a superframe preserves its
original mode even when the following packet switches modes.

Type 1 uses two 80-sample blocks. Each selects an excitation window from
256 positions and one of 64 gain levels. The filter interpolates at one
quarter and three quarters of the distance between the two spectral
vectors. Synthetic regression streams vary both indices on each block,
change spectral settings on every frame and include transitions between
noise and speech. Comparisons clip reference samples to the player's
output range. The mixed test checks the end of each speech run after
the independently generated noise has decayed.

Type 2 selects one of 94 window offsets. Extended offsets take two
bits from the first pulse field. Pitches above 32 samples in both
blocks select three pulse tracks, otherwise the decoder uses four.
A block outside the window uses a pulse pair. When both blocks have
windows, the first extra pulse determines the search origin for the
second. Synthetic tests cycle through every offset with steady,
varying, low and high pitch and transitions to type 1. They compare
PCM with an independent decoder and check WAV and ASF seeking at
five sample rates. Additional tests enable enhancement at 8, 16 and
22.05 kHz. The tests compare enhanced PCM against FFmpeg after
clipping to the player's output range.

Types 3–7 specify one pitch per frame. Two or four blocks combine
signed pulses with a delayed signal using an asymmetric 17-tap filter.
Small changes interpolate pitch in eighth-sample increments. Larger
changes start at the new pitch. When switching from a Hamming frame,
the preceding block's integer lag supplies the starting pitch.

Types 8–16 support two, four and eight blocks per frame with zero,
two or five double pulses. Each block combines signed pulses with
delayed excitation. Quarter-sample interpolation uses a 16-tap filter.
The decoder retains six 20-sample gain intervals and 424 excitation
samples at seek checkpoints. The optional tests/voice_adaptive_calibration.py
reconstructs the gain and phase tables from synthetic pulse measurements.
Randomized tests exercise all fourteen adaptive pulse modes at 8 and 16 kHz, plus
transitions between adaptive and fixed speech at 8, 11.025, 12, 16 and
22.05 kHz. These comparisons use synthetic inputs only.

The index stores three packed spectral and excitation records per superframe, trimmed
sample counts and offsets, up to four million superframes and 16 million adaptive blocks. A first seek
runs synthesis from the nearest available checkpoint, which can take time
on a long recording. Each 64-superframe checkpoint preserves the frame
counter and both filter histories. Split packets and partial final
durations retain the same synthesis history as contiguous frames.

Type 0 uses a 160-sample excitation window selected from 840 overlapping
positions. The counter starts at zero, advances once per coded 160-sample
frame, including speech and trimmed frames, and wraps after 65,535
frames. A division based on the counter modulo nine selects a position
after truncation to 16 bits. Tests compare both enhanced and unenhanced waveforms
sample by sample and check wraparound after consecutive speech frames.

The optional NumPy and SciPy script in tests/voice_calibration.py
estimates spectral tables, gains and excitation coefficients from
synthetic inputs to an independent FFmpeg process. Run
`python tests/voice_calibration.py --comfort-only` to regenerate just
the 999 noise coefficients. The script inverts a stationary LPC filter
and identifies adjacent windows by six matching coefficients. It
requires all 840 positions and checks the fit across all 160 samples
of every window. Run `python tests/voice_calibration.py --check` with
`OPENBLAS_NUM_THREADS=1` to compare all eight generated arrays with
src/wmavoice_tables.rs. Add `--comfort-only` for the shorter noise check.
The calibration reduces the least-squares system in chunks of 32,768
rows using QR factorization. This bounds the matrix workspace while
retaining all observations. The check tolerates last-digit differences
between numerical libraries.

With enhancement enabled, the noise regression checks that the lowest
and highest speech presets produce identical samples in each decoder
and that enabling the high-pass stage changes the samples in both.
The noise regression compares level, frame-to-frame RMS variation and
autocorrelation at ten delays between 1 and 119 samples. In a separate
40-stream synthetic comparison, the mean of the largest absolute
autocorrelation errors per stream fell from 0.053 to 0.016. This
comparison used 400 superframes per stream and both spectral offsets
at 8 and 16 kHz. The Windows checks above also cover mixed input.

The companion tests/voice_residual_calibration.py estimates
both interpolation banks and the shared residual corrections. It
reproduces src/wmavoice_residual.rs. The fit is approximate. Among 500
held-out groups per configuration the 95th percentile of the maximum
angle error stayed below 0.000002 radians, with a worst case of 0.011
radians. Eight separate synthetic audio comparisons cover both orders,
interpolation banks and spectral offsets. Neither the calibration tools nor reference samples are
needed for playback. The regression compares RMS and autocorrelation
against the independent decoder and compares seeks against the player's
own full decode.
