# Decoder scope and verification

The playback code is Rust. It does not invoke or link FFmpeg, libVLC, an operating system media decoder or a third-party codec crate. SDL receives RGB frames and stereo floating-point samples.

## Audio

- MPEG-1 Layer III uses side information, a bit reservoir, Huffman pairs and count1 groups, scalefactors, requantization, mid/side reconstruction, alias reduction, short and long IMDCT windows, overlap and polyphase synthesis. No MPEG-2/2.5 low sampling frequency, free format, intensity stereo, gapless tag trimming or CRC verification. Encoder padding and the Xing frame can be audible as silence at track boundaries.
- AAC-LC supports one mono or stereo element per packet, 1024/128 spectral lines, grouped short windows, scalefactors, spectral Huffman coding, pulse data, noise substitution, intensity and mid/side stereo, temporal noise shaping, sine/KBD windows and overlap. No SBR, PS, 960-sample transforms, program configuration elements or multiple raw blocks per ADTS frame. Synthesized noise is deterministic per packet and can differ from other decoders. Files using unsupported extensions are outside the tested profile.

## Video

H.264 supports single-slice progressive 8-bit 4:2:0 pictures, CAVLC, I_PCM, intra 4×4 and 16×16, P skip and partitions down to 4×4, fractional motion compensation, short-term reference pictures, residual transforms, cropping and deblocking. The reference list uses sliding-window order. Input must use constant parameters and parameter set IDs zero. The player assumes limited-range BT.601. Raw video falls back to 25 fps without timing information.

Unsupported features include CABAC, B/SP/SI slices, weighted prediction, reference list modification, adaptive reference marking, interlacing, 8×8 transforms, multiple slices per picture and High profile. Unsupported media can stop partway through playback. The decoder has no hardware acceleration or throughput guarantee.

## File access

- WAV and AU seek by byte stride. Fixed Y4M frames use a six-byte FRAME header including LF. Native FLAC builds a progressive offset index and can decode intervening frames on a first forward seek.
- MP3 and ADTS scan frame headers before playback, retaining one seek checkpoint per 256 frames. A cache holds at most 12 decoded packets. A seek warms preceding transform and reservoir state. Annex B scans start codes and seeks to IDR slices.
- MP4 uses ordinary sample tables, constant-rate video without composition offsets, and a simple AAC edit trim. The moov box and individual packets are capped at 64 MiB. Matroska indexes unlaced SimpleBlocks with known sizes and a declared frame duration. No timestamp discontinuities or track selection. Indexes are capped at four million packets per MP4 track or Matroska file. Video seeks decode forward from a sync sample. Only the current RGB frame and codec reference state are needed for video playback.
- Whole-file decoding remains available for existing formats such as AVI, AIFF and Ogg FLAC. Playlist and subtitle files are read in full.

## Numerical data provenance

The decoding algorithms and parsers were written for Bear Player. Standard numerical data was transcribed and reformatted using the following FFmpeg table files as machine-readable references. No decoder functions are imported. The [standards index](STANDARDS.md) links to the specifications.

| Numerical data | Specification and transcription reference |
|---|---|
| Layer III Huffman pairs, quadruples and synthesis coefficients | ISO/IEC 11172-3 Annex B, [codebooks](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/mpegaudiodec_common.c), [half window](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/mpegaudiodsp_data.c) |
| AAC scalefactor and spectral codebooks, band edges | ISO/IEC 14496-3, [tables](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/aactab.c) |
| AVC coefficient tokens, zero counts, run lengths and filter thresholds | ITU-T H.264 sections 8.7 and 9.2, [CAVLC](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_cavlc.c), [filter](https://github.com/FFmpeg/FFmpeg/blob/master/libavcodec/h264_loopfilter.c) |

In src/vlc.txt each line holds one variable-length codebook. Each pair is hexadecimal, with a sentinel one bit before the codeword to preserve leading zeroes, followed by the decoded symbol. Lines 1–17 cover Layer III, 18–29 cover AAC and 30–59 cover AVC. The prefix trees are built once by src/bits.rs.

## Test interpretation

The codec tests generate short deterministic signals and video patterns. They compare MP3 after compensating for the specific encoder delay, AAC-LC with noise substitution disabled for sample comparisons, and H.264 after applying identical RGB rounding to reference YUV. A separate AAC fixture exercises noise substitution across seeks. Sparse files test addressing beyond the old limit without storing gigabytes of footage. These are regression checks, not a full conformance suite or a sustained HD benchmark.
