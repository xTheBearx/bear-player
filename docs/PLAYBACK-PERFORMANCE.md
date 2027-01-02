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

## Reducing desktop CPU use

1. Check for new pictures, seek generations, input, window events and
   visible state changes before painting. Keep polling the decoder, audio
   and controls. During playback, update progress at least every 100 ms
   when no picture arrives. Spectrum updates use a 33 ms deadline. An
   otherwise quiet window refreshes after one second for background
   changes. Interaction, transitions and active accessibility can request
   more frequent updates.
2. Keep control text textures on the renderer that created them. Retain
   at most 192 entries and 8 MiB of pixel data. Recreate the cache on
   renderer reset. Opaque fills avoid alpha blending. An explicit software
   renderer on local Linux X11 can use SDL's native framebuffer when the
   user has left the framebuffer hint unset.
3. When **both** source dimensions exceed twice the corresponding target
   dimensions, the software renderer can request tagged 8-bit 4:2:0
   planes. It converts the selected samples directly into a pitched RGB
   texture. Geometry changes, comparisons and effects can still require
   RGB. Resizing rechecks the target size before upload.
4. Whole-sample H.264 motion avoids unnecessary padding. Eligible HEVC
   predictions copy the reference directly. HEVC packs visible samples
   in batches and VP9 reuses sums across the wide deblocking filter.
   Decoded samples must match the reference, including at borders.
5. The desktop requests block grids only with the frame inspector open.
   Pressing F10 on a seekable movie refreshes the current picture through
   the decoder. Switching overlays reuses the data. Live video picks up
   the request on subsequent pictures. The initial library probe can still
   construct the first grid. The worker omits it on ordinary delivery.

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

## Pre-release redraw checks

Run on the exact release build. Compare with the last release using the
same display size, drivers, media and settings. Record the commit, commands,
environment, startup, peak memory, CPU time including workers, actual
presentations, displayed frame numbers and response times. Use at least
three repetitions. Exercise software and available hardware paths.
Keep raw results and any skipped checks with the release test log.

```sh
cargo test --locked --release --bin bear-player -- redraw_tests redraw:: ui_type::cache
cargo test --locked --release --bin bear-player -- software_planes scaled_rows
cargo test --locked --release --lib -- sampled_rgb inspection_can_rebuild
python3 tests/local.py "isolated playback" matrix synchronization restless
```

- After controls settle, observe an empty window and a paused video for
  ten seconds each. With no active overlays, jobs or accessibility client,
  allow at most one background refresh per second plus one boundary
  refresh. The paused frame must stay fixed. Also check audio-only playback
  with the spectrum off and on. Count actual presentations or window
  updates separately from CPU samples.
- Play 30 and 60 fps clips and a variable-rate source. Verify the displayed
  sequence and compare gaps and duplicate draws with the baseline. Check
  subtitles, progress, hover feedback and fading volume indicators. A
  lower CPU figure with missing pictures is a failed optimization.
- Seek while paused. Verify the old picture stays until the requested one
  is ready. Toggle F10, resume, resize, expose, minimize, restore and switch
  focus away and back. Each event must invalidate the next draw and
  controls must respond without waiting for the background refresh.
  Reset the renderer and check for stale labels and textures. Let the
  window settle again and repeat the quiet-window count.
- Investigate repeatable regressions against the program's performance
  limits. Resolve failures and rerun the affected checks before tagging.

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

## Desktop CPU follow-up on 2027-01-01

The previous build was `3eb17ae`. This run used the same 1280 × 720
Xvfb screen, a software renderer, PulseAudio and numbered local clips.
Bear Player used Rust 1.93.0 with `own-sdl`, a 1104 × 680 window and
the isolated decoder. The players displayed video at about 800 × 450.
VLC used XCB X11 and mpv used X11, with hardware decoding off. The TCP
display did not use Bear Player's local X11 framebuffer shortcut.

