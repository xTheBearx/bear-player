# Bear Player implementation ledger

Keep decoding in the repository’s Rust code. SDL supplies presentation and device I/O. External encoders and decoders are test tools only. Keep the Windows and Linux builds, the three desktop views and the large-file tests working throughout. Check a feature only after its user path and regression checks work. Track partial coverage and test hardware separately.

## 0.6 — Playback and instrumentation

- [x] Background file indexing and opening with stale request cancellation
- [x] Off-thread video and audio decoding with bounded decoded buffers, pause, seek and track changes
- [x] Timestamp synchronization and variable frame rate presentation
- [x] Progressive seek indexing and reusable on-disk indexes
- [x] AVX2, SSE and NEON acceleration with scalar comparisons
- [x] Recover after damaged audio packets and resume video at a safe sync point
- [x] Diagnostics for decode time, buffer depth, memory, frame drops and synchronization error
- [x] Decoder throughput and CPU benchmarks

See [DECODERS.md](DECODERS.md) for format-specific limits. SSE4.1 and AVX2 passed scalar comparisons on Linux x86-64. [Native AArch64 NEON comparisons passed](https://github.com/xTheBearx/bear-player/actions/runs/52195210079). The benchmark doubles as a strict integrity scan. The seek test checks 2,000 random destinations plus superseded requests.

## 0.7 — Playback controls and desktop

- [x] Frame stepping in both directions and A–B repeat
- [x] Chapter list, chapter jumps and timeline markers
- [x] Rotate, mirror, crop, zoom and aspect controls
- [x] Brightness, contrast, saturation and gamma
- [x] PNG screenshots, timeline thumbnails and contact sheets
- [x] Picture-in-picture and always-on-top
- [x] Selectable deinterlacing algorithms beyond adaptive and weave
- [x] 10/31-band equalizer, bass and treble
- [x] Normalization, ReplayGain, compression and night mode
- [x] Pitch-preserving speed and audio synchronization adjustment
- [x] Mono, stereo, 5.1 and 7.1 devices and output selection
- [x] Gapless playback, optional crossfade and spectrum
- [x] ASS/SSA styling and embedded fonts
- [x] Subtitle font, size, color, outline, background and position
- [x] Dual subtitles, two-point timing correction and automatic language selection
- [x] PGS and VobSub
- [x] Subtitle search and navigation
- [x] Playlist tabs, search, sorting and filters
- [x] Named saved and smart playlists

See [captions](README.md#captions) for supported style fields and external bitmap formats. The [audio controls](README.md#audio) document the scope of these features. Surround devices use stereo matrix output. Physical device selection and playback still need hardware checks.

## 0.8 — Formats

- [x] PNG, BMP and GIF playback and slideshows
- [x] MPEG-1/2 video and MPEG-TS
- [x] AC-3 and independent E-AC-3 playback within the [documented subset](DECODERS.md)
- [x] E-AC-3 dependent streams, speaker maps, indexed seeking and radio playback
- [x] E-AC-3 optional block-start tables with variable-width offsets
- [x] E-AC-3 transient pre-noise processing across frames and random seeks
- [x] E-AC-3 spectral extension with attenuation, coordinate reuse and noise blending
- [x] Enhanced coupling, amplitude reconstruction and coordinate reuse
- [x] E-AC-3 adaptive hybrid transforms (see DECODERS.md for the five-bit vector difference)
- [x] Vorbis in Ogg and audio-only WebM
- [x] Opus SILK speech in Ogg and WebM, mono and stereo with seeking
- [x] Opus CELT audio in Ogg and WebM with mono and stereo playback and seeking
- [x] Opus hybrid mode and mode transitions
- [x] Opus multistream mapping family 1 and stereo downmix through 7.1
- [x] ASF fixed-packet audio reader with packed and fragmented payloads and indexed seeking
- [x] WMA Standard v1 and v2 fixed-block playback and indexed seeking in ASF and WAV
- [x] WMA Standard v1 and v2 fixed-block bit reservoir with indexed seeking in WAV and ASF
- [x] WMA2 variable blocks from 128 to 2048 samples, exponent reuse and indexed seeks
- [x] WMA Standard low-rate coefficient tables and high-band noise substitution at 44.1 and 48 kHz
- [x] WMA Standard fixed blocks at 11.025, 12, 16 and 24 kHz, plus WMA1 at 32 and 48 kHz
- [x] WMA2 variable blocks and exponent reuse at all nine sample rates
- [x] WMA Standard v1 and v2 line spectral pair exponents and indexed playback
- [x] WMA1 variable blocks with LSP exponents and no noise substitution
- [x] Experimental WMA1 variable VLC blocks without noise substitution, checked against direct IMDCT
- [x] Experimental WMA1 variable-block noise substitution with direct transform checks
- [x] WMA1 VLC full-size packet compatibility under variable-window headers at all nine rates
- [x] WMA Standard flags 12–15 and 128-sample WMA1 short-window VLC transform checks
- [x] WMA1 short-window playback with repacked 512- and 1024-point encoder coefficient payloads
- [x] Low-bitrate WMA1 mono and stereo at 24 and 28 kb/s at all nine sample rates, including 32 kHz noise bands
- [x] WMA1 short VLC blocks with one-bit window indices and stereo channel alignment at 28 kb/s per channel
- [x] WMA1 and WMA2 short-transform coefficient escapes using full-frame run widths
- [x] Distinguish WMA2 compact and extended flag 0x0D profiles in WAV and ASF
- [x] WMA1 mixed 512- and 1024-sample VLC windows with reused exponents across packet boundaries
- [x] Experimental WMA Pro long mono run/level frames at 44.1 and 48 kHz in WAV and ASF
- [x] Indexed WMA Pro packed frames, split length prefixes and final continuation packets
- [x] WMA Pro vector groups with four-bin, paired and single magnitudes, explicit counts and adaptive run/level transitions
- [x] WMA1 and WMA2 fixed LSP streams without private codec data in WAV and ASF
- [x] Split initial WMA1 and WMA2 frames, including WMA1 variable-window packet continuations across seek checkpoints
- [x] WMA1 down to 8 kb/s with synthetic mono and stereo noise tests and mixed-window seeking at 8 kHz
- [x] WMA2 down to 8 kb/s with rate-dependent noise substitution and indexed mono and stereo playback
- [x] WMA Professional 8–32 valid bits, extended signed quantizers and blockwise PCM checks in WAV and ASF
- [x] WMA Pro full-length transforms tested at 36 rates from 8 to 192 kHz, extended WAV and ASF format headers and indexed seeks
- [x] WMA Pro upper scale-band thresholds checked to one hertz with paired sample rates
- [x] WMA Pro long stereo blocks, per-channel gains, full and selective frequency-band coupling, silence and indexed seeks
- [x] WMA Pro channel groups, per-band pair and multichannel coupling, custom rotations and stereo downmix for up to eight speakers
- [x] WMA Pro shared subframes down to 128 samples, unequal windows, cross-size scale reuse and indexed seeking
- [x] Independent WMA Pro channel windows with per-channel overlap and coupled subgroups
- [x] Experimental WMA Pro stereo rotation matrices, signs and selective band masks
- [x] Multi-packet WMA Pro frame assembly with split prefixes, non-byte-aligned joins and indexed seeks
- [x] WMA Pro leading and trailing sample trims with overlap, split headers and indexed seeking
- [x] Both WMA Pro run/level tables with all 512 pairs, signed escapes, long runs and truncation checks
- [x] All 121 WMA Pro scale differences from −60 to +60 and indexed playback across scale changes
- [x] WMA Pro differential scale updates, escaped band runs and peak normalization across subframe sizes
- [x] WMA Pro double, half and quarter frame options and ASF timing for 76 rate and frame-length combinations
- [x] WMA Lossless literal blocks, omitted low bits, 16/24-bit PCM, multichannel downmix and indexed WAV/ASF playback
- [x] WMA Lossless frame tail trimming, suppressed frames, split header parsing and indexed seeking on the trimmed timeline
- [x] WMA Lossless variable-length shared blocks, explicit all-channel masks, mixed prediction and literal blocks, split layouts and trimmed seeks
- [x] Independent WMA Lossless block lengths with mid-frame joins, stereo and surround routing, WAV and ASF seek comparisons
- [x] WMA Lossless reset frames with single-stage adaptive prediction, Rice residuals, inactive channels, 16- and 24-bit PCM comparisons and seeks
- [x] WMA Lossless adaptive Rice decay, common factor restoration and omitted low bits in predictive frames
- [x] WMA Lossless optional per-channel position fields in reset and continuation frames
- [x] WMA Lossless single-stage continuation frames with bounded predictor checkpoints and sample-exact WAV/ASF seek comparisons
- [x] WMA Lossless predictor cascades with one to eight stages per channel, unequal orders and 24-bit stereo tests at 128 and 512 samples per frame
- [x] WMA Lossless eight-tap adaptive stages, including stereo, joint stereo and seeded cascades
- [x] WMA Lossless inactive channels entering on continuation frames after a silent reset
- [x] WMA Lossless joint stereo including 17- and 25-bit differences, inactive planes and scaling after stereo reconstruction
- [x] WMA Lossless cross-channel prediction through eight speakers, inactive planes, resets and WAV/ASF seeks
- [x] WMA Lossless first differences and adaptive interleaved prediction, including joint stereo, inactive planes and seek history
- [x] WMA Lossless fixed prediction with one to 16 coefficients and combined adaptive, joint stereo and fixed filters
- [x] WMA Lossless initial weights for individual prediction stages and the adaptive channel filter, with stereo and six-channel comparisons, bounds and short-read tests
- [x] WMA1 short-window VLC steps and active noise substitution checked against fixed-window PCM at half rate
- [x] Experimental compact WMA1 LSP noise bands, full-to-short spectral history and seek checks at six rates
- [x] Alternate WMA1 VLC exponent layout with mixed block sizes, envelope reuse and reference comparisons at all nine rates
- [x] Detect compact LSP and alternate VLC layouts across WMA1 bit reservoir boundaries with 34 split-stream checks
- [x] Detect delayed WMA1 LSP and VLC audio after silent packets, with bounded reads and reservoir seek tests
- [ ] Resolve legacy WMA1 short-window VLC and noise-band packet boundaries against independently encoded streams
- [x] Portable ASF fixture checker with exact lossless source comparison, independent WMA1 samples and seek tests
- [x] Record WMA modes and require selected modes in fixtures passing profile, PCM and seek checks
- [x] Enumerate multiple installed formats per encoder profile and preserve separate generation and replay reports in the fixture checker
- [ ] Run the Windows SDK fixture generator on a Windows host and retain profile reports for encoder validation
- [x] Distinguish WMA Pro packet padding from split length prefixes and check stereo rotations across padded continuations
- [x] Check Windows WMA Pro sync flags, DRC metadata, saturated lengths, multichannel scale reuse and seeks on seven original ASF files
- [ ] Decode the 32 kHz low-rate Windows WMA Pro sample including high-frequency reconstruction
- [ ] Verify WMA Pro custom stereo matrices and frames spanning more than two packets against original encoder output
- [x] WMA Lossless signed fixed coefficients and 32-bit accumulation for high-amplitude 24-bit samples
- [x] WMA Lossless 32-bit adaptive filter accumulation and signed 16-bit weight updates at both limits
- [x] WMA Lossless seed field widths for all 16 shifts in adaptive stages and cross-channel filters
- [x] WMA Lossless wide first differences through adaptive cascades, fixed integration, WAV and ASF seeks
- [ ] Decode WMA Lossless arithmetic-coded residuals
- [x] Verify WMA Lossless prediction and seeking against six original Windows encoder outputs including 0x01a1 unprefixed frames, duplicate channels, 24-bit padding, final trims and 5.1 downmix
- [x] Experimental ten- and sixteen-pole WMA Voice comfort noise with spectral and level comparisons, trimmed durations and WAV/ASF seeks
- [x] WMA Voice type 0 comfort noise using all 840 excitation positions with long-lag correlation and frame energy checks
- [x] WMA Voice type 1 fixed-codebook speech and transitions to and from comfort noise in WAV and ASF
- [x] WMA Voice 48- and 60-bit residual spectral coding for supported modes, both interpolation tables, split packets and seek comparisons
- [x] WMA Voice adaptive Hamming modes 8 through 16 with fractional pitch, gain history and five-rate mixed-mode seeks
- [x] WMA Voice asymmetric pulse modes 3 through 7, eighth-sample pitch interpolation and transitions between adaptive modes
- [x] WMA Voice type 2 pitch-adaptive windows with all 94 offsets, fixed speech transitions and WAV/ASF seeks
- [x] WMA Voice sparse frame tables through the fourteen-bit terminal code and split comfort-noise gains
- [x] Experimental WMA Voice postfilter with twelve strengths, tilt, gain control, high-pass filtering and seek state
- [x] Calibrate fixed-speech tilt and gain smoothing and measure 24 mixed adaptive WMA Voice filter cases
- [x] Adaptive WMA Voice pitch enhancement for types 3–16, with spectral change detection and sustained speech seek checks
- [x] Type 2 pitch enhancement with 60 sustained and changing WMA Voice comparisons and mixed-window seeks
- [x] Validate WMA Voice frame counts, comfort noise phase, plain speech and enhanced output against seven Windows profiles, including repacked WAV and original ASF seeks
- [x] WMA Voice half-frame LPC analysis, pitch smoothing, spectral denoising, overlap, gain and high-pass filtering checked on seven Windows encoder profiles
- [ ] Decode embedded music in WMA Voice
- [x] WMV1 and WMV2 intra pictures in ASF with indexed seeking and optional audio
- [x] WMV1 skipped pictures and WMV2 zero-motion repeats with direct reference seeks
- [x] WMV1/2 half-pixel motion compensation, inter residuals and indexed GOP seeking
- [x] WMV2 four-tap motion interpolation, quarter offsets and block, row and column skip maps
- [x] WMV2 8×4 and 4×8 inter transforms selected per picture, macroblock or block
- [x] WMV1 and WMV2 macroblock run/level table switching
- [x] WMV1 and WMV2 directional intra AC prediction
- [x] Progressive VC-1 Simple and Main profile intra pictures in WMV3 ASF with indexed seeking
- [x] Progressive VC-1 Advanced profile intra pictures with WVC1 sequence and entry point headers in ASF
- [x] All seven VC-1 macroblock bitplane modes including differential prediction and residual strips
- [x] Fully skipped VC-1 P pictures and Advanced skipped frames with indexed reference reuse
- [x] VC-1 high-rate intra and chroma AC coefficient tables
- [x] Progressive VC-1 one-vector P pictures with small bilinear motion and 8×8 residuals
- [x] VC-1 one-vector bicubic half- and quarter-pixel luma prediction with directional rounding
- [x] VC-1 in-loop deblocking on progressive intra and supported one-vector P pictures
- [x] VC-1 intra overlap smoothing and Advanced profile conditional overlap maps
- [x] VC-1 extended one-vector motion ranges, predictor pullback and hybrid selection
- [x] VC-1 intensity compensation for skipped and moving one-vector macroblocks
- [x] Progressive VC-1 mixed and four-vector inter motion, chroma prediction and deblocking
- [x] VC-1 intra-coded macroblocks in progressive one-vector P pictures with AC prediction and overlap
- [x] VC-1 mixed intra and inter blocks in four-vector macroblocks with chroma prediction
- [x] VC-1 picture-level 8×4, 4×8 and 4×4 transforms with selective subblock filtering
- [x] VC-1 macroblock and per-block transform selection at all three quantizer ranges
- [x] VC-1 Main profile B and BI pictures, reference reordering, direct and explicit motion, fixed 8×8 residuals and reverse seeks
- [x] VC-1 Advanced progressive pictures in sequences flagged for interlaced coding (FCM=0)
- [x] Progressive VC-1 Advanced B and BI pictures, B intra macroblocks, split transforms, in-loop filtering and reverse seeks
- [x] Progressive VC-1 edge, bilevel and explicit macroblock quantizers with DC and AC predictor scaling
- [x] Interlaced VC-1 intra frames, mixed field transforms, field-aware filtering and I/I or BI/BI field pairs in either order
- [x] Fully skipped interlaced VC-1 P and B frames, P intensity changes and zero-motion B directions
- [x] Forward, backward and interpolated prediction within stationary VC-1 B fields
- [x] Direct VC-1 B/B, B/BI and BI/B field pairs with stationary references and raw or compressed prediction maps
- [x] Separate VC-1 P and B field loop filtering with split transforms and visible-line edge extension
- [x] VC-1 P/I and P/P field pairs with same- and opposite-parity reference selection and reverse seeking
- [x] Two-reference VC-1 P fields with per-macroblock reference selection, differential motion and distance-based predictor scaling
- [x] VC-1 single-reference P-field motion differences with signed vectors, parity offsets, chroma rounding and filtering
- [x] Separate VC-1 B-field residuals for stationary direct, forward, backward and interpolated macroblocks
- [x] Separate VC-1 P-field residuals with stationary prediction, including split transforms
- [x] VC-1 I/P field pairs with stationary single-reference prediction, both field orders and all eight 1-MV tables
- [x] Interlaced frame 1-MV prediction, four differential code tables, direct scaling, paired B motion vectors and field deblocking
- [x] VC-1 interlaced frame residuals with all eight CBPCY tables, field transforms, split transform scans and subblock filtering
- [x] VC-1 interlaced frame P and B two-field motion with per-field directions, interpolation and direct prediction
- [x] Four-vector VC-1 frame and field motion in interlaced P frames, including mixed neighbors and direct B references
- [x] Intra refresh in interlaced VC-1 P and B frames with directional AC prediction and mixed skipped blocks
- [x] Separate-field intra refresh in P and B fields with raw direction maps, AC prediction and loop filtering
- [x] Mixed direct and explicit B-field prediction with dominant field selection and opposite-parity ties
- [x] Nonzero B-field motion differences, independent directional predictors and reference polarity scaling
- [x] Direct B-field motion from moving I/P, P/I and P/P anchors with temporal scaling and reference polarity
- [x] Per-field intensity compensation of top, bottom and both reference fields in either order
- [x] VC-1 mixed and four-vector modes within separately coded P and B fields
- [x] Linear unencrypted DVD navigation, chapters and native direct-jump menus
- [x] DVD menu selection and chapter seeking for non-interleaved camera angles
- [x] Interleaved DVD angles with NAV-based cell selection across VOB files
- [x] Conditional DVD button jumps using playback and button registers
- [x] DVD LinkPGCN menu branches through conditional pre-commands and local registers
- [x] Authored DVD menu stills with scaled clickable button regions and text fallback
- [x] Animated DVD menu backgrounds with indexed MPEG playback, looping and clickable regions
- [x] DVD subpicture highlights with authored button colors and alpha
- [x] DVD session registers, menu activation, bounded entry and completion programs, title and chapter branching

## 0.9 — HD and 4K

- [x] HEVC 4:2:0 intra playback and seeking in Annex B, MP4 and Matroska
- [x] HEVC P/B motion compensation, weighted prediction and presentation order
- [x] HEVC default, custom and predicted scaling lists
- [x] Multiple independent HEVC slices with wavefront rows
- [x] HEVC tile scan and independent tile boundaries
- [x] HEVC rectangular and asymmetric B-picture partitions with 4×4 residuals
- [x] VP8 in IVF, WebM and Matroska
- [x] VP9 profile 0, single-reference streams with frame-parallel entropy state
- [x] VP9 segmentation and adaptive quantization
- [x] VP9 compound prediction with hidden alternate reference frames
- [x] VP9 backward probability adaptation and error-resilient context reset
- [x] VP9 profiles 1–3 with 4:2:2, 4:4:4, RGB, 10-bit and 12-bit playback
- [x] Optimize and measure 4K playback

The short software-rendered 4K Y4M tests check ordering and measure throughput. Real-time 4K at all frame rates or with compressed video remains unverified.

## 1.0 — Reliability and delivery

- [x] Windows and Linux installers
- [x] [Two continuous hours of playback](https://github.com/xTheBearx/bear-player/actions/runs/52193998520) at 1d265d2 on Ubuntu with dummy SDL output, looping the populated AVC/AAC movie. All 120 minute samples reported zero stalls. The largest sampled resident set was 77,644 KiB.
- [x] Dense 4 GiB AVC/AAC and [10 and 25 GB Y4M movies](https://github.com/xTheBearx/bear-player/actions/runs/52193902398)
- [x] 720p, 1080p and 4K at 24, 25, 30, 50, 60 and 120 fps
- [x] Thousands of random seeks and repeated pause/resume cycles
- [x] Rust allocation lifetime checks on 19 playback fixtures and Linux endurance RSS logging
- [x] Malformed and truncated inputs, deterministic image and PCM decoder fuzz tests
- [x] Indexed A/V timing measurements across AVC, HEVC, VP8, VP9, MPEG-1/2, AAC, Vorbis, Opus (SILK, CELT, hybrid and 5.1 multistream), AC-3, E-AC-3 (including adaptive hybrid transforms) and MP2
- [x] AV1 frame-edge cropping, odd dimensions and WebM/Opus and MP4/AAC flash and pulse sync tests
- [x] ASF audio and video start offsets with delayed-track seek tests
- [x] AV1 inter picture synchronization with Opus and AAC, plus WMV1/2 with WMA Standard and startup delay compensation
- [ ] Physical Windows and Linux tests

## 1.1 — Library, network and tools

- [x] Album art, video thumbnails and folder monitoring
- [x] Recent and continue-watching sections, named bookmarks
- [x] Episode identification and ordering
- [x] Custom keyboard and mouse-wheel bindings
- [x] Tray integration, SDL media keys and Linux MPRIS
- [x] Request available Windows media keys during background playback and release on focus or close
- [x] Re-register tray icons after panel or Explorer restart and retain Windows hotkey handling when the tray is unavailable
- [ ] Validate physical tray icons and global multimedia key routing
- [x] Portable storage and privacy mode
- [x] HTTP, HTTPS, internet radio and network buffer controls
- [x] Finite HLS playlists with same-origin transport stream segments
- [x] Static MPEG-DASH with fragmented MP4
- [x] RTP and RTSP audio for G.711 and linear PCM
- [x] Live HLS with adaptive switching between aligned same-resolution variants
- [x] Single-track H.264 network video via RTP and RTSP
- [x] Bounded UDP jitter buffering for audio and H.264 fragments
- [x] Simultaneous RTSP audio and video with interleaved RTCP clock alignment and receiver reports
- [x] Local discovery, UPnP AV and DLNA server browsing via HTTP
- [x] AVC frame, motion vector, macroblock and compression inspector
- [x] Synchronized side-by-side video comparison
- [x] Media integrity scan

## 1.2 — Advanced video

- [x] AV1 low-overhead OBU parsing and adaptive tile symbol decoding
- [x] AV1 IVF lossless key frames with unsplit 64×64 DC and palette blocks, inverse Walsh-Hadamard transforms and indexed seeking
- [x] AV1 4×4 to 64×64 block partitions, edge splits, directional, smooth, Paeth, filtered and chroma-from-luma prediction
- [x] AV1 128×128 superblocks, multiple tiles, separate tile groups, WebM, Matroska, MP4 and fragmented MP4
- [x] AV1 10- and 12-bit 4:2:0 lossless key frames with full-precision reconstruction
- [x] AV1 single-reference zero-motion skipped inter blocks, reference refresh and CDF inheritance
- [x] AV1 lossless intra block copy, integer displacement prediction and narrow-block palette decoding
- [x] AV1 film grain synthesis for supported pictures and key-frame tile probability inheritance
- [x] AV1 lossless inter residuals and per-block reference selection with zero motion
- [x] AV1 translational inter prediction with spatial and past-frame candidates, fixed subpixel filters and edge extension
- [x] AV1 mixed intra/inter blocks in supported single-reference pictures
- [x] AV1 local affine fitting, warped filtering and fallback motion candidates
- [x] AV1 overlapped motion prediction, switchable interpolation filters and intra/inter masked blending
- [x] AV1 quantized DC-only key frames with 32/64-pixel blocks, rectangular transforms and split transform sizes
- [x] AV1 single-tile DC picture deblocking and one CDEF strength set, including native 12-bit comparison tests
- [x] AV1 quantized luma and chroma AC coefficients, 16/32/64-point inverse DCT, 16-point inverse ADST and chroma prediction on 32/64-pixel blocks
- [x] AV1 16-pixel lossy blocks, 8-point chroma transforms, smooth, Paeth, vertical and horizontal prediction
- [x] AV1 split 8×8 luma DCT/ADST, directional angle deltas and intra edge filtering on quantized key frames
- [x] AV1 8-pixel intra blocks, quantized palettes, 4-point inverse transforms and short deblocking filters
- [x] AV1 4-pixel blocks and shared chroma, single-axis and identity transforms, rectangular intra edge extension
- [x] AV1 regional CDEF strengths and prediction-only quantized inter pictures with inherited partition probabilities and deblocking
- [x] AV1 4:1 rectangular blocks, quantized inter residuals, recursive transform partitions, mixed intra/inter modes and reference-dependent deblocking
- [x] AV1 signed frame-level quantizer offsets, including independent U and V plane indices
- [x] AV1 transform probability inheritance and 12-frame moving-pattern playback and seeking
- [x] AV1 hidden single-reference inter pictures and display of stored inter references within a temporal unit
- [x] AV1 adaptive superblock quantization on key and inter pictures
- [x] AV1 future-reference motion field projection and stationary two-reference skip prediction
- [x] AV1 moving skip-mode references with spatial and temporal pairs, fractional interpolation and averaging
- [x] AV1 explicit two-reference selection, joint motion vectors, distance weighting and difference masks
- [x] AV1 edge candidate clamping, wedge masks and lookahead comparisons at 8, 10 and 12 bits
- [x] AV1 single-tile Wiener and self-guided restoration, 128-pixel quantized blocks, narrow chroma palette stride
- [x] AV1 inherited deblocking deltas, shared and independent superblock filter adjustments
- [x] AV1 compound global motion with per-reference affine warps, fractional blending and rotation, zoom and pan comparisons
- [x] HDR tone mapping and automatic color space selection
