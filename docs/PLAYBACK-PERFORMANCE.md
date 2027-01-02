# Playback performance

## What changes on the desktop

The event loop advances the playhead before it draws. It schedules the
next wake-up from the next display timestamp and the current playback rate.
It uses the frame rate only when the container has no display times.
Input wakes the loop before its timeout. With pictures and sound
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

1. Wait for the first SDL event or the next deadline, then deliver that
   event and drain queued input in order. The next video timestamp takes
   precedence over a control refresh. Update controls at the next frame
   after 100 ms, or after 200 ms for ordinary audio progress. The spectrum
   uses a 33 ms target. Input, transitions, jobs and accessibility can
   request more frequent updates. A settled empty or paused window
   has no periodic redraw. A notification only triggers a redraw when
   it changes something visible.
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

## What can be reused safely

The SDL2 software renderer draws into the window surface. Between control
updates, a new picture can update just the film rectangle. Clear that
region first to remove old captions and letterboxing. Keep the surrounding
pixels, playlist targets and button geometry. An event, changed controls,
active overlay, Cinema playlist, different layout or renderer reset
requires a full draw. Accelerated renderers continue to repaint the full
back buffer. A compositor can still copy more than the submitted area.

The desktop sleeps in SDL until input, an external event or the earliest
scheduled deadline. Workers deliver their results before posting an SDL
event. Concurrent notifications can share that event. The driver clears
the pending flag before draining results so a late reply can wake it
again. The private event carries no payload. A completed settings write
can wake the driver without repainting the window.

Timed work includes progress animation, hover previews, image detail,
volume and status expiry, recovery checkpoints and closing a paused
audio device after 30 seconds. Windows runs its move and resize timer
only during playback. The diagnostic observer and system appearance
worker can still wake independently. A watched folder uses native
change notifications where available.

Pending video and comparison frames can require a 4 ms retry.
For audio-only playback, schedule a refill halfway through
the remaining queue, within 4–40 ms. Opening a device menu enumerates
devices without starting playback. Resolve saved channel preferences
when the first audio track needs a device. Only pause or resume on a
state change. Switching to silent media releases the previous queue.

An isolated movie can retain one retired buffer of at most 24 MiB in
the parent. The relay takes ownership before reading the next picture.
An equal-length message must overwrite the whole buffer. Changed lengths
use fresh storage. The per-picture cap, plane tags, renderer compatibility
and depth checks still apply. A seek clears the spare. Photos, GPU leases
and local decoding do not use this pool. Buffer reuse saves allocations
while the process boundary still requires the same bytes on the wire.

H.264 uses SSSE3 for eligible eight-wide 8-bit chroma and SSE2 to pack
nonzero block flags on x86-64. HEVC compares bands in parallel with
wraparound at band 31 and saturating clipping. VP9 skips smoothing and
writeback when all eight lanes are constant over the filter's support.
The HEVC and VP9 paths use runtime AVX2 dispatch where supported. Check
the baseline path and changed lanes against the literal calculations.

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
cargo test --locked --lib -- chroma_matches_literal luma_mask_tracks
cargo test --locked --lib -- band_lanes vp9::deblock
cargo test --locked --bin bear-player -- reused_frames only_retired
cargo test --locked --bin bear-player -- quiet_windows tests::transport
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
  ten seconds each. With no input, exposure, animation or visible change,
  require **zero** extra presentations in every run. The paused frame
  must stay fixed. Repeat with a connected, inactive accessibility client.
  Count window updates separately from CPU samples and worker wakeups.
  Also check audio-only playback with the spectrum off and on.
- Wake the player with a completed job, a file added to a watched folder,
  an accessibility request and a desktop command. Confirm the result
  appears without moving the pointer. Check that bursts preserve every
  result, cancelled work stays cancelled and quiet writes cause no draw.
  Close the player during a folder watch and while a worker is running.
- Play 30 and 60 fps clips and a variable-rate source. Verify the displayed
  sequence and compare gaps and duplicate draws with the baseline. Check
  subtitles, progress, hover feedback and fading volume indicators. A
  lower CPU figure with missing pictures is a failed optimization.
- With the software renderer, hold the video size fixed and check that
  consecutive frames leave the header and its hit targets unchanged.
  Open the Cinema playlist and verify it stays above every video frame.
  Compare the idle window with audio playback, a silent video after
  audio, and a pause on each side of the 30-second device timeout.
