# Playback performance

## What changes on the desktop

The event loop advances the playhead before it draws. It schedules the
next wake-up from the next display timestamp and the current playback rate.
It uses the frame rate only when the container has no display times.
Active controls keep a short polling interval. With pictures and sound
buffered, the loop can wait a full 30 fps interval between draws. The
decoder still runs off the display thread.

Audio remains the clock for a video with sound. SDL consumes a block of
audio at a time. The picture clock smooths those steps without moving
past the consumed samples. When the device stalls the clock stops, and
the existing recovery path can switch to silent playback. A seek or a
change of speed calculates a new deadline on the next cycle.

Opening a movie already produces its first picture. During software RGB
playback the decoder can start the packets needed for picture two while
delivering picture one. It retains the normal limits on in-flight work.
The initial file probe, single-thread decoding and hardware paths do not
use this extra lookahead. A first picture and the start of motion can
therefore have different timings.

## Where the CPU work goes

Sampling the original release-mode decoder on the 1080p30 clips put
118 of 602 H.264 samples, 115 of 823 HEVC samples and 54 of 549 VP9
samples in the AVX color converter. The HEVC prediction copy routine
accounted for another 126 HEVC samples. These short profiles guided
the work below. They measure where the decoder spent CPU time, and
exclude desktop rendering and audio output.

- AVX2 systems convert 16 pixels per iteration in the limited-range
  BT.601 4:2:0 path. The scalar tail covers odd widths. The integer
  arithmetic preserves clipping and rounding at both ends of the range.
- Whole-pixel HEVC predictions use fixed-width copies for common blocks.
  Fractional interpolation and reference ordering are unchanged.
- During an isolated decoder write the source pixels remain valid until
  the message finishes. The worker can borrow them. A queued in-process
  picture needs independent storage, and shared GPU surfaces retain
  their own lifetime. The receiver validates the same message format.
- The software scaler reuses row and column positions until either size
  changes. Each new frame supplies its own pixels. Texture pitch can be
  larger than the visible row.

## How to compare builds

Use the same local files, player window size, audio output and video
driver. Rotate launch order and discard the first run for each file.
Report these measurements separately.

1. Time from a fresh process launch to its first window, first sound or
   first visible picture. A mapped window may still be loading controls.
2. Time to the second distinct picture and how long the first one stayed
   visible. Take each median separately.
3. Visible pictures per second and the distribution of intervals between
   them. At 30 fps a picture normally lasts about 33.3 ms. A long interval
   alone does not prove a dropped frame.
4. CPU time for the player and decoder processes together. One logical
   processor at full use is 100%.

For a decoder-only reference run the following from the repository root.

```sh
cargo run --locked --release --example benchmark -- path/to/video.mp4
```

The benchmark decodes without the desktop clock. Its throughput is not
the number of pictures that actually appear on a monitor. Verify the GPU
separately with the [hardware benchmark](../tests/gpu_benchmark.py).
Only use files you trust with a decoder example. The desktop continues
to use isolated software decoding by default.

## Regression checks

```sh
export SDL_AUDIODRIVER=dummy SDL_VIDEODRIVER=dummy
cargo test --locked --lib opening_lookahead
cargo test --locked --lib color::rows
cargo test --locked --lib integer_predictions
cargo test --locked --bin bear-player -- pacing:: picture_clock
cargo test --locked --bin bear-player -- borrowed_video worker_borrows
cargo test --locked --bin bear-player -- scale_cache scaled_rows
python3 tests/local.py "isolated playback" synchronization
```

The tests use explicit media times, pixel comparisons, decoder messages
and seek sequences. They do not depend on a particular host reaching a
fixed wall-clock speed.

## Linux desktop measurements on 2027-01-01

The baseline was the published v0.6.8 Debian package at `407689a`.
The updated build used Rust 1.93.0, release optimization and `own-sdl`.
Both used the same nine local synthetic files with warm filesystem caches.
VLC 3.0.24 and mpv 0.40.0 ran again with the updated player. Both sessions
used a Debian 13 x86-64 host with nine logical AMD EPYC CPUs, Xvfb,
approximately 800 by 450 video areas and a PulseAudio monitor. All three
players used software playback. The 4K label describes the input.