The table gives median CPU as a percentage of one logical CPU. Each
of the 108 launches contributed four seconds starting 0.9 seconds after
the first picture, audio signal or idle window. Pause was requested
0.48 seconds after the first picture. The counters cover user and system CPU for
the desktop and its children. They exclude Xvfb, the monitor and the
sound server. A zero can mean no new CPU tick in the sample.

| Workload | Previous | Updated | VLC 3.0.24 | mpv 0.40.0 |
|---|---:|---:|---:|---:|
| Empty window | 67.0 | 6.5 | 0.0 | 0.0 |
| Paused H.264 1080p | 59.8 | 6.5 | 5.5 | 0.0 |
| FLAC audio | 66.1 | 13.5 | 1.8 | 2.0 |
| H.264 720p30 | 56.0 | 47.8 | 15.7 | 23.5 |
| H.264 1080p30 | 79.3 | 62.5 | 28.0 | 34.3 |
| H.264 1080p60 | 152.8 | 119.8 | 48.5 | 65.3 |
| HEVC 1080p30 | 87.7 | 77.3 | 39.5 | 43.2 |
| HEVC 2160p30 | 240.3 | 198.8 | 106.3 | 126.1 |
| VP9 1080p30 | 83.0 | 75.5 | 31.5 | 38.2 |

Each workload ran three times. The previous build, VLC and mpv rotated
within the reference session. The updated build ran in a later session
on the same host. CPU use fell most when the image was unchanged. Video
CPU use remained higher than both other players. On H.264 1080p30 the
parent's read volume, including worker traffic, fell from 190.3 to
93.1 MB/s. On 4K HEVC it fell from 762.3 to 367.8 MB/s. These figures
include all file descriptors and do not measure physical storage speed.

The screen sampler saw 2,508 distinct picture changes across the 18
active video runs of each Bear Player build. The updated build showed
a median 59.5 fps on 1080p60 and 29.5 fps on 2160p30, compared with
60.0 and 29.8 fps previously. One updated 4K trial skipped a frame
number in the observations. The screen sampler can miss short frames.

### Redraw and output verification

Three additional paired runs observed real window changes with XDamage.
Multiple writes can share one notification. The separate SDL tests counted
actual presentations. After 1.65 seconds to settle, the median over ten
seconds went from 593 to 10 window changes when idle and from 611 to 10
when paused. Every paused run held one picture. The updated window
reported about 29.8 and 60.0 changes per second during 30 and 60 fps
video. FLAC went from 60.0 to 8.9 changes per second.

All three updated runs restored the paused picture after exposure,
unmapping and remapping the window, and resizing. Median time to the
picture was 35 ms after exposure and 30 ms after resizing back. After
switching keyboard focus away and back, a five-second seek while paused
showed the target in 142 ms and playback resumed in 74 ms. These tests
used a virtual X server. Native Windows, a physical GPU and desktop
compositor behavior need separate measurements.

The two builds produced identical hashes over the first 135 decoded
pictures of each of six clips, covering 810 pictures. A separate check
alternated inspection on and off four times per file. With inspection
off, the decoder generated zero steady-state block entries instead of
8,160 per H.264 1080p frame and 32,400 per 4K HEVC frame. Decoder CPU
time per picture was within run variation in both cases. The measurable
benefit here was avoiding allocation and transfer of the grids.

### Alternating the builds

To follow up on the 4K observation, we alternated both builds for three
five-second trials per clip with a 1.5 ms sampler sleep instead of 4 ms.
None of the twelve follow-up runs had a missing frame number between
observations. The largest gap is the median of the three trial maxima.

| Video | Build | CPU % | Visible fps | Largest gap |
|---|---|---:|---:|---:|
| H.264 1080p60 | Previous | 151.6 | 59.4 | 106.6 ms |
| H.264 1080p60 | Updated | 129.6 | 59.4 | 85.8 ms |
| HEVC 2160p30 | Previous | 234.4 | 29.6 | 113.6 ms |
| HEVC 2160p30 | Updated | 200.4 | 29.8 | 80.4 ms |

Both sessions showed lower CPU use in the updated build. The size of the
gain varied. Short virtual-display trials cannot establish smooth delivery
on a physical monitor or rule out occasional stalls.