- Seek while paused. Verify the old picture stays until the requested one
  is ready. Toggle F10, resume, resize, expose, minimize, restore and switch
  focus away and back. Each event must invalidate the next draw and
  controls must respond without a periodic refresh.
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

## Measuring the five playback changes on 2027-01-01

The prior build was `a27b385`. The updated build used the `src` tree
`6a90f74e256aa0ab0a03f6a1184a078763161533`. Both ran with isolated
decoding and bundled SDL. Build each version with the same Rust 1.93.0
toolchain.

```sh
cargo build --locked --release --features own-sdl --bin bear-player
```

The comparison ran on Debian 13 x86-64 with nine logical AMD EPYC CPUs.
The 1280 × 720 Xvfb display used TCP, so the local X11 framebuffer
shortcut was inactive. Each player showed about 800 × 450 software video
with PulseAudio. Bear's 1104 × 680 window included its playlist. VLC used
Qt and XCB X11. mpv used X11 with on-screen controls disabled.

Each value is median CPU over three trials, with 100% equal to one
logical CPU. The counter includes user and system time for the player and
children. It excludes the monitor, display and audio servers. Each
three-second sample started 0.9 seconds after the first window, sound or
numbered picture. The pause key was sent after 0.48 seconds of video.
Zero indicates no measurable tick in the sample.

| Workload | Prior | Updated | VLC 3.0.24 | mpv 0.40.0 |
|---|---:|---:|---:|---:|
| Empty window | 5.3 | 1.3 | 0.0 | 0.0 |
| Paused H.264 1080p | 9.3 | 10.0 | 7.0 | 0.0 |
| FLAC | 12.7 | 9.7 | 1.3 | 2.0 |
| MP3 | 13.4 | 9.4 | 2.3 | 3.3 |
| H.264 720p30 | 60.3 | 51.7 | 17.2 | 25.0 |
| H.264 1080p30 | 75.9 | 74.3 | 33.3 | 34.0 |
| H.264 1080p60 | 134.7 | 144.8 | 50.6 | 66.7 |
| HEVC 1080p30 | 86.9 | 83.7 | 39.7 | 48.7 |
| HEVC 2160p30 | 210.9 | 214.4 | 121.2 | 131.9 |
| VP9 1080p30 | 85.0 | 85.7 | 36.7 | 46.0 |

We rotated launch order and excluded one warm-up per player and workload.
Four samples in the first round failed the duration or continuous output
checks on VP9 and 4K HEVC. We kept that round separately and repeated
all 40 launches. The table uses 120 validated launches.

The biggest savings appeared in the empty window and during audio.
For FLAC, the desktop process wrote 14.7 MB/s across all file descriptors,
down from 28.1 MB/s. Video traffic changed little. H.264 1080p60 still
produced about 182 MB/s of writes. A smaller SDL update can still result
in a full transfer through a software display backend. The paused CPU
ranges overlapped at 8.3–11.7% before and 9.0–11.2% after the changes.

The screen sampler observed 1,863 frame changes before and 1,853 after.
Neither Bear build skipped or reversed a number within a measured
interval. Both had one 60 fps trial below 95% of nominal, at 55.4 and
57.0 fps respectively. Median H.264 1080p60 rates were 58.4 fps for both
builds. Median 4K HEVC fell from 29.7 to 29.0 fps. Consecutive numbers
alone do not establish smooth delivery.

### Longer alternating trials

We alternated the Bear builds for three more five-second measurements
per clip, with a 1.5 ms sampler sleep instead of 4 ms. The gap column
is the median of the three maximum intervals between picture changes.

| Video | Build | CPU % | Visible fps | Gap |
|---|---|---:|---:|---:|
| H.264 1080p60 | Prior | 144.8 | 58.4 | 109.1 ms |
| H.264 1080p60 | Updated | 140.5 | 58.4 | 94.4 ms |
| HEVC 2160p30 | Prior | 203.8 | 29.6 | 94.6 ms |
| HEVC 2160p30 | Updated | 215.2 | 29.2 | 90.8 ms |

The direction of the H.264 CPU change reversed. Both builds showed 876
changes in the longer H.264 trials. In one updated trial the sampler
saw 80 then 82 about 12.6 ms apart. A missed observation and a dropped
picture are both possible. All other measured intervals in this check
had consecutive numbers. Median 4K CPU increased in both comparisons,
though the five-second ranges overlapped. VLC and mpv still used less
CPU on every measured video workload in the four-player comparison.

### Window updates and recovery