Each session had 240 fresh launches. For each player and workload, one
warm-up preceded seven measured launches with rotating player order.
Three runs per video continued through a five-second playback sample
starting half a second after the first picture. A screen sampler read
frame numbers about every 2 ms. Scheduling delays can hide short frames.
The updated session recorded 63 extended runs with increasing frame IDs.

| Measurement | v0.6.8 | Updated | VLC | mpv |
| --- | ---: | ---: | ---: | ---: |
| Empty window, ms | 68.2 | 46.7 | 99.4 | 82.1 |
| MP3 first sound, ms | 128.7 | 106.9 | 117.5 | 113.6 |
| FLAC first sound, ms | 132.8 | 119.3 | 183.9 | 112.9 |
| First video picture, ms | 178.9 | 147.2 | 216.0 | 164.9 |
| Second video picture, ms | 273.6 | 228.3 | 249.1 | 196.4 |
| CPU, % of one core | 105.8 | 81.5 | 37.6 | 41.9 |
| 30 fps intervals over 40 ms | 13.60% | 3.79% | 1.35% | 1.35% |
| 4K HEVC opening hold, ms | 350.7 | 229.5 | 34.6 | 35.3 |
| 4K HEVC visible fps | 30.0 | 29.4 | 30.0 | 30.0 |

First-picture medians pool 49 starts per player. Second-picture and CPU
medians pool 21 extended trials each. The long-gap rate counts complete
intervals across six 30 fps sources. Bear had 101 long gaps in 2,667
intervals, down from 364 in 2,677. The longest sampler delay reached
128 ms during a VLC trial. These gaps cannot identify decoder drops.

The updated player showed the first picture fastest overall. Motion
started sooner in mpv. For 4K HEVC, the updated player reached its
second picture at 475 ms, compared with 611 ms before, 344 ms in VLC
and 278 ms in mpv. It used about 2.5 CPU cores on this clip. These
measurements describe short software runs on this host. They cannot
predict full-resolution GPU playback or cold launches on Windows.

### Session variation

Three results shifted in an additional check alternating the old and
updated Bear builds on the same host. There were four measured starts per
build and clip, after one excluded warm-up. This separate check does not
change the three-player results above.

| Measurement | Main run, old to new | Alternating, old to new |
| --- | ---: | ---: |
| 720p H.264 second picture, ms | 222 to 342 | 185 to 147 |
| 1080p60 H.264 CPU, % | 150 to 165 | 166 to 150 |
| 4K HEVC visible fps | 30.0 to 29.4 | 29.5 to 29.8 |

The direction changed in every row, so these three differences are
inconclusive. The 4K opening hold fell in both comparisons. The alternating
run measured 311 ms before and 238 ms after the changes.

In one follow-up 720p run the screen reader saw frame IDs 13, 15, 14, 15
around a 96 ms sampling delay. Its startup and CPU measurements remain
in the data. Its uncertain frame intervals and rate are excluded. Eight
additional starts requiring consistent IDs across three scan lines showed
no reversal. The single reading does not establish its cause.

### Local verification

The benchmark build used the source tree
`703412bbb26e9c1df8950b1f4640363610d81b74` under `src/`.
The native debug and release runs each passed 1,073 tests with 31 ignored
entries. The local checks also passed seven isolated playback tests,
353 codec comparisons, 111 lossless comparisons, 100 repairs and 30
quick-start cases. There were no faults in 3,000 damaged-file trials.
The source standard, Clippy, rustfmt, API docs and code map passed.

The Windows x64 targets and Linux ARM64 library were cross-checked with
Cargo. The host had no hardware decoder. The hardware benchmark returned
status 2 with no devices, and the fallback check reported zero pictures
decoded by a card. No hardware rate was recorded. Native Windows tests,
Docker packaging, private D-Bus tests and LLVM coverage were outside this
run.
