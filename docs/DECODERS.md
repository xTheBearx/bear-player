# Decoder scope and verification

See the [playback table](#playback) for supported file types and the [user guide](../README.md#playback) for opening media. The software decoders are written in Rust. Playback does not require FFmpeg, libVLC or a system codec pack. SDL handles presentation and audio output.

## Audio

- MPEG-1/2/2.5 Layer III uses side information, a bit reservoir, Huffman pairs and count1 groups, scalefactors, requantization, mid/side reconstruction, alias reduction, short and long IMDCT windows, overlap and polyphase synthesis. The low sampling frequency path reads one 576-sample granule per frame with separate scalefactor partitions at 8, 11.025, 12, 16, 22.05 and 24 kHz. No free format, intensity stereo, gapless tag trimming or CRC verification. Encoder padding and the Xing frame can be audible as silence at track boundaries.
- AAC-LC supports one mono or stereo element per packet, 1024/128 spectral lines, grouped short windows, scalefactors, spectral Huffman coding, pulse data, noise substitution, intensity and mid/side stereo, temporal noise shaping, sine/KBD windows and overlap. No 960-sample transforms, program configuration elements or multiple raw blocks per ADTS frame. Synthesized noise is deterministic per packet and can differ from other decoders. Files using unsupported extensions are outside the tested profile.
- HE-AAC v1 doubles the AAC-LC core rate and outputs 2048 samples per channel. The SBR path reconstructs upper bands using complex QMF analysis and synthesis, envelope and noise data, inverse filtering, harmonics and stereo coupling. Band limiting, gain smoothing, transient handling and a fixed complex noise sequence improve high-frequency reconstruction. Limiter grouping remains approximate. Single-rate SBR is unsupported.
- HE-AAC v2 supports parametric stereo with a mono core. The decoder reads IID and ICC deltas, splits low QMF bands, decorrelates with fractional delays and all-pass filters, suppresses transients in the diffuse path and interpolates stereo mixing matrices. IPD/OPD extensions use differential phase decoding, circular smoothing and complex rotations. Phase handling has a synthetic bit-level test. End-to-end phase conformance remains unverified. Type B mixing and changes of resolution use approximations. Tests focus on ordinary stereo ADTS and M4A signals.

## Video

H.264 covers the Baseline, Extended, Main, High, High 10, High 4:2:2, High 4:4:4 Predictive and CAVLC 4:4:4 Intra profiles: monochrome, 4:2:0, 4:2:2 and 4:4:4 with 8–14 bits, separate colour planes, lossless blocks, CAVLC and CABAC, raw macroblocks, every scaling list rule, weighted prediction and both direct modes. Pictures can be frames, fields or frames with mixed pairs, and may switch between them. Slices can arrive in any order and use slice groups, data partitions, or SP and SI types. Redundant slices are ignored, as are the extra layers and views of SVC and MVC. Raw video defaults to 25 fps without timing information.

- Samples stay at coded precision through prediction, transforms, filtering and reference storage. Eight-bit pictures use bytes, deeper ones 16-bit words. The same code is compiled for AVX2 and chosen at run time.
- Reference handling follows ITU-T H.264 §8.2: all three order count types, sliding window and explicit marking, long-term pictures, list modification and inferred frames after gaps in the frame numbers. Parameter sets can change inside a stream. Pictures of another size are scaled to the first one.
- Decoding can start at an IDR picture, at a recovery point or at an intra picture. Pictures before the first correct one are hidden. Missing references are replaced by the nearest picture and mark the result as damaged. With recovery enabled, missing or broken macroblocks are copied from the last reference picture. Strict decoding reports them as errors.
- A field without its partner is shown with doubled lines. For length-prefixed input both fields should share a sample.
- `python3 tests/conform.py` compares pictures with FFmpeg bit for bit. Of the 195 JVT streams in FFmpeg's test suite, 189 are identical. FFmpeg does not support the slice groups or SP slices of the other six. For five of them the output equals the reference pictures published with the streams. FM2_SVA_B decodes without errors but has not been compared. Separate colour planes were checked by decoding each plane as a monochrome stream, except in three Sejong University streams.
- The desktop applies motion-adaptive deinterlacing to the displayed RGB picture. It detects line extrema and temporal change, then chooses vertical or diagonal interpolation. A seek resets temporal history. The first picture uses spatial detection alone. Fine patterns and uncertain field order can still produce artifacts. D switches back to weaving. The raw decoder API retains both original fields for comparison and subsequent prediction.

Unsupported media can stop partway through playback. There is no guarantee of throughput.

Decoders hand over their planes, which `Media::picture` converts to RGB. The desktop asks it to keep those a graphics card can convert. A tag behind the samples tells them apart from RGB, and `Planes::read` reads it. SDL draws the ones of `Planes::basic`, and `src/desktop/card.rs` draws the rest with its own program, whose numbers come from `Planes::recipe`. The same text runs in OpenGL, Direct3D 9 and Direct3D 11, and a test compares all of them with the processor. A picture that needs the processor after all is converted then, so both can follow each other. Between two colour samples the card interpolates, and the processor repeats the nearest one.
### Decoding on the graphics card

`Media::decode_on_card(true)` lets a card decode H.264, HEVC, VP9 and AV1. The parsers stay the ones of this project. In place of its own reconstruction, a decoder then describes the picture to the driver and sends the slices as they are. `src/hardware` holds what the codecs share: the pool of pictures, the copies back to memory, and the two interfaces, `vaapi.rs` for VA-API and `d3d11.rs` for Direct3D 11. Both libraries are loaded when they are first needed, so the program starts without them. `hardware.rs` beside each decoder writes the structures of both interfaces.

- Accepted are H.264 in 8 bits without slice groups, partitions, SP slices or monochrome, HEVC Main and Main 10, VP9 profiles 0 and 2 in 8 and 10 bits, and AV1 Main in 8 and 10 bits with colour. The film grain of AV1 is added by the project's own code, so the pictures are the same as without a card.
- A card begins at a key picture. If it refuses a picture or fails, the processor decodes again from the key picture before it and continues until the next jump. After three failures the card is no longer asked for this file.
- On Windows a picture may only refer to those of the same decoder. VP9 that changes to a larger size therefore continues on the processor.
- What is told to the driver was compared with what FFmpeg tells it, field by field, using a stand-in for the driver library: VA-API with FFmpeg 6.1 and Direct3D 11 with FFmpeg 9.0 for Windows under Wine, on the conformance streams of the four codecs. The remaining differences have no effect on the picture, or are streams that one of the two does not give to a card.
- `cargo run --release --example hardware -- FILE...` compares the pictures of the card with those of the processor, and `python3 tests/graphics.py` does so for a set of small videos and writes a report. Reports of real cards are in `tests/results/graphics`.

#### Measure hardware throughput

Use trusted local clips on a Linux VA-API or Windows Direct3D 11 host.
Run these commands in the checkout. Use `python` on Windows if needed.

```sh
cargo build --release --locked --example hardware
python3 tests/gpu_benchmark.py --card 1 tests/graphics/speed-h264-1080p.mp4
python3 tests/gpu_benchmark.py --card 1 tests/graphics/speed-hevc-10bit-2160p.mp4
```

The script selects a one-based device number. Each clip gets one excluded
warm-up and five measured runs by default. Use `--repeat N` to change the
number of runs or `--tool PATH` to select a separate release build.
The JSON includes the device name, individual runs and median frames per
second. Timings measure unpaced video decoding with native pixel readback.
They exclude opening the clip, the initial CPU picture, playback pacing,
audio, texture sharing, rendering and the separate correctness checks.

After the first picture, every timed picture and every comparison including
seeks must use the selected device. Any fallback, change of device or native
sample difference invalidates the measurement. Exit code 1 indicates a
failed check. Exit code 2 indicates an unavailable device or invalid command.
The broader graphics report still labels small rounding differences and
leaves hardware speed blank when the processor took over. Desktop hardware
decoding still requires confirmation for trusted local clips.

### Decoding on several processor cores

H.264, HEVC, VP8, VP9, AV1 and MPEG-2 video decode several pictures at a time, however the stream was encoded: neither slices nor tiles are needed. `src/pool.rs` holds the threads and the few types through which they share pictures.

- Each packet is one job, which decodes its picture from top to bottom. A job that predicts from another picture waits until the lines it needs are finished, filters included. Jobs start in decoding order and wait only for earlier ones, so they cannot block each other.
- VP9 and AV1 frames that adapt their probabilities are parsed completely first, because the next frame needs the result. Reconstruction follows. HEVC, VP9 and AV1 streams with tiles gain nothing more from them.
- Pictures passed over on the way to a seek target are decoded side by side as well, but their colours are not converted.
- The results are the same for any number of threads. A job only deals with intact data. If something is damaged or unusual, playback goes back to the state before that packet and decodes it and the next few one after the other, with concealment as chosen. A panic in a job counts as damage.
- By default decoding keeps all processors busy, at most 16. There are half as many threads again, since some of them usually wait for others. `BEAR_THREADS=1` decodes without further threads. The number of pictures under way is limited by their size to about 320 MiB, but is at least two.
- VC-1, MPEG-4 Part 2 and the older formats use one thread. MPEG-2 frames whose first and second field are in separate packets do too.
- `python3 tests/threads.py --damage 3 FILE...` plays files and damaged copies with 1, 2, 4 and 7 threads and compares pictures, inspector data and errors. `--build debug` lets threads yield at random moments and checks every arithmetic operation.

## File access

- WAV, RF64, BW64 and AU seek by byte stride. Fixed Y4M frames use a six-byte FRAME header including LF. Native FLAC builds a progressive offset index and can decode intervening frames on a first forward seek.
- MP3 and ADTS scan frame headers before playback, retaining one seek checkpoint per 256 frames. A cache holds at most 12 decoded packets. A seek warms preceding transform and reservoir state. SBR seeks replay audio from the beginning to recover filter history, so distant seeks can be slow. Annex B scans start codes and seeks to IDR slices.
- All containers with video share one layer (`src/demux`). Each reader lists the packets of every track with position, size, time and key flag. `src/movie.rs` then orders pictures, finds the packet a time needs and decodes it, with the same code for playback, seeking and thumbnails. Lists are limited to eight million packets and need memory in proportion.
- Missing parts are found by their contents: blocks of 4 KiB with nothing but zeros over a long stretch, sizes that reach past the end, and packets that do not follow each other. Pictures that depend on a missing packet are hidden until the next key picture. Times come from the container where it stores them. Otherwise the size of the missing part and the average rate give an estimate.
- MP3 and ADTS checkpoints and progressive FLAC anchors can persist locally. Cache entries are keyed by path, modification time, length and file edges. Checksums detect accidental damage. A shared writable cache is unsuitable for untrusted users.
- After a strict initial probe the desktop enables recovery. For intact packet boundaries, failed MP3, ADTS and movie AAC packets can become silence. For configured AVC in MP4 or Matroska a failed packet can trigger black frames up to a verified IDR sync sample. Corrupt headers, initial probe failures, lost packet boundaries or missing later sync points can still stop playback. Strict library calls and the benchmark leave recovery disabled.
- Planar 8-bit 4:2:0 display conversion dispatches to AVX2 or SSE4.1 on x86-64 and NEON on AArch64, with scalar fallback. Other supported sampling patterns use scalar conversion. SIMD comparison tests exercise the backends available on the test host.
- Whole-file decoding remains available for existing formats such as AVI, AIFF and Ogg FLAC. Playlist and subtitle files are read in full.

## Numerical data and references

No code of another decoder is linked, but not everything was written from the standards alone. Two kinds of use are known:

- **Tables.** The numbers listed below were transcribed and reformatted from table files of FFmpeg and x264. Tables of the formats in the next point, such as `src/mpeg4_vlc.txt` and `src/demux/avci.txt`, come at least in part from FFmpeg too.
- **Source code read as a reference.** These parts were written with the C source of FFmpeg open, to match its results and the faults of old encoders: `src/mpeg4` (MPEG-4 Part 2, MS-MPEG4, Windows Media Video 7 and 8, H.263), `src/vp6`, `src/camera` with the MXF and DV readers (ProRes, DNxHD, DV), `src/dts` and the data partitioning of H.264. They are written anew in Rust with a structure of their own. They were not compared line by line, so parts of them may count as adapted from FFmpeg.

FFmpeg is under the GNU LGPL, version 2.1 or later, and x264 under the GNU GPL, version 2 or later. Bear Player is under the GNU GPL, version 3, which both permit. [THIRD-PARTY.txt](../THIRD-PARTY.txt) names their authors. The [standards index](STANDARDS.md) links to the specifications.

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
| DTS quantizer codes, predictor coefficients, vectors, scale factors, filter windows and DTS Express tables | ETSI TS 102 114, [core and lossless](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/dcadata.c), [codes](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/dcahuff.c), [DTS Express](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/dca_lbr.c) |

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

Open .ts, .mts and .m2ts files with 188-byte, 192-byte timestamped or 204-byte packets. The first program with a supported track is used. H.264, H.265, MPEG-1/2 and VC-1 video and AAC in ADTS or LATM, AC-3, E-AC-3, DTS, Opus and Layer II and III audio are supported. Streams without program tables are recognized by their contents. Clock jumps and lost packets are bridged. Scrambled streams are unsupported.

### MPEG video, systems and Layer II

The decoder covers MPEG-1 and MPEG-2 Simple, Main, High and 4:2:2 profiles: 4:2:0, 4:2:2 and 4:4:4, frame and field pictures, every prediction mode including dual prime, both coefficient tables, concealment vectors and repeated fields. The inverse transform is the integer one of FFmpeg, so `tests/conform.py` can compare pictures bit for bit. Scalable extensions are not supported.

The systems reader also accepts MPEG-1 and MPEG-2 program packs and MPEG video in TS. It selects the first standard video and audio stream IDs. Unencrypted DVD folders support linear chapters, direct jumps and separate or interleaved angle cells. For interleaved cells, the first NAV pack identifies the selected VOB and cell. The reader follows VOBU lengths, skipping other cells, with a 131,072-unit limit per title. Switching cameras restarts playback. Encrypted discs are unsupported. Desktop playback indexes each picture and restarts at sequence headers, accounting for open GOPs. Full diagnostic decoding still has independent 512 MiB input and decoded RGB limits. Desktop indexing caps each PES at 64 MiB and each track at four million PES entries.

Layer II uses ISO 11172-3 subband allocation, grouped and ungrouped quantization and the shared synthesis filter bank. The low sample rate extension uses ISO 13818-3. Standalone MP2 files use the bounded playback path with cached seek anchors. The tests check seven stereo rate/bitrate combinations from 16 to 48 kHz and compare the timing of program stream audio against packet timestamps. Free-format frames and CRC verification are unsupported.

### Vorbis I

The decoder handles ordered or sparse codebooks, lookup types 0–2, floor 1, residue 0–2, mapping 0, channel coupling and variable block overlap. Ogg playback validates page sequence and CRC, indexes continued packets and uses the final granule position as the sample count. A seek primes overlap from the preceding packet. WebM and Matroska accept Xiph-laced private headers and unlaced audio blocks. The default test suite checks mono and stereo PCM at five rates, including seeks in Ogg and WebM. Floor 0, multichannel streams, chained or multiplexed Ogg, nonzero initial granules and WebM discard padding are unsupported.

### AC-3 and Enhanced AC-3

Raw .ac3, .eac3 and .ec3 use the indexed audio reader. MPEG-TS supports native stream types and descriptor-signaled private audio. Matroska accepts unlaced AC-3 and E-AC-3 with one presentation interval per audio block. Program streams support the first DVD AC-3 private substream. Output is mono duplicated to stereo or stereo, with a fixed stereo fold-down for multichannel content that omits LFE. Dynamic range metadata and dialogue normalization are not applied.

E-AC-3 can include an optional table of audio block offsets. Sequential decoding consumes the table and locates blocks from their syntax, so seeking still starts on a sync frame.

Transient pre-noise processing uses per-channel sample history and complementary Hann fades before the stereo mix. The indexed readers replay earlier frames to recover signalled onsets after a seek. Samples before the start of a stream are treated as silence.

AC-3 uses integer bit allocation, exponent reuse, grouped and signed quantizers, channel coupling, rematrixing and windowed overlap. Dither is seeded per frame so a seek produces repeatable samples. The short-block transform still needs independent transient fixtures. E-AC-3 accepts full-rate streams using conventional or enhanced coupling and fixed frame duration. Up to eight dependent streams can follow program zero. Each has its own transform overlap. The decoder uses the speaker map to replace core channels or add new channels. Indexing, streaming and seeking count the whole group as one interval. Mixing metadata is parsed but the fixed fold-down remains in effect. Spectral extension uses band translation, wrap attenuation and energy-matched deterministic noise. Enhanced coupling uses the E.2.5 speaker gain tables. Its regression compares a recoded synthetic frame to conventional coupling at the same gain and checks attenuation and muting separately. Additional independent programs are unsupported. Frame CRC validation is pending.

Adaptive hybrid transform decoding reads six-block vectors, applies gain-adaptive scalar dequantization and runs a six-point inverse transform per bin. The tests compare eight synthetic streams against an independent decoder and exercise seeking, all four gain modes and both signs of escaped levels. One low-rate case differs from the local FFmpeg reference. For five-bit vector index zero, Bear Player follows [ETSI TS 102 366 Table E.3.4](https://www.etsi.org/deliver/etsi_ts/102300_102399/102366/01.04.01_60/ts_102366v010401p.pdf) and [ATSC A/52 Table E4.4](https://www.atsc.org/wp-content/uploads/2021/04/A52-2018.pdf). A unit test checks all six coefficients against that entry. Very low-rate dither can also differ.

The suite compares stereo tone output at 32, 44.1 and 48 kHz. A separate low-bitrate test checks energy and correlation because the reference decoder and player use independent random sequences. The six-channel test checks seeking through the stereo downmix, not speaker routing.

### DTS and DTS-HD

`src/dts` follows [ETSI TS 102 114](https://www.etsi.org/deliver/etsi_ts/102100_102199/102114/01.06.01_60/ts_102114v010601p.pdf). It decodes the core with all channel arrangements and rates, both filter banks, prediction, vector-coded high bands, joint bands and the low frequency channel. The extensions XCH and XXCH add channels, X96 doubles the rate and XBR refines the core. The lossless part (DTS-HD Master Audio) works with or without a core, at up to 192 kHz and for all layers of channels. DTS Express has its own decoder. Synthesis uses integers, so that lossless channels keep every bit until the stereo mix. A damaged or missing extension leaves the sound of the core.

- The stereo mix has the same weights as for the other surround formats. Dialog normalization, range control and the downmix coefficients of the core are ignored, as in FFmpeg. A stereo downmix which a DTS Express stream contains is used instead of its channels. Objects of DTS:X are ignored and its channel bed plays. Only the first asset of the first extension substream is decoded, so commentary mixed in the player of a disc is silent. A core inside the extension substream, lossless streams with alternative channel sets or above 192 kHz are unsupported.
- Raw streams may use words of 16 or 14 bits in both byte orders. DTS-HD files with chunks, Matroska, MP4, QuickTime, AVI, WAVE, transport streams, program streams and DVD are supported. WAVE files that hold DTS or Dolby Digital in place of samples, plain or in bursts for a digital output, play as such. Other compressed sound in them is reported.
- The output rate is the highest of the first eight packets. A frame without its extensions is resampled to it. A seek replays eight earlier frames.
- `tests/compat.py dts` compares streams of the FFmpeg encoder in several arrangements, rates and containers with FFmpeg. All channels of the nine lossless streams in FFmpeg's test suite are identical before the mix. The unit tests contain a small lossless frame written by the test itself, all byte orders and damaged data.

## ASF video

WMV1 and WMV2 use the decoder described under MPEG-4 and its relatives.

Indexed playback reads one picture at a time (32 MiB compressed limit) and
can read supported audio alongside it. Picture timestamps must increase.
The first ASF payload timestamps set the relative start of the two tracks.
For WMA Standard, the first decoded sample follows two startup blocks.
The decoder uses the corresponding ASF timestamp when it falls within
one millisecond of the calculated time. Delayed audio starts with silence rounded to the nearest sample. Delayed
video holds black until its first picture. Later audio discontinuities and
other codec-specific latency corrections are outside this timing model.
The last picture uses the mean interval, or 40 ms for a single picture.
Seeking starts at the nearest key picture.

### VC-1

The decoder follows [SMPTE ST 421](https://pub.smpte.org/doc/st421/20060224-pub/st0421-2006.pdf)
and covers the Simple, Main and Advanced profiles: progressive pictures,
interlaced frames and field pairs of every type, slices, all motion and
transform modes, intensity compensation, range reduction and mapping,
overlap smoothing and deblocking. It reads WMV3 and WVC1 from ASF, AVI,
MP4, Matroska and MPEG-TS, raw Advanced profile streams and RCV files.
The conformance streams of FFmpeg's test suite match bit for bit.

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

## Theora, FFV1 and HuffYUV

Theora follows the Xiph specification, which also lists the fixed tables of
VP3.1. Transforms, prediction and the loop filter are exact, so decoded
pictures equal those of FFmpeg in all three pixel formats
(`python3 tests/conform.py FILE`). An Ogg packet without data repeats the
picture before it. Dirac, Speex and Kate streams are named but not decoded.
OGM headers are read, checked with a generated file only.

FFV1 follows RFC 9043. Slices decode in parallel. HuffYUV covers the fixed
tables of version 1 and the stored tables of version 2 and FFVHUFF. HuffYUV
has no formal specification; FFmpeg serves as the reference. `python3 tests/lossless.py` compares 111 combinations of layout, depth,
prediction and size with FFmpeg, bit for bit.

Apple Lossless reads 16 to 32 bits and up to eight channels, mixed to stereo.

## MPEG-4 and its relatives

`src/mpeg4` decodes the codecs that grew out of H.263, in AVI, Matroska, MP4, MOV, 3GP, FLV, ASF and MPEG-TS files and as raw .m4v and .h263 streams:

- MPEG-4 Part 2 (Xvid, DivX) in the Simple and Advanced Simple profiles: I, P, B and S pictures, global motion with up to four points, quarter samples, four vectors, custom matrices, interlaced coding, video packets, data partitioning and reversible codes, and streams with short headers. Studio profile, arbitrary shapes, static sprites and scalable layers are refused with a message.
- MS-MPEG4 versions 1 to 3 (MPG4, MP42, DIV3 and its many names) and Windows Media Video 7 and 8, including the rare pictures of WMV2 with a transform of their own.
- H.263 with annexes D, F, I, J, K, S and T, H.263+, Intel H.263 and Sorenson Spark. The B half of PB pictures is skipped.

Old encoders had faults that decoders must repeat. They are recognized by the user data and FourCC that Xvid, DivX and FFmpeg leave. AVI files store no display times, so the order of B pictures follows from the picture headers, also for DivX files that pack two pictures into one block.

On2 VP6 (`src/vp6`) covers progressive streams of AVI (VP60 to VP62), FLV and MOV files with arithmetic and Huffman coding. The opacity of VP6A is ignored.

The pictures match FFmpeg bit for bit in its MPEG-4, MS-MPEG4, WMV8 and VP6 samples except those with unsupported tools, and in synthetic files of all these codecs, with three exceptions where FFmpeg is wrong: it predicts overlapped blocks (annex F) from outdated vectors, misplaces the default matrices of Xvid streams in Matroska files, and gives wrong interlaced B pictures when it uses several threads.

## VP8

The decoder follows RFC 6386 and covers all four profiles. Encoders can change the picture size at a key frame. Such pictures are scaled to the size of the first one for display. Requests for scaling in the frame header are ignored.

## VP9

The decoder follows the VP9 bitstream specification and covers profiles 0–3 with 8, 10 and 12 bits per sample in 4:2:0, 4:2:2, 4:4:0, 4:4:4 and planar RGB. Pictures can have any size up to 8192 samples each way and can change it between frames, including prediction from references of another size. Packets may hold several frames, of which the last visible one is shown.

VP8, VP9 and AV1 keep samples in 16 bits internally. The loops over samples are compiled twice on x86-64, with and without AVX2, and both give the same results. `tests/conform.py` compares decoded samples with FFmpeg, before any conversion of colours. A packet that is damaged or needs a missing reference shows nothing, and decoding continues at the next key frame.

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
suite checks final entropy ranges on synthetic vectors. On the twelve official
test vectors the output is as close to the reference as that of FFmpeg.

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

The decoder follows [ITU-T H.265](https://www.itu.int/rec/T-REC-H.265) and
covers the Main, Main 10, Main Still Picture and range extension profiles:
8–16 bits, monochrome, 4:2:0, 4:2:2 and 4:4:4, cross-component prediction,
transform skip extensions, lossless blocks and extended precision. Slices,
dependent slice segments, tiles, wavefronts, long-term references, PCM blocks,
scaling lists, weighted prediction and changes of parameter sets are supported,
as is starting at a CRA or BLA picture. Only the base layer of scalable and
multiview streams is shown. The screen content extensions are not supported.

`python3 tests/conform.py` compares pictures with FFmpeg. In FFmpeg's copy of
the JCT-VC suite 186 of 188 streams are identical. FFmpeg decodes no picture
of the other two, EXT_A_ericsson_3 and TSUNEQBD_A_MAIN10_Technicolor_2. Their
pictures match the MD5 sums that the streams carry.

### VVC

The decoder follows [ITU-T H.266](https://www.itu.int/rec/T-REC-H.266) and
covers the Main 10 and Main 10 4:4:4 profiles with their still picture
variants: 8–10 bits, monochrome, 4:2:0, 4:2:2 and 4:4:4. Streams with 12 bits
are accepted, deeper ones are not. All prediction, transform and filter tools
of these profiles are supported, among them palettes, intra block copy,
adaptive colour transform, references of another size, subpictures, wavefronts,
virtual boundaries and gradual refresh. Of multilayer streams the lowest layer
is shown. Pictures before a recovery point are hidden.

Raw streams, MP4, MOV, Matroska, transport streams, FLV and AVI are read. Raw
streams without timing information play at 25 fps.

`src/vvc/tests.rs` compares pictures with the checksums inside the streams.
`BEAR_VVC_STREAMS=directory cargo test --release vvc::tests::checksums -- --ignored --nocapture`
checks a directory of `.bit` files. `python3 tests/conform.py --ffmpeg program`
compares with an FFmpeg that knows VVC, version 7 or later.

Of the 33 VVC streams in FFmpeg's test suite and 283 of the JVET suite, which
overlap, 309 carry checksums that all pictures match. Six have none and equal
the output of FFmpeg 9. In GDR_D_1 the pictures from the recovery point on
match. FFmpeg shows only two of them.

## AV1

The decoder follows the [AV1 specification](https://aomediacodec.github.io/av1-spec/) and covers the Main, High and Professional profiles: 8, 10 and 12 bits per sample, monochrome, 4:2:0, 4:2:2, 4:4:4 and RGB. It includes all block, prediction and transform types, palettes, intra block copy, segmentation, quantization matrices, tiles, super-resolution, references of another size, deblocking, CDEF, loop restoration and film grain. Streams with layers play operating point 0. Pictures can have up to 8192 samples each way. Large scale tile decoding is not supported.

References lost before a frame that is robust to errors are replaced by grey pictures as the specification describes. Film grain is added to the shown picture only.

## Camera and editing formats

Apple ProRes covers all six profiles from 422 Proxy to 4444 XQ, progressive and in both field orders, at any size and with custom matrices. The alpha channel is ignored. ProRes RAW is named but cannot be played. DNxHD and DNxHR cover all compression IDs of SMPTE ST 2019-1 from 1235 to 1274 with 8, 10 or 12 bits, 4:2:2 or 4:4:4, and RGB when the stream marks it as such. DV covers IEC 61834, SMPTE ST 314 and ST 370: DV25, DVCPRO, DVCPRO50 and DVCPRO HD with the sound inside its frames. All are found in MOV, MP4, Matroska, AVI and MXF. DV (.dv, .dif) and DNxHD (.dnxhd, .dnxhr) also play without a container. Slices are decoded on several threads. Deep pictures keep all their bits up to the colour conversion.

- Pictures equal those of FFmpeg bit for bit, which `python3 tests/conform.py` compares. The exception is ID 1271 (DNxHR HQX) with 12 bits, for which builds of FFmpeg disagree about the matrix. The player uses the one that leaves no ringing in the sample at hand.
- DVCPRO HD and other formats with narrow samples are shown in the shape the file asks for.
- Damaged blocks of DV are replaced by those of the previous frame, as the tape's own marks ask for.

MXF (SMPTE ST 377-1) is read for OP1a, OP1b and OP-Atom, wrapped by frame or by clip, with the codecs above, MPEG-2 including D-10 (IMX), H.264 including AVC-Intra without parameter sets, HEVC, VC-1, uncompressed 8-bit and v210 video, and PCM, AES3, A-law, MPEG, AC-3 and AAC sound. Tracks with one channel each are joined to pairs. The reader walks through the file, so neither the footer nor an index is needed, and files that are still being written or downloaded play. After a gap the counters in the file or the size of the gap tell the time. JPEG 2000, MPEG-4 Part 2, FFV1 and encrypted essence are named but cannot be played. The second of several OP-Atom files is not looked for: each plays by itself.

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
src/generated/wmavoice_tables.rs. Add `--comfort-only` for the shorter noise check.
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
reproduces src/generated/wmavoice_residual.rs. The fit is approximate. Among 500
held-out groups per configuration the 95th percentile of the maximum
angle error stayed below 0.000002 radians, with a worst case of 0.011
radians. Eight separate synthetic audio comparisons cover both orders,
interpolation banks and spectral offsets. Neither the calibration tools nor reference samples are
needed for playback. The regression compares RMS and autocorrelation
against the independent decoder and compares seeks against the player's
own full decode.

## Playback

| Files | Implemented subset |
|---|---|
| MP2 | MPEG-1 and low-sample-rate MPEG-2 Layer II with indexed seeking |
| ASF video | WMV1, WMV2 and all of VC-1: WMV3 Simple and Main and WVC1 Advanced profile with progressive pictures, interlaced frames and fields. Indexed seeking and optional ASF audio |
| ASF audio | Indexed PCM, A-law, μ-law, MP2, MP3, AC-3 and WMA Standard v1 and v2, including variable blocks in v2 and a subset in v1. Experimental WMA Voice mono ten- and sixteen-pole comfort noise, fixed-codebook speech and adaptive speech types 2–16 with spectral denoising and pitch enhancement checked against seven Windows encoder profiles. Experimental WMA Lossless literal blocks, independent channel boundaries, joint stereo and one to eight prediction stages with resets and continuations, including unprefixed Windows profile 0x01a1. Experimental WMA Pro one- to eight-channel vector and run/level frames tested at 36 rates from 8 to 192 kHz in WAV and ASF. Low-rate 32 kHz profile 0x20c6 plays base audio only. See [decoder limits](#asf-audio). |
| AC-3 and E-AC-3 | Indexed elementary streams, MPEG-TS, Matroska and DVD AC-3 in program streams. Stereo output. See [supported modes](#ac-3-and-enhanced-ac-3) |
| M1V, M2V, MPG, MPEG, VOB | MPEG-1 and MPEG-2 in 4:2:0, 4:2:2 and 4:4:4 with frame and field pictures and every prediction mode. Layer II/III and AC-3 audio in program streams |
| TS, MTS, M2TS | First program with H.264, H.265, H.266, MPEG-4 Part 2, MPEG-1/2 or VC-1 video and AAC (ADTS or LATM), AC-3, E-AC-3, DTS, Opus or Layer II/III audio |
| MP3 | MPEG-1/2/2.5 Layer III from 8 to 48 kHz, CBR, VBR and free format, tags, gapless trimming |
| AAC / M4A | AAC Main, LC and LTP and HE-AAC v1/v2 in every standard channel layout, mixed to stereo. ADTS, LATM in transport streams, or MP4. No SSR, ELD, LD or USAC |
| H.264 / AVC | Annex B or length-prefixed AVC. Baseline, Extended, Main, High, High 10, High 4:2:2, High 4:4:4 Predictive and CAVLC 4:4:4 Intra with 8–14 bits, frames, fields and mixed pairs. See [checks and limits](#video) |
| DTS, DTS-HD | Core with extensions up to 7.1 channels and 96 kHz, lossless Master Audio up to 192 kHz and DTS Express, as raw streams and in WAV, AVI, Matroska, MP4, MPEG-TS and DVD files. See [checks and limits](#dts-and-dts-hd) |
| WAV / RF64 / BW64 | Integer PCM from 8 to 32 bits, float 32/64, A-law, μ-law, IMA and Microsoft ADPCM. Dolby Digital or DTS data stored as samples is decoded, other such data is reported instead of played as noise |
| AIFF, AU | Big-endian integer PCM, plus AU float and G.711 |
| Apple Lossless | 16, 20, 24 and 32 bit, one to eight channels, in MP4, MOV and Matroska |
| FLAC and Ogg FLAC | Constant, verbatim, fixed and LPC subframes, Rice residuals, stereo decorrelation and frame CRC-16 |
| AV1 | Main, High and Professional profiles with 8, 10 and 12 bits and film grain in IVF, OBU, WebM, Matroska and MP4, including fragmented MP4 |
| VP8 | All profiles in IVF, WebM, Matroska and AVI |
| VP9 | Profiles 0–3 with all chroma layouts and changing picture sizes in IVF, WebM, Matroska and MP4 |
| HEVC / H.265 | Main, Main 10, Main Still Picture and range extension profiles: 8–16 bits, monochrome, 4:2:0, 4:2:2 and 4:4:4, with all slice, tile and wavefront layouts. Annex B, MP4, Matroska and MPEG-TS. See [checks and limits](#hevc) |
| VVC / H.266 | Main 10 and Main 10 4:4:4 with their still picture variants, 8–10 bits tested, with every coding tool. Raw files, MP4, MOV, Matroska, MPEG-TS, FLV and AVI. The lowest layer of layered streams is shown. See [checks and limits](#vvc) |
| MPEG-4 Part 2 (Xvid, DivX) | Simple and Advanced Simple profiles with B pictures, global motion, quarter samples and interlaced coding in AVI, Matroska, MP4, MOV, 3GP, MPEG-TS and raw files. See [checks and limits](#mpeg-4-and-its-relatives) |
| MS-MPEG4, WMV1, WMV2 | Versions 1 to 3, known as DIV3, MP42 and MP43, and Windows Media Video 7 and 8 in AVI, Matroska and ASF |
| H.263, Sorenson Spark, VP6 | H.263 and H.263+ in AVI, 3GP and raw files, Spark and progressive VP6 in FLV and AVI |
| ProRes | 422 Proxy, LT, 422, HQ, 4444 and 4444 XQ, progressive and interlaced, in MOV, MP4, Matroska and MXF. Alpha is ignored. See [checks and limits](#camera-and-editing-formats) |
| DNxHD, DNxHR | 8, 10 and 12 bits, 4:2:2 and 4:4:4, in MOV, Matroska, AVI, MXF and raw files |
| DV, DVCPRO | DV25, DVCPRO50 and DVCPRO HD with their own sound, as raw files and in AVI, MOV, Matroska and MXF |
| MXF | OP1a, OP1b and OP-Atom with the formats above, MPEG-2 (XDCAM, IMX), H.264 (AVC-Intra) and PCM. Files without index or end play as well |
| Theora and VP3 | Every pixel format, cropping, several quantizers per picture and repeated pictures in Ogg, Matroska and AVI |
| FFV1 | Versions 0, 1 and 3 with range and Golomb coding, 8 to 16 bits, gray, YCbCr, RGB and alpha layouts, in AVI, Matroska and MOV |
| HuffYUV and FFVHUFF | Left, plane and median prediction, interlaced files, 8 to 16 bits, in AVI, Matroska and MOV |
| Opus | Ogg and WebM with SILK, CELT or hybrid audio. Up to eight channels mixed to stereo at 48 kHz |
| Vorbis | Ogg, WebM and Matroska. Up to eight channels mixed to stereo, both floor types, chained files |
| OGV and OGM | Theora or VP8 with Vorbis, Opus or FLAC audio, checked pages, chained files and gaps. OGM files with the codecs of the AVI row and text subtitles |
| AVI | OpenDML and older files, with or without an index. H.264, H.265, H.266, VP8, VP9, AV1, MPEG-1/2, VC-1, Theora, FFV1, HuffYUV, MPEG-4 Part 2, MS-MPEG4, WMV1/2, H.263, VP6, Motion JPEG and uncompressed video |
| MOV / MP4 | MPEG-4 Part 2, H.263, H.264, H.265, H.266, AV1, VP9, MPEG-1/2, VC-1, Motion JPEG and uncompressed video with AAC, MP3, AC-3, E-AC-3, Opus, FLAC, Apple Lossless or PCM audio. Edit lists, several sample descriptions, 64-bit offsets, compressed indexes and fragments |
| MKV / MKA / WebM | All video and audio codecs in this table, every lacing mode, unknown sizes, files without cues or default durations |
| FLV | H.264, H.265, H.266, AV1, VP9, VP6 or Sorenson Spark with AAC, MP3, AC-3, E-AC-3, FLAC, Opus or PCM |
| JPG / JPEG | Baseline, extended and progressive, 8 and 12 bits, every subsampling, restart markers, gray, YCbCr, RGB and CMYK |
| PNG | Grayscale, RGB, indexed and alpha images, including packed and 16-bit samples and Adam7 |
| WebP | Lossy VP8, lossless VP8L, alpha and animation with frame delays |
| HEIC / HEIF | HEVC pictures including tiled grids, clean aperture, rotation, reflection and supported image sequences |
| AVIF | AV1 pictures and supported sequences, including 10-bit stills |
| APNG | Animated PNG under either extension, including alpha blend, disposal, variable delays and 16-bit canvases |
| TIFF | First page, including LZW and deep samples. Color profiles and extra pages are not displayed separately |
| JPEG XL | Raw codestream or JXL container, gray or RGB with optional alpha, animation ticks, orientation and up to 16-bit output. No CMYK |
| ICO | One icon, preferring higher bit depth then larger area. PNG and Windows bitmap entries |
| TGA | Targa raster or run-length encoding, including bottom-up and transparent images |
| BMP | Uncompressed Windows DIB, 1/4/8-bit palette, 16-bit RGB555, 24/32-bit BGR |
| GIF | GIF87a and GIF89a including animation, transparency, interlace and disposal. Plays one cycle per queue entry. Use Repeat 1 for continuous looping |
| Y4M | Planar 420, 422, 440, 444, 411 or mono with 8 to 16 bits |
| M3U, M3U8, PLS | UTF-8, local paths relative to the playlist. No nested playlist expansion. For supported HLS streams, use a network address |
| SRT, WebVTT, SSA, ASS | External UTF-8 cues with selected ASS and SSA style fields. Same-stem sidecars are detected. Drop a subtitle file to select it |
| SUP and IDX/SUB | External Blu-ray PGS display sets and the first DVD VobSub track. Use the IDX file with its matching SUB file |

Audio is decoded to mono or stereo. Video is displayed at 8 bits per channel, with HDR mapped to standard range. The player supports MP4 tx3g and Matroska UTF-8, ASS and SSA text captions. See [DVD folders](../README.md#dvd-folders) for disc navigation. Video decoding on the graphics card is optional. Bear Player does not transcode files.

### Standalone images

Image signatures take precedence over movie and sound probes. WebP shares
RIFF with WAVE and AVI, and HEIF shares the ISO container with MP4.
Early TGA files can lack a signature, so the reader also uses the file
extension and raster layout. The isolated worker accepts images up to
8192 pixels on either side. Decoded sequences must fit the 512 MiB frame
budget, including alpha and high-depth samples, with at most 100,000 frames.

Single-frame pictures use the slideshow clock. Animations play through once
per queue item with their own presentation times. A zero delay uses 100 ms.
A container rotation or reflection takes precedence over duplicate EXIF
orientation. JPEG XL uses its codestream orientation. Normalized RGBA16
preserves decoded integer samples deeper than 8 bits through the worker
and PNG export. The display composites transparency before rounding to RGB8.
PNG export takes the oriented image before display effects. It does not
copy EXIF, color profiles, HDR gain maps or animation into the saved frame.
This is a standard-range viewer, with no HDR display or ICC matching for photos.

### Caption styles and bitmap subtitles

ASS and SSA support named styles and selected dialogue overrides for font, size, bold, primary color, outline and alignment. Overrides apply to the entire cue. Complex animation, drawing, karaoke, precise script scaling and arbitrary positioning remain unsupported. Matroska can supply up to eight compatible embedded fonts. Bitmap captions use their authored colors and coordinates. Cropped PGS objects, VobSub color changes and embedded bitmap tracks are outside the current subset.