We counted XDamage notifications in 30 separate launches, three per
build and workload. A notification can combine several writes. After
1.65 seconds to settle, both builds produced a median ten changes per
ten seconds while idle and while paused. Every pause held one picture.
The new build used 5.3% CPU during the settled pause versus 4.3% before.
This differs from the main sample, which started soon after the pause.

During FLAC playback the median rate fell from 8.9 to 4.9 updates per
second. With H.264 it went from 30.1 to 29.8 at 30 fps and stayed at
59.7 at 60 fps. CPU during these separate H.264 checks varied widely.
At 30 fps the median rose from 61.2% to 75.1%, and at 60 fps it rose
from 127.3% to 138.1%. These results do not establish a general video
CPU improvement.

The new build restored the paused picture in all three trials. Median
time was 26 ms after exposure, 232 ms across unmap and remap including
220 ms deliberately hidden, and 16 ms after restoring the window size.
After a focus change, a paused seek took 116 ms and resume took 41 ms.

### Local checks for these changes

The debug and release suites each passed 1,100 tests with 33 ignored by
default. Eight isolated playback tests passed separately. The two builds
matched across 128 decoder comparisons and all 810 pictures in the
ordered comparison of six clips. The local media tests passed 353 codec
cases, 111 lossless comparisons, 100 repairs and 30 quick starts.
There were no faults in 3,000 damaged-file trials.

We repeated tests affected by host limits, including regenerating
incomplete media in a larger temporary directory. All 16 playback
stress cases, including 4K60 HEVC, passed together with the standard
fixture settings on the final run. The benchmark clips were unchanged.
Playback synchronization, network, partial files, desktop interaction,
188 Python tests, the code map, API docs, formatting, Clippy and source
checks passed.

Windows x64 and Linux ARM64 received compile checks only. The measurements
do not cover physical displays or hardware decoding. Native Windows,
Docker packaging, private D-Bus, the extended WMA trace suite, long
soak tests and LLVM coverage were outside this run.

## Idle and paused desktop checks on 2027-01-02

Compared the main branch at `b9faac8` with the updated source tree
`5cd4c7ed1af382ad806ca1954de069f76844025a`. Both Bear builds used
Rust 1.93.0 and `cargo build --locked --release --features own-sdl`.
The Linux host used software rendering, Xvfb at 1280 × 720 and a
PulseAudio null sink. No hardware decode or physical display was used.

Each number is the median of three fresh launches, rotating player order.
Each ten-second sample started after a 2.7-second settling period.
The paused test first verified moving 1080p30 H.264 video, pressed Space
and checked that the numbered frame held without sound. Percentages sum
per-thread Linux scheduler time across the player and its children.
One logical CPU is 100%. Display and audio servers are separate.
Very short-lived threads between samples can escape this measurement.

| Player | Empty window | Paused video |
|---|---:|---:|
| Bear Player before | 0.949% | 5.026% |
| Bear Player after | 0.016% | 2.629% |
| VLC 3.0.24 | Under 0.001% | 5.106% |
| mpv 0.40.0 | 0.005% | 0.017% |

Empty-window CPU fell 98.3% and short-pause CPU fell 47.7%.
The updated SDL main thread accumulated no measured CPU time in either
state. Background diagnostics and the heartbeat still ran. During a short
pause, SDL audio and PulseAudio threads accounted for about 97% of
the process tree's CPU time. In one separate ten-second check starting
32 seconds after pausing, the audio device had closed and CPU averaged
0.118%. On resume, the monitor detected sound in 20 ms
and a changing frame in 61 ms. These figures depend on the audio backend.

In separate XDamage tests, both the empty window and paused video went
from ten updates to zero in every ten-second trial after settling.
Exposure, restore, resize, focus changes, paused seeking and resume
worked in all three trials. A zero count means no observed window damage.
Multiple updates can share one XDamage observation.

The same checks included brief active playback samples. These medians
use process CPU ticks over 3.25 seconds. The results varied and do not
establish a general improvement during playback.

| Active case | Before | After | Updates/s after |
|---|---:|---:|---:|
| FLAC | 9.49% | 10.74% | 4.901 |
| H.264 1080p30 | 77.82% | 75.06% | 29.842 |
| H.264 1080p60 | 140.31% | 144.87% | 59.069 |

VLC reported X11 shared-memory errors on this virtual display and
continued drawing the paused picture. Its paused result is specific
to this software output configuration. The numbers do not predict
performance on a native Windows desktop or a GPU.
