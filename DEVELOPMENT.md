# Bear Player developer guide

For downloads and everyday use, see the [Bear Player user guide](README.md). For supported file types, see the [playback table](docs/DECODERS.md#playback).

[Build and run](#build-and-run) · [Verification](#verification) · [Packages](#packages) · [Releases](#tagged-releases) · [Technical reference](#technical-reference)

The repository contains the software decoders, container and playlist readers, and caption timing code. SDL2 handles windows, events, presentation and PCM output. The desktop rasterizer uses [bundled Inter and JetBrains Mono](data/fonts/README.md). AccessKit publishes the control tree to Windows UI Automation and Linux AT-SPI. Linux media controls use zbus. See the [implementation checklist](docs/ROADMAP.md), [decoder limits and verification](docs/DECODERS.md) and [format research](docs/STANDARDS.md).

See the [task and source map](docs/CODE-MAP.md) to locate an implementation.
Read the [contributor instructions](AGENTS.md) before dividing up work.
The [quality guide](docs/QUALITY.md) covers the Bear Design revision,
how to run the checks and how to interpret the strict and historical reports.

For codec changes, [compare the output](docs/QUALITY.md#comparing-results)
against a build made before editing. Preserve a separate survey binary.
The regression matrix checks complete files, short headers, truncated
payloads and damaged data. A comparison includes both the media output
and whether the decoder accepted the input.

The public network reader now returns `Source::Live(Box<Media>)` for a
live stream. Call methods through the box as usual. If a consumer takes
ownership of the `Media` itself, pass `*media` from the live match arm.
File sources keep their existing representation.

## Build and run

Use 64-bit Rust 1.93 or newer with Cargo. Run commands from the repository root. The test and packaging scripts expect Cargo's default `target/` directory.

| Platform | Requirements | Release executable |
|---|---|---|
| Windows | MSVC Rust toolchain, Visual Studio C++ Build Tools and CMake 3.31 on `PATH`. Cargo builds SDL2 from source. File dialogs use Windows PowerShell and Windows Forms. | `target/release/bear-player.exe` |
| Debian, Ubuntu or Mint | `build-essential`, `libsdl2-dev`, `fonts-dejavu-core` and either `zenity` or `kdialog` for file dialogs. | `target/release/bear-player` |

```sh
cargo build --release --locked
cargo run --release -- "clip.avi" "album.m3u8"
```

The player can start without a sound device. It uses the first one connected later. The interface uses Segoe UI on Windows and the first available font from Inter, Noto Sans and DejaVu Sans on Linux. Set `BEAR_FONT` to another TrueType font path to override this choice.

Use `cargo run --example details -- FILE` to print the same information as the **Details** panel.

## Verification

See [playback performance](docs/PLAYBACK-PERFORMANCE.md) for video timing,
decoder checks and CPU measurements.

Before a release tag, run the [redraw and performance checks](docs/PLAYBACK-PERFORMANCE.md#pre-release-redraw-checks)
on the candidate. Record both presentations and CPU use with the local results.

Start with the quick check or run the full suite locally. Use Python 3.11+
and complete the [checker setup](docs/QUALITY.md#setup) for the full run.
The quick check includes code-map freshness and the seeded PCM comparison.
The full run checks the source standard and Clippy, including test targets.
Clippy uses the reviewed Rust 1.101.0 toolchain independently of the default
build compiler. Run `rustup toolchain install 1.101.0 --profile minimal -c clippy`
once. The local gate requires Rust 1.93.0 for debug and release tests.

```sh
python3 tests/local.py --quick
python3 tests/local.py
```

The quick check covers formatting, unit tests, release builds and selected
file checks. The full suite adds FFmpeg comparisons, an ARM64 check,
a Windows build with mingw-w64, Windows tests under Wine and a Rust
[coverage check](docs/COVERAGE.md). On main, set `BEAR_COVERAGE_BASE`
to the revision before the changes. A missing prerequisite leaves its
check incomplete and the run exits unsuccessfully.

Use `python3 tests/local.py --list` to list checks or `python3 tests/local.py windows` to run a subset. Each step writes its output to `target/local`.

The quality tests discover the Python regressions under `tests/test_*.py`.
Run them directly with `python3 -m unittest discover -s tests -p 'test_*.py'`.

The steps can also be run directly. Set `SDL_AUDIODRIVER=dummy` to exercise transport without speakers. The transport test covers SDL file and text drops, the output menu, delayed caption reads, bookmarks and queue switching. It also checks the track details and playback clock after every crossfade setting.

On Windows, play a film and open **Audio → Output and channels**. Switch away with Alt+Tab, connect or disconnect an unused audio device and switch back. Check that the menu updates, the window responds and playback continues while moving and resizing it. Drop one file and then several files from Explorer and check the queue for each file.

```sh
cargo test --locked
python tests/matrix.py
python tests/channels.py
python tests/stumble.py
python tests/quick.py
python tests/restless.py
python tests/codecs.py
```

Python integration tests require FFmpeg with libx264 and MP3 encoding available. `tests/matrix.py` checks wrapper and codec combinations. `tests/codecs.py` compares decoded samples and frames with an independent decoder and tests random access. FFmpeg is a test tool only.

Codec cases live in `tests/codec_cases/`. The runner builds tracing examples
under `target/codec-checks/` so a normal release build cannot replace the
decoder during a comparison. Run the cases through `tests/codecs.py` because
later cases consume streams made by earlier ones. See the
[WMA table guide](docs/WMA-TABLES.md) for coefficient checks.

`tests/quick.py` compares films that start before they have been read completely with a complete reading, picture by picture, for each container that can do so. `tests/stumble.py` checks for stalls during delayed playback of intact and damaged Matroska files. `tests/restless.py` exercises menus and application switching, checking that the window stays responsive and playback continues.

Run `python3 tests/restless.py --first 3 --seeds 1` to repeat the GUI
scenario that selected **File → Scan before playback**. The driver exercises
the toggle and restores the test session's initial setting before reopening
its generated clip. This keeps the playback check independent of ClamAV.
The installed player still blocks a file if a requested scan cannot run.

The focus test also restores its generated film after random queue edits.
It clicks **Discard changes** only for its own temporary queue when
replacing the film or confirming shutdown. The random clicks avoid Quit.
The driver sends the quit event explicitly and waits for shutdown.
The window must continue to respond and the film must
advance both the playback clock and the displayed frame after focus returns.
Use `python3 tests/restless.py --first 6 --seeds 1` to exercise the
transport after clicking a slider.

Run `python3 tests/network.py` for local HTTPS, HLS, RTSP and RTP playback.
The driver builds the test executable once before starting any playback
deadlines. The UDP sender repeats a short clip so a late listener can receive the next
complete keyframe. Sequence numbers and the 90 kHz timestamp continue across
repetitions, including wraparound. The fixture still drops and reorders
packets. `tests/test_rtp_video.py` checks those properties without a socket.

Run `python tests/av1_matrix.py --full` for 36 generated AV1 sequences with and without encoder lookahead. This optional test needs FFmpeg with libaom and 8-, 10- and 12-bit encoding. It compares 720 displayed frames and checks indexed seeking. Omit `--full` for the 160×120 subset. Use `--full --delta-lf` for 18 five-frame sequences with adaptive quantization and superblock deblocking adjustments. Use `--motion` for rotation, zoom and pan playback and seek tests.

### Photo playback and export

Cargo builds the Rust photo readers with the application. Heifer supplies
WebP, HEIC / HEIF, AVIF, PNG / APNG and TIFF. The HEIF property reader
prevents a second EXIF rotation. JPEG XL uses jxl-oxide, and ICO and TGA
use the corresponding image crate features. The png crate streams RGBA
exports. No additional native codec installation is needed.

```sh
cargo test --locked --test photos
cargo test --locked --lib photos::
cargo test --locked --lib png::
SDL_AUDIODRIVER=dummy SDL_VIDEODRIVER=dummy cargo test --locked --bin bear-player tests::transport
python3 tests/local.py "isolated playback"
```

The [synthetic fixtures](tests/photos/README.md) check dimensions, sample
values, frame delays, EXIF transforms and disposal without a network or
installed encoders. The Linux worker test also seeks backward through each
sequence and compares the RGB, alpha and deep samples. See the
[standalone image limits](docs/DECODERS.md#standalone-images).

For a desktop check, open a transparent picture. Select a different
**Image → Background**,
zoom over an edge with **Ctrl** and the wheel, drag, then press **Ctrl+0**.
Switch to a timed animation and check that the timeline returns. Save a
deep or transparent image with **F8** and reopen it to check that its samples
and alpha survive without the selected background.

### Menu and dialog checks

Use a side menu for a single value. Add its choices and current value in
`src/desktop/choices.rs`. A row carries the actual choice index even when
some entries are unavailable. Selecting the current value should leave the
playback clock and slideshow timer alone. Keep the parent visible, preserve
its scroll offset and route existing shortcuts to the same settings.

Use a dialog to preview related changes. Caption appearance and Preferences
edit a draft. The equalizer takes a snapshot before changing the active
audio filters. Cancel, Escape and dismissal restore the previous settings.
Only Apply accepts the preview. Keep actions local to the active dialog
and ensure a stale hit from a previous frame cannot approve a new prompt.

Run the focused checks from the repository root on Linux.

```sh
SDL_AUDIODRIVER=dummy SDL_VIDEODRIVER=dummy \
  cargo test --locked --bin bear-player -- \
  desktop::cascade desktop::choices desktop::view::flyout \
  desktop::captions desktop::preferences tests::transport
```

The transport test draws SDL controls and uses their hit targets. It
covers pointer travel into side menus, independent scrolling, keyboard
selection, changing device lists, repeat mode and multi-entry images.
It also checks dialog actions, including canceling during an audio drag.
Run `cargo test --locked --bin bear-player desktop::session` for recovery
under Recent. On Unix, one check keeps a duplicate file descriptor open
across a restart and verifies that the next window can restore the queue.

On a desktop, check the following in a window and in fullscreen.

1. Open Video and select a rotation directly. With the menu near the
   right edge, verify that the list opens on the left when needed.
2. Open Captions → Appearance and preview text over a video frame. Try
   Reset appearance, then Cancel and reopen. Check Apply separately.
3. Play audio, open the equalizer with Ctrl+E and change bands and delay.
   Press Escape and check that the original settings return.
4. Edit two categories in Preferences, cancel and reopen. Apply the same
   edits and check that they survive a restart outside private mode.

### Decoder isolation checks

The menu regression uses a real worker with dummy SDL drivers. It
switches a paused video between worker and in-process decoding, checks
a second queue item, revokes a grant during an open and exercises the
scan lockout. Run this group serially because SDL and scan state belong
to the process. The test needs neither a GPU nor an installed antivirus scanner.

On Linux, run `python3 tests/local.py isolated` for the isolated playback check. To run the worker and transport tests directly, build the desktop executable first because the Rust test harness replaces the application's entry point. Use an absolute path to the executable if you have a custom Cargo target directory.

```sh
cargo build --locked --bin bear-player
SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy \
  BEAR_TEST_WORKER="$PWD/target/debug/bear-player" \
  cargo test --locked --bin bear-player -- --ignored --test-threads=1 \
    isolated::process_tests desktop::decoder::tests
SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy BEAR_TEST_WORKER="$PWD/target/debug/bear-player" \
  cargo test --locked --bin bear-player tests::transport
```

The first test command compares decoded frames and audio against the in-process decoder and checks seeking, malformed input, cancellation and the watchdog. The second runs the desktop transport test with the worker. Only test builds consult `BEAR_TEST_WORKER`. Ordinary unit tests cover the message size checks, playlist decisions and Linux scanner exit handling. The Linux isolation test checks the file and system call restrictions in a separate process.

On Linux with ClamAV installed, run `cargo test --locked --bin bear-player clamscan_checks_the_supplied_file -- --ignored`. This uses a temporary database and a harmless test marker. Set `BEAR_TEST_CLAMSCAN` to an absolute executable path for a nonstandard installation.

The Windows launcher supplies only the read-only input handle number,
`LOCALAPPDATA` for AppContainer profile setup and `SystemRoot`. It
preserves the original UTF-16 paths. If the local profile path is missing,
startup fails with a diagnostic. No fallback inherits the full environment.
Run `cargo test --locked --bin bear-player windows_env` on any platform
to check the exact environment block.

On native Windows, run `cargo test --locked --bin bear-player windows_decoder_isolation` to check the AppContainer token, inherited file permissions, job limits and cleanup. Wine cannot verify these restrictions. On each platform, open a known good local recording with `--scan` and an up-to-date scanner to check the installed scanner separately.

### Partial files and recovery

`python3 tests/partial.py` damages 41 kinds of files in seven ways each and compares what is left with the whole file.

Run `python3 tests/repair.py` to check recording recovery. See the [repair reference](#partly-downloaded-files) for formats and limits.

`python3 tests/hostile.py` damages small files of every kind at random and plays or repairs them. It reports crashes, faults, endless loops, excessive memory and pictures of the wrong size. Give it `--cases` and `--jobs` for a longer run.

Each case over four seconds fails the check. The log lists every slow case
with the time spent on playback and repair. Repeat one with
`python3 tests/hostile.py --first 228 --cases 1 --jobs 1` using the same
seed files and FFmpeg setup. Compare it with the default parallel run.
The repair check still requests cancellation after 1.5 seconds.

H.264 repair budgets parallel scratch space for four full-size trial
pictures. Once the geometry is known, it sizes each workspace to the
candidate, allowing more small trials in parallel. Cancellation is checked
between candidates and while scoring reference frames. Run
`cargo test --locked --lib repair::avc::trials` to check the budget,
candidate order, size limits and cancellation.

### Graphics and desktop integration

`python3 tests/graphics.py` tests the card of a computer and saves a report in `tests/results/graphics`. It builds the player, draws in small windows with every renderer, and compares the pictures that the card decodes from the videos in `tests/graphics` with those of the processor. It downloads nothing besides what Cargo needs, and the report names the system, processor, cards and drivers, but no user, computer or folder.

On Linux, run `cargo build --locked` and then
`dbus-run-session -- bash tests/mpris.sh` for a private session test.
With `python3-gi` installed for the system Python, two simulated tray
hosts check registration across a host restart, metadata, middle-click
and scroll commands. The test uses dummy SDL devices. Use the
[physical check](#physical-desktop-check) for real keys and icon visibility.

The local runner probes a private bus before launching the live check.
It reports a skip for missing tools or an explicit socket permission
denial. Other startup errors and failed MPRIS assertions still fail the
check. The Linux Rust tests exercise the callbacks without a bus, including
status, metadata, commands, seek units and notifications. Run them with
`cargo test --locked --bin bear-player desktop::integration::platform::tests`.

### Physical desktop check

After a release build, run the command for your desktop from the repository root.

- Windows — `py -3 tests/desktop_check.py target/release/bear-player.exe windows-check.json`
- Linux — `python3 tests/desktop_check.py target/release/bear-player linux-check.json`

Use a real desktop session, stereo speakers or headphones and a low starting volume. Close other players first. The script creates two temporary 30-second AVI clips, launches Bear Player in private mode and asks you to check stereo timing, view switching, pause and seek, device selection, tray controls and background transport keys. A moving bar sweeps once per second and a short tone alternates sides with a matching highlight. Answer in the terminal. Skip checks where the device or desktop lacks a control. Close the player after the last question. The script saves observations to a new local JSON file and returns success only when all checks pass. It does not upload the report. Automated CI uses dummy devices and tests Linux desktop commands on a private D-Bus session.

### Decoder benchmark and integrity scan

```sh
cargo run --release --locked --example benchmark -- "movie.mp4"
```

This uses strict playback, visits successive display frames and audio samples, and repeats for additional supported audio tracks. It exits on the first detected decode error. Successful decoding cannot detect every form of corruption. Timing excludes opening and device output. CPU time is available on Windows and 64-bit Linux.

### Sustained playback above 4 GiB

Install NumPy and FFmpeg and choose a new output path on a filesystem with at least 4.4 GB free. On Linux run

```sh
python3 tests/soak.py /tmp/bear-soak.mp4
SDL_AUDIODRIVER=dummy SDL_VIDEODRIVER=dummy BEAR_SOAK=/tmp/bear-soak.mp4 \
  cargo test --release --locked --bin bear-player movie_soak -- --ignored --nocapture
```

The generator writes 5,480 moving 960×544 AVC I_PCM frames at 20 fps plus a 48 kHz AAC tone. Both the generator and the Rust test check allocation on Linux. The test requires all 5,480 frames in sequence, renders through SDL, checks pause and resume and compares seek results with frames seen during continuous playback. It leaves the movie at the chosen path for reuse. The dummy audio clock can run at a different rate from wall time. See [test interpretation](docs/DECODERS.md#test-interpretation) for the thresholds and limitations.

### Continuous playback

Set BEAR_SOAK to the same dense test movie and use the same SDL settings as the sustained test. Run `cargo test --release --locked --bin bear-player endurance -- --ignored --nocapture`. The two-hour test loops the movie, checks displayed frame order at each wrap and reports stalls and Linux resident memory every minute. Set BEAR_ENDURANCE_SECONDS to run a shorter smoke test.

### Focus, device changes and mixed queues

Use the SDL dummy drivers in a clean settings directory. This stress run
injects menu clicks and 1,000 pairs of SDL focus events. It also sends
display, renderer, foreground and audio events every 50 cycles. The
watchdog treats an event-loop pause above 1.5 seconds as a failure.

```sh
export SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy
python3 tests/restless.py --seeds 1 --seconds 0 --focus 1000
cargo test --locked --release --bin bear-player mixed_media_stress -- \
    --ignored --nocapture
```

The second command uses a generated film, animation, photo and WAV. It
runs for eight hours by default. Set `BEAR_MIXED_SECONDS=60` for a smoke
test. It replaces outstanding opens and seeks, reconnects audio, checks
which item reached the renderer and reports Linux resident memory. It
fails if RSS grows by 128 MiB after warmup. This checks the parent only.

Also run the following checks on Windows and Linux desktops before a
hardware release. Keep playback running, open a menu and Alt+Tab away.
Return with the mouse button released. Repeat with a second display at a
different scale. Suspend and wake, unplug and reconnect the active audio
device, and check the time, menu response, picture and sound after each
step. Repeat with a paused file. Record the driver and renderer separately
from the path-free diagnostics report.

### Large photographs and graphics

```sh
cargo test --release --locked --test photos measure_phone_previews -- \
    --ignored --nocapture --test-threads=1
cargo test --release --locked --lib color::parallel::tests::measure_4k -- \
    --ignored --nocapture
SDL_VIDEODRIVER=offscreen SDL_RENDER_DRIVER=opengl \
    LIBGL_ALWAYS_SOFTWARE=1 cargo test --locked --bin bear-player \
    native_photo_texture_survives_reset -- --ignored --nocapture
```

The first command generates 48, 100 and 200 MP JPEGs and checks the
preview and a native region. Retained pixel bytes exclude decoder
workspace and compressed input. The second measures BT.601 conversion,
one part of total playback latency. The third needs an SDL OpenGL
renderer. Software GL exercises upload and renderer recreation. Physical
display depth, HDR signaling and GPU throughput require separate checks.

### Resolution and file-size checks

Use dummy SDL drivers and run `cargo test --release --locked --bin bear-player display_matrix -- --ignored --nocapture` to exercise 720p, 1080p and 4K at 24, 25, 30, 50, 60 and 120 fps. Each short raw Y4M source has 12 different frames. The test verifies presentation order and pixel values while reporting actual speed. A successful order check does not imply real-time performance.

The Large media workflow tests one fully allocated 1080p50 Y4M file at a time. To run locally, set BEAR_DENSE_GB to 10 or 25 and run `cargo test --release --locked --bin bear-player dense_movie -- --ignored --nocapture`. Provide free space in your temporary directory for the requested file plus overhead. Set the variable to 0 for a 128 MB smoke test. The test checks every frame number, a mid-playback pause, five paused seeks and final resume. The separate 4 GiB MP4 test covers AVC with audio.

### Decoder lifetime checks

Run `cargo run --release --locked --example lifetime -- FILE...` with short
local fixtures. After one warm-up it measures eight open, middle seek, rewind
and close cycles per file. Each cycle must return to the original live Rust
allocation count and byte total. The test also prints peak live bytes above
baseline. It runs in a separate process so parallel tests cannot distort the
counts. This measures Rust ownership in the decoding path. Native device memory,
graphics resources and process RSS need separate monitoring. The Linux endurance
test records RSS once a minute.

`cargo test --locked --test robustness` runs deterministic truncation and
payload mutation tests plus 1,024 generated PCM files with exact sample checks
and invalid channel count variants. These checks cover a limited corpus.

### Audio and video timing tests

Run `python tests/sync.py` from the repository root with FFmpeg and ffprobe
available. It generates three flashes and matching 10 ms audio pulses for
20 fixture combinations, including inter-coded AV1 in WebM and MP4, WMV1 and WMV2
with WMA Standard, SILK, hybrid, CELT and 5.1 multistream Opus. An additional
fixture pairs flashes with E-AC-3 adaptive
hybrid transform bursts, accounting for their 202-sample onset delay.
The indexed player reports image times
and threshold crossings, which are checked against decoded reference samples
and container timestamps. Two tests deliberately advance or delay audio by
60 ms. The tolerance is one millisecond on the decoded timeline. Device
latency and physical display timing require separate checks.

### Compare a recording with a reference WAV

Export a supported audio-only recording from a trusted decoder as 16-bit PCM WAV. Keep the source rate, channels, timing, and volume unchanged. For legacy WMA testing, use the original encoded recording and an export of that same recording.

```sh
cargo run --release --locked --example compare_pcm -- "recording.wma" "reference.wav"
```

The tool compares every stereo sample pair, duplicating mono channels. It reports peak and RMS error and the first difference above 1.25 steps of 16-bit PCM. It also reopens the input and checks reverse seeks against linear playback. A rate or length mismatch, silent reference, decode error, or failed comparison returns a nonzero exit code. Both inputs stay local.

### Windows Media encoder checks

Build the two Rust test tools on the machine running the comparison.

```sh
cargo build --release --locked --features wma-trace --example pcm --example seek
python tests/windows_wma.py self-test --require-mode lossless-literal
```

The portable self-test uses FFmpeg for an independent WMA1 comparison
and remuxes synthetic literal WMA Lossless blocks. It also checks rejection
of truncated files, incorrect profiles and missing samples.

For original Windows encoder output, run the following from a Visual Studio
Developer Command Prompt with the C++ tools, Windows SDK and Windows Media
components installed. Choose a new directory for each generation run.

```bat
py -3 tests/windows_wma.py generate target\wma-check
```

This builds a test-only helper using the Windows Media Format SDK. It
requests WMA Voice, Professional, Lossless and legacy WMA1 profiles, writes
six seconds of synthetic pulses, transients, noise and silence, and saves
the Windows decoder output. No recording or network access is required.
An unavailable profile is reported as a failure. Use `--case lossless`
or repeat `--case` to select specific profiles. See `--help` for the list.

By default each case uses the first matching encoder format. Add
`--all-formats` to test every matching format for each requested case.
This can produce many six-second clips at different bitrates. For example,
the following commands exercise four stereo Pro profiles and replay
the resulting inventory on either platform.

```bat
py -3 tests/windows_wma.py generate target\pro-check --all-formats --case pro --case pro48 --case pro44-vbr --case pro-vbr
python tests/windows_wma.py replay target/pro-check --require-mode pro-long-span --require-mode pro-custom-stereo
```

The optional `pro51` and `pro71` cases use a short multitone signal
with independent channel phases and an abrupt ending to exercise long
final frames. They request 16-bit discrete PCM from the Windows reader
using [Microsoft's multichannel output settings](https://learn.microsoft.com/en-us/windows/win32/wmformat/reading-multichannel-audio).
An unavailable channel layout fails the case. Replay mixes the discrete
channels to stereo and reports samples at either 16-bit limit under
`reference_s16_endpoints`. Clipping before downmixing can produce a
mismatch even when floating-point playback agrees. The comparison
threshold stays unchanged.

```bat
py -3 tests/windows_wma.py generate target\pro-surround --case pro51 --case pro71 --all-formats
python tests/windows_wma.py replay target/pro-surround --case pro51 --case pro71 --require-mode pro-long-span
```

To obtain a Windows reference for an existing short ASF test signal,
use capture in a Windows SDK Developer Command Prompt. The example
uses the 32 kHz [Windows encoder signal](https://github.com/ColeSpringer/WaxFlow/blob/689f5a78b526cf996a783dae16ff93848e9cf969/codec/wmapro/testdata/corpus/pro-32000-2ch-16-32k.wma)
from the WMA Pro corpus. Run the second command on either platform.

```bat
py -3 tests/windows_wma.py capture target\pro32-check --case pro32 --input pro-32000-2ch-16-32k.wma
python tests/windows_wma.py replay target/pro32-check
```

Capture copies the file unchanged, decodes it with Windows and records
SHA-256 checksums for the input and signed 16-bit reference. Keep the
entire output directory for replay. Capture accepts one matching lossy
profile. Lossless verification still requires the original PCM and uses
generation. Use short, single-stream audio files with stream number 1.

For 32 kHz Pro the report also compares the audio below and above
8 kHz using a 63-tap half-band filter. Each band lists the RMS levels
of the player, reference and difference on a scale where 1 is full scale.
Mismatched lengths leave the band comparison empty. Profile 0x20c6
currently returns a failing comparison even when the base waveform
matches. This preserves the reference for reconstruction work and
prevents partial decoding from counting as verified coverage.

For legacy WMA1, `legacy16` and `legacy22` request mono at 16 and
22.05 kHz. `legacy` and `legacy48` request stereo at 44.1 and 48 kHz.
An installed encoder may offer only some of these formats.

`formats.json` lists the selected SDK codec numbers, format numbers and
byte rates. The checker verifies the selection again during encoding and
records it in each successful fixture's `generated.json`. New fixtures
also record SHA-256 checksums of the encoded audio, source PCM,
Windows PCM and encoder log. Replay checks those files before decoding
and verifies the selected byte rate for constant-rate profiles. Older
fixtures without checksums retain the profile and audio comparisons.
WMA1 reports include the window, reservoir and exponent flags. A
variable-window flag alone does not prove that a short block was used.

The WMA corpus and SDK checks use `seek --exact-audio` to seek to the
last sample before reading sequentially, then compare every stereo
sample and several backward seeks bit for bit with a full Rust decode.
The separate comparison with the external reference still uses the
codec's audio tolerance.

Additional
formats use folders ending in `-format-1`, `-format-2` and so on.
Replay uses the saved inventory automatically. Older sets without an
inventory still work with their original case names. Copy the whole
directory to preserve these files. Replay leaves `generation-results.json`
and `generation-coverage.json` unchanged.

To probe WMA Voice with an explicit encoder setting, use the optional
cases below. Replace `voice16` with `voice8` for 8 kHz. Repeat the same
case selection during replay.

```bat
py -3 tests/windows_wma.py generate target\voice-check --case voice16-speech --case voice16-music --case voice16-mixed
```

The helper writes the requested class to the stream property vault and
reads it back before encoding. The music setting uses the same synthetic
test signal. Mixed mode lets the encoder classify the input automatically.
The forced speech and music checks require a build with `wma-trace` and
reject the opposite class or missing evidence. Embedded music decoding
is still unsupported, so a music fixture should fail the comparison.
Keep the fixture and report for decoder development.

Copy the fixture directory to another computer and run
`python tests/windows_wma.py replay target/wma-check` to repeat the
comparison without Windows. Each run writes `results.json` locally.
Keep `sample.wma`, `source.s16`, `reference.s16` and `profile.txt` together
in each case folder. The checker validates the ASF profile, compares full
lengths without shifting samples, and tests indexed seeking. Lossless
requires an exact match to the input and Windows reference. For lossy
audio the regression threshold is 1% relative RMS error. Noise and
postfilter differences can exceed this threshold. With the optional `wma-trace`
feature, each result lists the modes the Rust decoder encountered. A
rejected file can still identify an unsupported mode such as
`lossless-arithmetic` or `voice-music`. Only files passing every check
contribute to `verified_by` in `coverage.json`. The report separates modes
seen in failing cases (`observed_in_failures`) from requested modes
absent from all traces (`never_observed`). `missing` includes every
requested mode without a passing comparison. The `stage` field in
`results.json` distinguishes inventory errors, unavailable formats,
generation errors, missing fixture files and playback results.
A build without tracing
can still compare PCM and seek, but files appear under `untraced`.

To require specific coverage across the selected profiles, repeat
`--require-mode`. For example, this command fails if the encoder never
used a custom stereo matrix or a frame spanning at least three packets,
even when every sample comparison passed.

```sh
python tests/windows_wma.py replay target/wma-check --case pro --case pro-vbr --require-mode pro-custom-stereo --require-mode pro-long-span
```

Use `lossless-prediction` for active predicted channels, or
`wma1-short-vlc` and `wma1-short-lsp` for active short windows.
`wma1-compact-noise` and `wma1-alternate-vlc` describe the player's
selected interpretation. Voice reports `voice-fixed`, `voice-adaptive`,
`voice-noise` and `voice-postfilter` when used. The normal player
build omits tracing.

## Packages

### Linux

The official Debian packages include SDL2. Run `packaging/linux-old.sh` with Docker, Rust 1.93.0, Python 3.11+ and dpkg. It builds in an Ubuntu 14.04 container for compatibility with older systems. Ubuntu 14.04 itself is excluded because of a problem in its input library. Run `python3 tests/distros.py` to install the package and exercise playback across Debian and Ubuntu versions.

For a package that targets systems as recent as the build host, run `python3 packaging/linux.py` after a normal release build. The packager extracts the package and checks the executable against the release binary.

### Windows

Run `.\packaging\windows.ps1` in PowerShell after building the release. Inno Setup 6 or 7 creates a per-user installer with a Start menu entry and an uninstaller. The script tests installation and removal in a temporary directory unless the account already has Bear Player installed.

### Self-signing on Windows

With Windows SDK `signtool.exe` on PATH, run `.\packaging\windows.ps1 -SelfSign` after building the release. The first run creates a three-year RSA code-signing certificate named `Bear Player (Self-Signed)` in the current user's Personal store. The private key stays on that machine. Later runs under the same account reuse the newest valid matching key. A new profile or an expired key produces a different fingerprint.

The script signs a copy of the player, the uninstaller and the setup program with SHA-256. It exports the public certificate to `target\release\Bear-Player.cer` and prints its SHA-256 fingerprint. No trust settings are changed. Self-signatures do not establish public publisher identity. Windows may display a warning. Verify against a fingerprint obtained separately from the download. These local builds have no trusted timestamp. Release automation uses a separate, persistent certificate.

## Tagged releases

1. Set the version in [Cargo.toml](Cargo.toml), update the lockfile
   and follow the [release checklist](docs/RELEASE.md). Review the
   change fragments against the [change log](docs/CHANGELOG.md).
   Refresh [THIRD-PARTY.txt](THIRD-PARTY.txt) after dependency changes
   using `python3 packaging/notices.py`.
2. Run the [local checks](#verification). After approval push the new
   protected version tag, such as `v0.6.8`, on the tested commit. This
   starts [Desktop](.github/workflows/build.yml), including the
   [large media](.github/workflows/large.yml) checks. The
   [two hour playback](.github/workflows/endurance.yml) test remains a
   manual action. Branch pushes and pull requests do not publish builds.
3. Monitor native upgrade checks and the draft verification. Publication
   follows only after each platform reports success and GitHub's hashes
   match all nine files. Check the public download links.

### Signing and update verification

Bear Player, Bear PDF and Bear Torrent use the same RSA signing certificate.
Only the public DER file, [Bear-Windows.cer](packaging/Bear-Windows.cer),
belongs in Git. Its SHA-256 fingerprint is the [published
fingerprint](README.md#safety-and-privacy) of Bear Torrent’s certificate.
Each repository uses its own GitHub `release` environment. Restrict it to
`v*` tags and limit tag creation and workflow edits to trusted maintainers.
Compromise of any signing job could expose the shared key for all three apps.

With PowerShell 7 and the GitHub CLI authenticated as a maintainer,
run the following from the checkout root on a trusted computer.

```powershell
.\packaging\set-signing-key.ps1 -Pfx 'C:\path\Bear.pfx'
```

The script prompts for the password locally, checks the PFX against the
pin and verifies the tag restrictions. It sets two environment secrets for
this repository. Add `-All` to provision all three repositories. Keep a
protected backup of the PFX and password away from GitHub. The public
certificate cannot supply the private key.

| Environment secret | Contents |
|---|---|
| `WINDOWS_CERTIFICATE` | Base64 of the password-protected PFX |
| `WINDOWS_CERTIFICATE_PASSWORD` | The PFX password |

After the build and tests, a separate hosted Windows runner receives the
secrets only for signing. It requires the exact pinned certificate, a current
validity period and a private key. No fingerprint variable is needed.
It signs the player, installer and uninstaller using SHA-256 and RFC 3161
timestamps. It temporarily trusts the public certificate on that runner
and removes the private key before testing installation. End-user trust
settings stay unchanged.

The same job signs `bear-player-update.txt` with `packaging/update.ps1`.
This list contains the version and SHA-256 digest of each Windows and Linux
installer. The publisher compares the downloadable `Bear-Player.cer` with the
pin, then verifies the list using OpenSSL before uploading any artifacts.
Signing or verification failure stops publication.

Bear Player uses curl to reach GitHub over HTTPS without an account token.
The updater requires a signed match for the exact version and installer
on Windows and Linux. Versions before 0.6.0 check only GitHub’s SHA-256.
After installation, the external installer’s temporary `bear-update-*`
folder can be removed.

**Key rotation.** Versions 0.6.0 through 0.6.7 require the previous key.
To upgrade from those versions, install 0.6.8 or later manually once.
The [release notes](tools/publish.py) explain this before the downloads.
Leave both fingerprints clearly labelled in the guide during the change.

For the next planned rotation, coordinate Bear Player, Bear PDF and Bear
Torrent. Publish both public fingerprints through a separate trusted
channel. While the existing key is still trusted, prepare a transition
build that authenticates the next key. Test upgrades from each supported
version. If a transition is unavailable or the old key was compromised,
require a fresh manual install and disable the old credentials promptly.

Review the replacement DER pin and the expected SHA-256 in
`src/desktop/signature.rs`, update the README, then provision the matching
environment secrets together. Keep the old installer and fingerprint
pinned only for upgrade fixtures. Run the following checks with PowerShell
7 and OpenSSL. These tests use disposable signing keys.

```sh
python3 -m unittest discover -s tests -p 'test*release*.py'
cargo test --locked --bin bear-player desktop::signature::tests
```

## Technical reference

[Controls](#controls) · [Graphics](#graphics) · [Large files](#large-local-files) · [Repair](#partly-downloaded-files) · [Network playback](#open-network-media) · [DVD navigation](#dvd-folders)

### Settings and diagnostics

Settings live in `bear-player/settings.txt` under `%APPDATA%` on Windows or `$XDG_CONFIG_HOME` (usually `~/.config`) on Linux. With history disabled, resume positions last until exit. A list written by version 0.5 or earlier stays unused until the user enables history or explicitly removes it from the **Recent** menu.

Use `--portable` to store settings, the recent list if it is on, and seek indexes in a writable bear-player directory beside the executable. Use `--private` to skip those reads and writes, including in portable mode. These flags apply to Bear Player’s own data. They do not control OS file dialog history.

F3 shows the latest chunk decode time, ready frames, local decoded queue memory, stalls, skipped frames, recovery events, queued audio and estimated audio position minus the displayed frame timestamp. The estimate includes normal time spent displaying a frame. It excludes device latency. Memory excludes decoder reference pictures, worker buffers and process overhead.

The heartbeat stores twelve action categories and the current SDL phase.
A separate observer checks every 500 ms and records a diagnostics event
after a three-second interruption. An intentional SDL wait has no stall
timer until its deadline passes or SDL returns. The observer retries a
pending worker wake once if SDL has yet to deliver it. An empty queue
stays quiet. The observer never reads filenames, errors or key contents.
Opening and seeking timings end at the first decoded frame ready to draw.
Inspect `diagnostics/events.log` and `diagnostics/previous.log` beside
settings. Rotation limits each to 256 KiB. Private mode disables both.

The recovery writer holds an exclusive lock per settings directory. An
opted-in window checkpoints the active local queue every ten seconds.
`recovery.json` contains a clean marker or the outstanding checkpoint.
Leave an unclaimed checkpoint intact until the user makes a choice.
`--private` disables the writer, diagnostic file and preference storage.

### Controls

See the [embedded shortcut guide](docs/HELP.md#all-keys) and
[command catalog](src/desktop/keys/catalog.rs). Keep the labels, actions
and guide synchronized when adding a command.

### Custom controls

The Preferences dialog stores optional toolbar buttons and extra shortcut
aliases in `preferences.json`. It preserves the separate text bindings.
Keep the shortcut editor and default shortcut routing in sync. Check
keyboard-only navigation, reserved keys and duplicate bindings.

Copy [bindings.txt](packaging/bindings.txt) into the same directory as settings.txt and restart the player. Map an SDL key name with an optional Ctrl+ prefix or WheelUp / WheelDown to a command. Escape stays available for closing menus. Menus keep normal wheel scrolling. Private mode skips the file.

Supported commands include `pause`, `stop`, `next`, `previous`, `volume_up`, `volume_down`, `seek_forward`, `seek_backward`, `frame_forward`, `frame_backward`, `fullscreen`, `mute`, `captions`, `screenshot`, `queue`, `details`, `reload`, `slower`, `faster`, `open`, `repeat`, `shuffle`, `picture_in_picture`, `bookmark`, `search` and `disabled`. Play, stop, next and previous media keys work when SDL receives those events.

### Size of the interface

**View → Interface size** makes everything in the window larger, except the picture. At first it is as large as the desktop asks for: on Windows by the scale of the screen that the window is on, under X11 by the resource `Xft.dpi`, and under Wayland by the pixels that the window has. It never gets so large that the smallest window no longer fits on the screen. The setting is `size=150` in settings.txt.

In the program all places are counted in units, which are pixels at 100%. `src/desktop/zoom.rs` turns them into pixels where something is drawn, and turns the place of the mouse into units.

### Sleep

A playing video keeps the screen on. Music, and the repair of a file, keep only the computer awake, so the screen may turn off. A paused or stopped player asks for neither. After a pause of 30 seconds it also closes the sound device, because Windows does not sleep while one is open, and opens it again when something plays. See `src/desktop/awake.rs`. On Linux the desktop is asked through `org.freedesktop.PowerManagement` or the session manager of GNOME, and `tests/mpris.sh` checks both.

### Graphics

The isolated decoder has no access to the graphics card. Use the **Video**
confirmation for hardware decoding of trusted local test clips. Colour
conversion works with either decoder. Each request to the decoder process names what the card converts, and the reply holds either RGB or the planes with their tag. `read_picture` in `src/engine/isolated.rs` accepts only the exact length for the size of the video and only formats that were asked for. To compare the speed of both paths with a film, run `BEAR_FILM=film.mkv BEAR_TEST_WORKER=$PWD/target/release/bear-player cargo test --release --bin bear-player pictures_per_second -- --ignored --nocapture`. On four cores, a 4K HDR film went from 8 to 44 pictures per second when the planes were passed on, against 57 in-process.

The graphics card converts the colours of video, and turns, mirrors, crops and scales the picture. SDL converts ordinary video, which is 8-bit 4:2:0 in BT.601 or limited-range BT.709. A small colour program does the rest: 8 to 16 bits, 4:2:2 and 4:4:4, BT.2020 and high dynamic range (PQ and HLG), which is shown in standard range. The program needs Direct3D 9, Direct3D 11, or OpenGL 2 on Linux. The environment variable `SDL_RENDER_DRIVER` selects another one, such as `direct3d11`. Without them, or if the driver rejects the program, the processor converts such video. It also does so for interlaced pictures while they are filtered, changed brightness or colours, and comparisons. Turn off **Video → Colours on the graphics card** if a driver shows wrong colours. The entry is missing where SDL finds no card.

**Video → Decode on the graphics card** leaves the decoding of H.264, HEVC, VP9 and AV1 to the card as well. This is off at first. On Windows an AMD Radeon and a GeForce RTX 2060 gave exactly the pictures of the processor in H.264, HEVC and VP9. Intel cards, Linux drivers and AV1 have not been tried on real cards yet. It works with 8-bit 4:2:0 video, and with 10-bit video in HEVC, VP9 and AV1, as far as the card supports the codec. The processor decodes everything else, and takes over by itself when a card refuses a video. The details of the file show under **Decoded by** what is in use.

- Windows uses Direct3D 11 and the driver that is installed.
- Linux uses VA-API. Install `intel-media-va-driver`, or `mesa-va-drivers` for AMD. NVIDIA cards need the separate `nvidia-vaapi-driver`. Your user needs access to `/dev/dri/renderD128`, which usually means membership in the group `render`.
- With several cards the first one that can decode a video is used. `BEAR_CARD=2` takes the second.
- Hardware frames use ordinary readback when the renderer cannot share
  them. The frame inspector shows no blocks for hardware decoding.

Adaptive deinterlacing is on by default for interlaced AVC and Y4M marked top or bottom field first. Press D to cycle through weave, single-rate bob, vertical blend and adaptive filtering. The filter keeps the leading field and interpolates combed moving regions along local edges. It outputs one picture per pair. Decoded reference samples remain unchanged.

### Automatic color and HDR

The renderer uses AVC video usability information, MP4 nclx/nclc or Matroska Colour metadata for 4:2:0 video. It supports full and limited range, BT.601, BT.709 and BT.2020 non-constant luminance. Untagged content keeps the limited-range BT.601 fallback. AVC metadata takes precedence. MPEG-2 sequence display information and full-range Y4M tags are also recognized.

PQ and HLG are mapped to 8-bit SDR for the desktop, thumbnails and captures. Conversion keeps the original AVC sample depth through the matrix and applies a highlight knee in linear light. The HLG reference display is 1,000 cd/m². This is a fixed rendering policy. Dynamic metadata, display profiling and native HDR output are unsupported.

### High-precision stills

An embedded RGB ICC profile takes precedence over HEIF color tags.
Supported RGB profiles convert to sRGB in the worker. The detector
recognizes BT.2020 PQ and HLG for deep HEIF and AVIF stills. The normal
RGB preview uses SDR tone mapping. Native samples remain available for
export. OpenGL and Direct3D 11 can upload opaque RGBA16 directly.
The shader also maps HDR to SDR under ordinary desktop settings.

On a non-Windows OpenGL desktop already configured for PQ output,
`BEAR_HDR10=1` requests ten bits per RGB channel. Only a confirmed
ten-bit framebuffer and a PQ-tagged image enable passthrough. This
experimental switch does not configure the compositor, its color space
or monitor metadata. Leave it unset on SDR desktops. HLG uses the
tone mapper. Frame caching avoids repeat uploads on redraw.

### Foreground decoder policy

The desktop starts with no grant. **Video → Colours on the graphics card**
only changes presentation. **Decode on the graphics card** opens a
confirmation tied to a unique request. Cancel, Enter, Escape and a click
outside the prompt leave the current decoder alone. The player rejects
old confirmation buttons after navigation and ignores repeated clicks.
The settings reader ignores legacy `decode=on` entries. Neither settings
nor the recovery journal stores a grant.

A file grant binds to the current queue entry and path. New selections
expire it even when they repeat a path. A session grant can select later
local video paths from the supported video extensions. It never applies
to a URL, UNC share, DVD title, photo preload, comparison or preview.
The foreground loader snapshots the choice for each open, including
audio track changes and recovery. Other loaders retain their own policy.

When changing decoder, the SDL thread retires the old stream and requests
an asynchronous open. It retains the clock, duration, audio track and
play state. The replacement seeks before resuming. Cancelled requests
cannot supply a late result. The scanner takes priority at dispatch
and when the decoder opens a file. Turning scanning on cancels grants
and reopens unprotected playback under the scanner. Failure leaves
playback stopped. Turning scanning off cannot revive the previous grant.

Diagnostics use the active decoder's isolation state. The hardware
preference alone cannot establish that a GPU is decoding a file.
**Decoded by** identifies the device or processor in file details.
Texture sharing appears separately in Diagnostics.

`--compatibility` remains an explicit broad launch override for trusted
media. Once the user approves a menu grant or enables scanning, the
ordinary worker policy replaces that override for the rest of the run.
Live and DVD inputs retain their separate restrictions.

### Direct video surfaces on Linux

The experimental `BEAR_DMABUF=1` setting allows the in-process decoder to
share eligible progressive 8-bit NV12 surfaces with OpenGL via EGL.
Use the Video menu only for trusted clips. Isolated workers keep
their existing file and device restrictions. They never pass handles.

VA-API synchronizes the surface on the decoder thread. PRIME exports
supply separate Y and UV planes. The renderer holds the surface until
its last redraw, including during seeks. At most two pending images in
the playback queue can hold extra leases. Other frames, transformed
video and unsupported formats use the ordinary readback path. If import
fails, the player disables sharing for that file and retries at the same
time. Saving a screenshot reads back a frame on a separate thread.

For hardware validation use an EGL-backed SDL OpenGL window on the
decoding GPU. Compare a trusted H.264 clip with sharing off and on,
including paused seeks, screenshots and output resets. Verify that
turning off GPU conversion and running without EGL both preserve playback.
Isolated playback keeps its ordinary host-memory path.

### Direct3D 11 texture sharing on Windows

For trusted local files, enable both graphics options in **Video** and
approve the decoder change. At window creation the player requests SDL's
`direct3d11` renderer unless `SDL_RENDER_DRIVER` is set. Set
`BEAR_D3D11_SHARE=0` before startup to disable sharing and the renderer
preference. Isolated decoding stays on by default and never exchanges
GPU handles. Scanning also requires isolation.

For eligible progressive 4:2:0 frames the decoder copies the visible area
of an NV12 or P010 array slice into a shader-readable texture on the GPU.
[Decoder arrays cannot supply shader resource views][decoder-bind].
Zero-copy here means no round trip through CPU memory during shared
presentation. It still takes one GPU copy. The renderer opens the
read-only NT handle, samples luma and chroma separately and preserves
P010 precision through the colour shader. Screenshots explicitly read
back the source on a worker.

The decoder pool caps the number of textures at eight and the nominal
pixel data at 192 MiB. Two queue slots limit pending shared frames.
The decoder thread can wait up to 100 ms for a slot, 50 ms for the keyed
mutex and 250 ms for GPU completion. The UI acquires with zero timeout.
The first writer uses key 0. Publication, redraw release and subsequent
acquisitions use key 1 so skipping a frame requires no renderer action.
A frame lease protects the source and texture during reordering, redraws,
seeks and captures.

Unsupported formats, filters, busy queues or failed exports can use
ordinary readback. If the renderer cannot import a frame, playback
retries at the same position and disables sharing for that file.
**View → Diagnostics…** shows the format of the current shared frame.

Run the following in PowerShell on a Windows machine with a working
D3D11 display. Use a trusted, even-sized progressive video with at least
40 moving frames. Test once with 8-bit H.264 and again with 10-bit HEVC
on hardware that can decode both.

```powershell
$env:BEAR_FILM = 'C:\clips\sample.mp4'
cargo test --locked --release --bin bear-player `
  windows_shared_video_matches_readback -- --ignored --nocapture
```

This test requires real shared frames, compares rendered channels against
readback, redraws after releasing the caller's frame and seeks backwards.
Check paused seeks, Alt+Tab, display resets and F8 captures in the player.
Repeat with sharing off, then with a different display adapter if available,
to verify fallback and compare colours.

[decoder-bind]: https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ne-d3d11-d3d11_bind_flag

### Compare and inspect

While a video is open, choose **Compare video** in the Video menu or press **F7**. Pick the reference file. Both views follow the primary timestamp on playback, pause, seek and stepping. Only the primary soundtrack plays. The reference holds its last frame if it finishes first. F7 closes the comparison. Each pane shows its source frame number.

**F10** cycles through frame information, motion vectors, a quantization grid and off. For indexed AVC files, the inspector shows picture type, bit depth, compressed packet bytes and the ratio to RGB24. Hover over a macroblock for the luma quantizer, transform size and motion at the central 4×4 partition in pixels. Cyan shows list 0, gold list 1. Green-to-red grid colors indicate increasing quantization. Reset rotation, mirror, crop and zoom to see the spatial overlay. Field and MBAFF pictures currently show frame data only. Other codecs provide basic timestamp, dimensions and frame rate.

### Large local files

The desktop file worker uses `Media::playback_track`. WAV, RF64, BW64, AU, fixed-header Y4M, native FLAC with a declared sample count, MP3, ADTS AAC, Annex B AVC, and supported AVC/AAC MP4 and Matroska tracks can play without decoding the entire file first. Audio and video windows are bounded. Index memory grows with packet count. Displayed audio waveforms cover the current window.

There is no single file duration cap. MP4 indexes up to 4 million samples per track. At 30 fps and 48 kHz AAC-LC with 1,024 samples per packet, video alone reaches roughly 37 hours and audio roughly 23 hours 42 minutes. Matroska shares the packet limit across audio and video, or roughly 14 hours 27 minutes at those rates. Annex B counts up to 4 million NAL start codes. These are theoretical ceilings. Metadata size and available memory can limit playback earlier.

The Linux suite exercises pause, forward and backward seek, resume, and track switching on sparse files larger than 4 GiB. The MP4 fixture places real video, AAC and timed text samples above the 32-bit offset limit using co64. RF64 and Y4M tests read known samples or frames past that boundary. An additional opt-in test runs a fully allocated 274-second MP4 through desktop playback, pause, seek and resume. See [sustained playback](#sustained-playback-above-4-gib).

When playback falls behind, the player presents successive frames without the normal loop delay and limits queued audio lead. Sustained overload can slow playback or interrupt audio. A loader thread indexes media. A separate worker owns the active decoder. New open and seek requests replace pending ones and discard stale results. Large scans check for cancellation between blocks. An individual decode or file read can still delay a replacement. This is local playback only. Supported MKV and WebM files can exceed 512 MiB. The index accepts unknown-length segments and clusters, Xiph, fixed-size and EBML audio lacing, Motion JPEG video and PCM audio. `Media::open` uses indexed playback for large files. Whole-file decoding retains separate 512 MiB input, sample and frame limits. Use trusted files. Validation is incomplete, memory usage can exceed those limits, and unusual content can produce audible artifacts at extreme speeds.

### Quick start of films

Films of 16 MB and more start before all of the file has been read. The player begins with the first seconds and reads the rest in the background with half of the disk's time. Details shows the bit rate and the number of pictures once that is done.

| Container | How a jump finds its place before the rest is known |
| --- | --- |
| Matroska, WebM | Seek table of the file |
| AVI | Index at the end of the file or its OpenDML parts, after some entries were checked |
| MPEG-TS, M2TS, MPEG-PS, VOB, FLV, Ogg | Time stamps, by looking at a few places in the file |
| WMV, ASF | Time stamps as well |

MP4 has a complete index and needs none of this. [demux/start.rs](src/demux/start.rs) finds the places, and [movie/quick.rs](src/movie/quick.rs) puts more and more of the file in place of what was known before without a visible change. [asf/quick.rs](src/asf/quick.rs) does the same for ASF, which has a reader of its own.

A jump waits for the rest of the file if the time stamps start anew somewhere, as in recordings that were joined, if the file has no usable index, or if the sound needs its beginning, like WMA 1 and WMA Professional. Damaged files, partial downloads and files whose sound begins later than the picture are read completely first.

The [restricted decoder](src/engine/isolated.rs) starts films in the same way: it sends what becomes known with the next part of the film, and the desktop asks it for the rest every quarter of a second, also while the film is paused.

### Partly downloaded files

Files with missing parts play as far as their data goes, whether the start, the middle or the end is missing. This covers downloads that reserve the full size and fill it out of order, and files that are cut off. Names ending in `.part`, `.crdownload`, `.!qB` and similar are recognized.

- The timeline marks missing stretches, and Details lists them with their times and share of the file.
- Playback jumps over missing stretches. Turn off **Playback → Skip missing parts** to wait through them instead.
- When playback reaches a gap or the end and the file has changed since, the player opens it again and goes on with the new data. **Ctrl+R** does this at any time.

Some formats describe their contents in one place only. An MP4 or MOV file needs its index, which is at the start or at the end. Matroska, FLV, FLAC, Opus and WAV files need their first few kilobytes. Without that part the player says which part to download first. AVI, MPEG-TS, MPEG-PS, MP3 and raw H.264, H.265 and MPEG video play without their start. Raw H.264 and H.265 files and formats without a clock play what is there without gaps in time.

**File → This file → Repair** rescues damaged recordings, for example after the battery of a camera ran out before it wrote the index of its MP4 or MOV file, or when most of a file was overwritten. The player searches the complete file for stretches of intact data, however far they lie behind damage, and finds out what they contain. It writes a copy named “(repaired)” beside the file, in which the good stretches follow each other with their sound in step, and plays that. The damaged file is not changed. The settings of the pictures come from the file itself, from other recordings in the same folder, from the usual settings of Apple devices or from trying what fits, and the result says which. Guessed settings can change colours slightly. **File → This file → Repair with a healthy file…** takes them from an intact recording of the same camera or program instead, which is the surest way. This works for H.264, H.265, ProRes and Motion JPEG pictures with AAC, Apple Lossless, MP3, AC-3, E-AC-3 or PCM sound in MP4 and MOV files, and for the contents of MPEG-TS, MPEG-PS, Matroska, WebM, AVI and FLV files, whose copies become Matroska files. MPG and AVI files with MPEG-1, MPEG-2, H.264, Xvid, DivX 4 and later, or Motion JPEG pictures can be repaired even if their header is lost. DivX 3 (MS-MPEG4) and HuffYUV pictures do not say their size, so without the header of the AVI file they need another recording of the same kind, in the same folder or chosen as the healthy file. Opus sound cannot be recovered from an MP4 file without an index.

### HEVC repair

An unfinished MP4 or MOV can lose both its parameter sets and the x265
encoder notes with the missing index. In that case the usual search can
discard the correct combination of x265 ultrafast options before trying
it. The repair code now tests that preset as a group for common picture
sizes, with and without wavefront parallel processing (WPP). It tries up
to two key pictures so damage at the start need not prevent recovery.

A candidate must decode every block of a key picture and end exactly at
the slice boundary. If other pictures depend on their neighbours, the
preset must pass the same picture-order check as the general search.
Repeated fragments of a deleted recording can otherwise outnumber the
intact frames of the intended one. Repair checks the visible crop against
the decoded edges and validates the settings against other available
pictures. The general search retains its original limits.

#### Detecting and preserving bit depth

An intact in-band sequence parameter set (SPS) or an explicitly supplied
reference can provide the depth directly. Rebuilding missing settings
uses the following evidence.

1. Compare 8-bit and 10-bit decodes of up to four single-slice key
   pictures with their suffix SEI picture hashes. Check MD5, CRC or
   checksum on all coded planes after in-loop filtering and before
   cropping or RGB conversion. A unique match takes precedence over a
   detached MP4 `hvcC` record, even a complete one. A mismatch alone
   proves nothing. Keep the suffix with the preceding slice.
2. Check the SPS against the coded dimensions and x265 notes against
   visible dimensions. Accept only consistent depth hints. A detached
   `hvcC` can guide an ambiguous choice. A neighbouring file can supply
   missing track settings such as PCM layout. Its depth alone cannot
   establish the depth of the damaged recording.
3. Decode the same short sequence at both depths. If only one works,
   prefer it. Otherwise compare block edges across at least four
   displayed frames. The cleaner result remains uncertain. A tie keeps
   the preset depth, usually 8 bits. Insufficient evidence is uncertain
   too, even when there is too little footage to compare the two.

With sample adaptive offset disabled, both depths can produce a clean
decode. Repair copies compressed packets and changes the reconstructed
decoder configuration. It preserves known 12-bit settings when available.
The trial decoder and side-by-side preview compare 8 and 10 bits only.

For reconstructed settings, recover primaries, transfer, matrix and range
from surviving SPS, MP4 colour boxes or matching x265 notes. Carry
mastering display and content light level data from intact SEI messages
or matching MP4 boxes. Write the reconstructed SPS and static metadata
to the decoder configuration and emit corresponding MP4 `colr`, `mdcv`
and `clli` boxes when known. A high bit depth alone cannot identify HDR.
Lost dynamic metadata cannot be reconstructed.

#### Repair controls and reports

The desktop uses **File → This file → HEVC repair…** for a per-file
choice. **File → Repair activity…** shows the current operation and
the latest single-file or batch reports. Queue repair runs one worker
at a time on a snapshot of unique local paths. Stopping cancels the
active job and skips pending items. Playback and the queue stay intact.

Both Rust library entry points take a `RepairOptions` value. When updating
a call to `repair`, replace its last two arguments with
`RepairOptions::automatic(cancel, report)` for the same automatic depth
selection. The function still returns the output path and summary.
Use `repair_with_depth` to obtain the full report. `RepairResult` exposes output paths,
evidence, estimated unused input bytes, `confidence`, `uncertain`,
`can_compare` and verification statistics. Only a matching picture hash
earns **Verified** for the depth. **Inferred** includes preserved settings
and successful single-depth trials. **Manual** records a user choice.
An uncertain result may or may not support a second copy.

`preview_repair` returns the same key picture decoded both ways in RGB24,
scaled to at most 1280 × 720 per side. It writes no files. The example
can write a P6 PPM with 8 bits on the left and 10 on the right.

```sh
cargo build --locked --release --example repair
tool=target/release/examples/repair
"$tool" --json --depth auto cut.mp4 restored.mp4
"$tool" --depth 10 cut.mov healthy.mov restored.mov
"$tool" --depth both cut.mkv restored.mkv
"$tool" --preview cut.mp4 comparison.ppm
"$tool" --override 10 --confirm-override cut.mp4 manual.mp4
mkdir -p repaired
"$tool" --json --batch repaired cut.mp4 cut.mkv
```

Use `--depth auto|8|10|both` before the damaged file, optional reference
and output. Ordinary choices respect recovered settings. An advanced
`--override 8|10` requires `--confirm-override`. It can bypass detached
metadata during reconstruction. Conflicts with intact in-band settings
or a verified picture hash still stop the operation. A wrong override can
distort the picture. With `both`, a second plausible interpretation gets
its own depth-labelled filename. Existing files are never replaced.

The batch example takes an existing output folder followed by damaged
files. It continues after individual errors and returns failure if any
item failed. With `--json` each input produces one JSON line. Progress
goes to standard error when `BEAR_VERBOSE` is set.

#### Checking the saved copies

MP4 and Matroska writers read the recovered media once for both copies.
Before publishing either copy, reopen the staged containers and check
packet bounds, counts, timings, PCM byte totals when applicable and HEVC
depth. For 8-bit or 10-bit HEVC, decode up to three visible key pictures
per file. Other codecs and known 12-bit HEVC receive structural checks.
Bare audio uses a byte-count check. Cancellation before publication
removes the temporary files. If publishing the second copy fails after
the first was saved, the error gives the first path.

Packet counts describe one output. The checked picture count spans both.
The signed end difference is the last audio end minus the last video end.
It cannot establish lip sync. Estimated unused bytes can include old
container data. Neither this estimate nor the sample decode measures
how much of the original footage survived.

Run the regression tests using FFmpeg and ffprobe with libx265 8-bit
and 10-bit support. The Main 12 test also needs 12-bit encoding. Tests
generate MP4, MOV and Matroska recordings and compare compressed packets,
decoded frames and audio. Cases include conflicting metadata, short
slices, reordered pictures, interleaved audio, HDR10, HLG, output errors,
cancellation and a sparse input past 4 GiB. See the
[measurements](docs/MEASUREMENTS.md#hevc-bit-depth-without-a-reference).

```sh
cargo test --locked --lib repair::hevc::x265
cargo test --locked --lib repair::depth
cargo test --locked --lib hevc::evidence
cargo test --locked --bin bear-player mend
cargo build --locked --release --example repair
python3 tests/repair_depth.py -v
python3 tests/repair_packets.py -v
python3 tests/repair_options.py -v
python3 tests/repair.py hevc -v
```

The two `tests/fixtures/ultrafast-*.hevc.b64` clips contain six synthetic
frames from FFmpeg's `testsrc2` at 320×180 and 25 fps. Both use libx265
with `-preset ultrafast` and `-threads 2`. The 8-bit clip uses `yuv420p`
and `-x265-params log-level=error:pools=2:wpp=0:info=0`. The 10-bit clip
uses `yuv420p10le` and `wpp=1`. Tests remove the parameter sets before
repair and check all six pictures, including the crop to 180 lines.

### Audio

The volume goes up to 150%, and the slider has a mark at 100%. Beyond the mark, a limiter holds back passages that would become too loud, so that they do not crackle. On the full screen, the upper right corner shows the volume for a moment after every change, without bringing up the other controls.

**Audio → Equalizer and effects** shows the equalizer as a line across the frequencies, with a point for every octave (10 bands) or third of an octave (31 bands). Drag a point, or draw across the graph to move all points on the way. While sound plays, bars behind the line show how loud each third of an octave is, on the scale at the right, where 0 dB is the loudest possible tone. Amber is what the equalizer, bass and treble add, and an outline is what they remove. Normalization, ReplayGain, dynamics and the volume come later and are not part of it. The settings of the 10 and the 31 bands are independent. Bass and treble apply broad filters. Changes are heard while the sound goes on, except for the sound delay, which starts from the same position again when you let go. The slider for the delay covers one second, and the keys and the mouse wheel go up to five. Normalization adjusts gain gradually from recent signal power. ReplayGain uses a track gain tag when found in the first MiB of ID3, FLAC or Ogg metadata. Dynamics offers compression and a night mode. **Show spectrum** replaces the waveform for audio-only tracks.

Use the sound delay controls for 50 ms adjustments up to five seconds. Audio outside the playback interval becomes silence. Speed changes use waveform similarity overlap-add for pitch preservation. This works best on sustained signals and can smear sharp transients.

**Audio → Output and channels** selects an SDL device and how many channels it is opened with. At first these are as many as SDL reports for the device, if that is 6 or 8, and otherwise two. The setting is `channels=6` in settings.txt.

Each decoder makes the stereo mix and, if the source has more than two channels, also keeps them all in `surround::Pcm`. A rear pair without a side pair counts as the side pair. With 6 or 8 output channels, all of them pass through the equalizer, the speed control and the volume. For 5.1 the rear pair of 7.1 is added to the side pair 3 dB lower. The stereo mix does not depend on any of this. If 5.1 or 7.1 is chosen by hand, stereo sources are spread by a matrix with a silent LFE channel. `python3 tests/channels.py` compares each channel with FFmpeg and also what the player sends to the device.

The previous output stays active if the device rejects the new configuration.

Ordered audio-only queues preload the next entry at normal speed with zero audio offset and no A–B loop. Ready tracks share the output queue across the transition. Press Z to cycle through 1, 3 or 5 seconds of linear crossfade and off. The overlap is limited to half of either track. A slow open, encoder padding or an unavailable successor can still produce gaps.

### Playlists and library

The title row above the files has four controls. The name of the queue lists all open queues, each with a cross to close it, and makes new ones. The plus adds files, a folder or a network address to the end of the queue. The magnifier searches. The three dots hold sorting, filters, saved playlists, bookmarks and the ways to remove files. Ctrl+L opens the last menu, Ctrl+T makes a new queue and Ctrl+Tab goes to the next one. The queue that is shown is the one that plays. Each queue remembers its selection and playback position in memory, even in private mode. Two queues can resume the same file at different points. Closing another queue does not disturb playback.

Ctrl+F filters the visible queue by filename. Press Enter to retain the filter or Escape while typing to clear it. **Sort and filter** can also show audio, video or images only. Filters affect visibility and the entries exported by **Save the files shown here**. Playback still follows the full queue. Sort by name, episode number or extension, or reverse the current queue. Episode labels recognize S02E10 and 2x10.

Save a named snapshot or a smart playlist under **Saved playlists**. A smart playlist stores the filter and the folders represented by the queue, then scans them again when reopened.

**Watch this folder for new files** appends newly discovered paths while
keeping existing entries. The worker registers a nonrecursive inotify
watch on Linux or a directory change handle on Windows before scanning.
It collects bursts for 100 ms before arming a fresh watch and scanning
again. An unavailable watch or missing folder falls back to a five-second
retry on the worker. Clearing or switching queues cancels the watch.

Ctrl+B records a named bookmark for a local file or a seekable network address. The bookmark stores the full address, including any query parameters. Live streams do not support bookmarks or A–B loops. **Recent → Continue watching** lists unfinished tracks. Named lists and bookmarks are local to the active profile and unavailable in private mode.

For audio, the player looks for compatible embedded JPEG/PNG images near the beginning of ID3 or FLAC data, then common cover and folder image filenames. For video, hover over the timeline for thumbnails.

The desktop holds local and saved playlist imports with network addresses outside the queue until the user makes a choice. On Windows this also covers UNC shares on a different host from the playlist. Approval applies to the entries already read. Reopening the playlist starts a new review. Explicitly supplied URLs and network manifests have separate handling.

### Image playback

Keep eager decoding for small sequences. Above 8 MiB of decoded animation
data the playback API uses a timing index and a movable frame window.
A backward jump may reconstruct the canvas from earlier frames. The
ordinary decoder queue and per-frame limits continue to apply.

The large-photo path first returns a reduced preview. Actual pixels
requests one visible region up to 4096 × 4096 after panning settles.
The loader drops late results. JPEG can select blocks, non-interlaced PNG
can stream rows, and HEIF grids can decode regions. Progressive JPEG
coefficients and formats that require a complete raster can still
exceed the working limit. Rotation and tone effects use preview pixels.

The adjacent-image worker starts after 120 ms of idle viewing. It
serializes speculative opens and checks file stamps on handoff. Each
neighbor must fit the 12 MiB encoded and 32 MiB retained pixel limits.
Scanning or private mode disables this speculative work.

### Timeline analysis and A–B export

Analyze local media only after a user request. Peak values cover 20 ms
of stereo samples. Keep audio through the last sample in each window
and treat missing samples as unknown. The scan caps input at 12 hours.
The subtitle estimator votes on audio onsets within two seconds of cues
and rejects ambiguous matches. Gap ranges belong to one file and audio
track. Reset them on a normal open, gapless promotion or track change.

Export to an adjacent temporary file and publish without overwriting.
Canonical PCM WAV and compatible Y4M sources allow direct sample or
frame copies. Other formats go through the isolated decoder and produce
PCM16 WAV or uncompressed constant-rate RGB AVI with optional stereo
audio. The export limit is 512 MiB, with at most 120,000 AVI frames.

### Slideshows

The session starts in Manual mode. A single-frame picture has no deadline until the user chooses a timed interval. The Auto-advance slider and I key use the same stops (Manual, 1, 2, 3, 5, 10, 15 and 30 seconds). Space starts a five-second slideshow from Manual or pauses and resumes a timed slide. P and N step through the queue. Double-click the slider to return to Manual.

The decoder always receives a positive frame duration. The event thread retimes the displayed picture in place, independently of video speed, and applies the current setting when a pending image finishes opening. Multi-frame GIFs keep their original timing. Images are decoded in memory with an 8192-pixel limit on either axis and a 512 MiB decoded frame budget.

### Picture and chapters

Open **Video** or press V. The menu changes rotation, horizontal mirroring, centered crop, display aspect and zoom. Discs, tapes and cameras often store pictures narrower than they are meant to look, and the player widens them as the file asks. Zoom, brightness, contrast, saturation and gamma have sliders. Reset picture restores the original geometry and colors. Y turns the current window into a small pinned picture. Press Y or Escape to restore it. Window managers may ignore pinning.

Hover over the timeline to preview a source frame without seeking. F8 saves the current filtered video pixels without captions or display scaling. F9 creates a 4 × 3 sheet of evenly spaced source frames. PNGs are saved beside the source using a timestamp. The directory needs to be writable. Wait for the save message before quitting. Previews and sheets open the media independently and may be slow on long GOPs. In isolated mode they require a single local file.

Chapters appear on the timeline and in the J menu. The player reads MP4 chpl, top-level chapters from the first Matroska edition, and UTF-8 sidecars such as `movie.chapters`. Use one start time and title per line, for example `00:03:17.500 Opening credits`. A standalone number is in seconds.

### Captions

Press T to load or switch tracks. The player looks for matching captions in the background. A track you select takes priority over late search results. **Appearance** changes font, size, color, outline, backing and vertical position. **Second track** places a translation opposite the primary text. Preferred language comes from BEAR_SUBTITLE_LANG or LANG, matched against sidecar names such as `movie.en.srt` and Matroska language codes. Set BEAR_SUBTITLE_FONT to a local font to add it to the font selector.

Press F4, type a phrase and press Enter or click a result. F5 and F6 jump to adjacent text cues. For drifting subtitles, pause at the first spoken line, choose **Sync cue to current time** and select that line. Repeat at a later line. The first point corrects the offset and the second corrects the rate. Reset timing in Appearance. Both tracks share these corrections.

For subtitle rendering limits, see [caption styles and bitmap subtitles](docs/DECODERS.md#caption-styles-and-bitmap-subtitles).

### Open network media

Press **Ctrl+N**, paste an HTTP or HTTPS URL with **Ctrl+V**, then press **Enter** to download and open a seekable file. Use **Ctrl+Enter** for live MP3, MP2, AC-3 or ADTS AAC radio. Pause and resume are supported on radio. Seeking is disabled. The network menu sets the receive buffer for future transfers between 64 KiB and 4 MiB.

HTTP and HTTPS playback requires curl. Linux looks for it on `PATH`. curl handles transport only. The player decodes media in Rust. Desktop playlists can include HTTP and HTTPS entries. Prefix radio URLs with `radio+` in a playlist. The player excludes remote media from automatic history. Saving a playlist explicitly includes the URL.

Finite downloads use a temporary file deleted when playback releases it. Set BEAR_NETWORK_MIB to override the 8192 MiB transfer limit. The player reads the lowest advertised bitrate of a finite, unencrypted HLS playlist with same-origin MPEG-TS or packed audio segments. Static single-period DASH supports AVC and AAC via SegmentList or SegmentTemplate with explicit SegmentTimeline entries. It selects the first supported representation of each type. HLS also accepts a simple fragmented MP4 initialization map. Live HLS starts near the live edge, prefetches one segment and switches between same-resolution variants using measured transfer speed. It requires independently decodable constant-rate segments with aligned sequence numbers and stable audio/video formats. Live pause is supported within the server’s rolling window. Seeking is disabled. Expired segments are skipped on reload. Byte ranges, ad discontinuities and interleaved radio metadata are unsupported. The network tests use local HTTP and HTTPS servers. The HTTPS test requires OpenSSL and FFmpeg.

For a live audio receiver, use **Ctrl+N** with an address such as `rtp://127.0.0.1:5004` (local UDP bind address) or an `rtsp://` session URL. RTP accepts static payload types 0, 8, 10 and 11, including IPv4 multicast. RTSP negotiates one PCMA, PCMU or L16 mono/stereo audio track using RTSP/1.0 and interleaved TCP. After the first packet, UDP audio and H.264 playback wait for missing sequence numbers until the oldest buffered packet reaches 40 ms or 32 packets accumulate. In-order packets pass through immediately. Duplicate or late packets are ignored and timestamp gaps up to half a second are filled with silence. For live H.264 video, open an RTSP video session or use a dynamic payload number such as `rtp://127.0.0.1:5004?h264=96`. Single NAL, STAP-A and FU-A packets are supported, with parameter sets from SDP or in band. Packet loss requires a new keyframe. Use low-delay streams in display order with a fixed frame rate signaled in the SPS. RTSP negotiates the first supported track of each kind and plays them together. Interleaved RTCP sender reports align the initial audio and video timestamps with up to two seconds of correction. The player replies with receiver reports and a session-local CNAME. Without reports, the first audio sample and first decoded video frame share a starting point. Video lookahead while waiting for audio is bounded at three pictures, 4096 packets or 8 MiB. Missing audio is padded with silence. Continuous clock drift correction, standalone UDP RTCP, authentication, adaptive jitter buffering and long-session keepalives remain open.

Under **File → Open from → Local media servers**, Bear Player sends an IPv4 SSDP MediaServer search on demand. Select a server by address and navigate its UPnP AV ContentDirectory folders. Select a track to open its HTTP resource with the normal network player. Discovery, control and advertised resource addresses require the responding private, link-local or loopback IP. Use trusted networks and servers. DLNA servers must offer ordinary HTTP resources the player can decode. This client does not advertise itself as a renderer or transcode media.

### Desktop media controls

Play/Pause, Stop, Previous and Next work while editing text. Holding
a media key ignores repeated key-down events. Stop pauses the device,
clears queued sound and rewinds a file to zero. It also cancels a
pending file open. For live playback Stop disconnects the source and
Play reconnects. Linux clients see Stopped after Stop and Paused after
Pause, even when both positions are zero.

On Linux, the player registers `org.mpris.MediaPlayer2.bearplayer` on the session bus. Playback, volume, rate, previous/next, shuffle, repeat, seeking, metadata and opening URIs work with MPRIS clients. Private mode replaces the track title with Bear Player. The StatusNotifierItem icon requires a desktop with a tray host. Bear Player registers the icon when the host appears and registers it again if the panel restarts. Click to minimize or restore, middle-click to play or pause, and scroll to adjust volume. A missing session bus does not prevent playback.

The Windows notification icon supports minimize/restore, middle-click playback and a right-click menu for transport and quit. Bear Player restores the icon after Explorer restarts and retries every five seconds while the tray is unavailable. Hotkeys remain independent of icon registration. With media loaded and the Windows player in the background, the tray window requests Play/Pause, Stop, Previous and Next system hotkeys. Keys owned by another application may be unavailable. Returning to the player releases those registrations and SDL handles the keys. On Linux, desktop shortcuts can use MPRIS. The Linux session test runs under a private D-Bus session. Physical tray presentation and global key routing still need desktop testing.

### DVD folders

Open an unencrypted VIDEO_TS directory, its parent folder or VIDEO_TS.IFO. Each title becomes a queue item. Opening VTS_nn_0.IFO limits the queue to that title set. **Video → DVD menu** lists titles and direct disc or root menu button destinations. **J** opens the selected title’s chapters. The indexed reader seeks across split VOBs without merging them on disk.

For titles with separate or interleaved angles, choose an angle in the DVD menu to restart the title with that camera. Chapter buttons within the title retain the angle.

When the menu contains an MPEG still or starts with an independently decodable picture, the player displays it beside the controls. Animated menus loop the indexed MPEG pictures in the first highlighted cell, up to the next new button group or the 4 MiB scan limit. A damaged continuation holds the last picture. The first menu subpicture stream uses the first menu program chain’s palette, with the selected button’s color and opacity applied inside its bounds. Click an outlined region to follow its destination. The root menu takes priority over the disc menu. The text list remains available on small screens or when the picture cannot be decoded.

The player provides native text controls for JumpTT, JumpVTS_TT and JumpVTS_PTT buttons from the first highlighted navigation pack in the first 4 MiB of each menu VOB. The menu evaluates direct jump conditions when opened using the current angle, title, chapter and button numbers. It hides jumps that require unknown registers. LinkPGCN buttons can follow pre-commands in the first menu language unit. Each button runs in a trial register bank with a 256-instruction limit. Selecting a valid button commits its register changes for the current disc. Opening a different disc or non-DVD media resets them. Supported paths use moves, arithmetic, bitwise operations, conditional Goto and direct jumps. At title entry and natural completion, the player evaluates the first program chain’s pre-commands and the last chain’s post-commands respectively. Supported branches include direct title and chapter jumps and LinkPGCN, LinkPGN and LinkPTTN destinations that map to indexed chapters. Entry chains stop at a repeated title or after 16 titles. Repeat and manual track changes take priority. Seamless camera switching, mid-title cell commands and general VM execution remain unsupported. Use a mounted directory for disc images.

### File handling

The [crate root](src/lib.rs) and platform modules define where unsafe operations are permitted, including sample processing, shared buffers, graphics and operating system calls. The player uses external tools for network transfers, file dialogs, optional antivirus scans and user-requested updates.

For ordinary desktop playback, the parent opens a regular file read-only or first downloads a finite network source to a temporary file. It starts [a worker](src/isolation/mod.rs) with a read-only handle and two pipes. [The protocol](src/engine/isolated.rs) checks metadata, timestamps and lengths before the desktop accepts frames and audio. Each decoder has a 3 GiB limit. A monitor terminates the worker if the initial open exceeds 90 seconds or an individual decode request exceeds 20 seconds. Idle time between requests is unrestricted. A failed worker never triggers an automatic in-process retry.

| System | Required isolation |
|---|---|
| [Linux](src/isolation/linux.rs), x86-64 and ARM64 | The worker sets `RLIMIT_AS` and `no_new_privs`, then installs a seccomp filter that excludes opening files, starting programs and creating sockets. Landlock adds filesystem restrictions where available. |
| [Windows](src/isolation/windows.rs) | Each worker gets a fresh least-privilege AppContainer with no capabilities. A job object limits committed memory, allows one process and terminates it when the job closes. The temporary directory must support persistent access controls for the private copy of the executable. |

A separate cover image gets its own read-only handle and worker. The parent handles network requests, playlist imports, separate captions, chapter files and repairs. Live streams and DVD titles use the in-process decoder. The library API and examples also run in-process. Starting the desktop with `--compatibility` opts out of worker isolation and its memory and time limits while scanning is off. Isolated playback skips the user’s disk seek cache and uses local subtitle fonts in place of embedded fonts.

Enable [scanning](src/antivirus.rs) for the current session with `--scan` or **File → Scan before playback**. The player asks Microsoft Defender on Windows or ClamAV's `clamscan` on Linux to check each media file before decoding. It blocks playback for unsuccessful scans, a missing scanner, a timeout of 180 seconds or a detected change to the file during scanning. The Linux input limit is 2,047 MiB with scanning enabled. Scanning takes precedence over `--compatibility`. It requires isolated decoding for new files and blocks opening live streams and DVD titles. The scanner runs separately from the restricted decoder.

On Linux, **Apply selected** registers MIME types. Aliases such as JPG and JPEG share a single choice. Bear Player creates a per-user launcher and adds missing raw media patterns under `XDG_DATA_HOME`. This requires GIO and shared-mime-info.

### Licensing

See [LICENSE](LICENSE), [numerical data and references](docs/DECODERS.md#numerical-data-and-references) and [third-party notices](THIRD-PARTY.txt).
