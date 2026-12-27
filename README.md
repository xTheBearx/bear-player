# Bear Player

An early Rust desktop media player for Windows and Linux. Drop files onto the player or pass paths on the command line. The queue plays in order. Click a track to switch, scroll the list, or click the timeline to seek.

All audio and video decoding, container parsing, playlist parsing and caption timing are implemented in this repository. SDL2 provides windowing, events, RGB presentation and PCM output. Fontdue rasterizes interface text. There is no system codec fallback.

Version 0.4 adds H.264 temporal direct prediction, row-aligned slices, High 10 and partial interlaced playback. It also improves SBR high-frequency reconstruction and adds HE-AAC v2 parametric stereo. See [decoder limits and verification](DECODERS.md) and [format research](STANDARDS.md).

## Build and run

Use 64-bit Rust 1.93 or newer with Cargo.

- Windows: use the MSVC Rust toolchain, Visual Studio C++ Build Tools and CMake 3.31 on PATH. Cargo builds SDL2 from source. The release executable is in target/release/bear-player.exe.
- Linux (Debian, Ubuntu or Mint): install build-essential, libsdl2-dev and fonts-dejavu-core. The release executable is in target/release/bear-player.
- A functioning audio device is required. Set BEAR_FONT to the path of a TrueType font to override Segoe UI or DejaVu Sans.

```sh
cargo build --release --locked
cargo run --release -- "clip.avi" "album.m3u8"
```

## Playback

| Files | Implemented subset |
|---|---|
| MP3 | MPEG-1/2/2.5 Layer III at standard rates from 8 to 48 kHz, mono, stereo, mid/side, CBR or VBR |
| AAC / M4A | AAC-LC or HE-AAC v1/v2 (2× SBR), mono or stereo, ADTS or supported MP4 audio |
| H.264 / AVC | Annex B or length-prefixed AVC, 8–10 bit 4:2:0 I, P and B pictures, spatial and temporal direct, CAVLC or CABAC, limited MBAFF support |
| WAV | PCM 8/16/24/32, float 32/64, A-law and μ-law |
| AIFF, AU | Big-endian integer PCM, plus AU float and G.711 |
| FLAC and Ogg FLAC | Constant, verbatim, fixed and LPC subframes, Rice residuals, stereo decorrelation and frame CRC-16 |
| AVI | Flat movi list, BGR24/32, I420/IYUV or Motion JPEG, supported WAVE audio |
| MOV / MP4 | Constant-rate AVC with supported AAC, or a single constant-rate Motion JPEG track and/or compatible audio. MOV sowt/twos, raw 8-bit, G.711 or MP4 FLAC. AVC/AAC allows 32/64-bit chunk offsets. Other paths require 32-bit offsets. No fragmentation |
| MKV / MKA | Constant-rate AVC with AAC-LC, or Motion JPEG with FLAC or PCM. Video requires DefaultDuration. Known segment size, no lacing or other tracks |
| Y4M | 8-bit planar 420, 422, 444 or mono with limited-range BT.601 conversion |
| M3U, M3U8, PLS | UTF-8, local paths relative to the playlist. No nested expansion, streaming or HLS |
| SRT, WebVTT, SSA, ASS | External UTF-8 plain text cues. Same-stem lowercase files load automatically. Drop a subtitle file to replace them. Styling and positioning are not rendered |

Audio is mono or stereo. Motion JPEG needs baseline sequential frames with explicit Huffman tables, a single scan and no restart markers. Track playback assumes a shared zero origin and continuous samples. Only simple AAC start trims are handled in MP4. No embedded captions, disc menus, network playback, transcoding, capture or hardware decode.

## Large local files

The desktop uses Media::playback. WAV, AU, fixed-header Y4M, native FLAC with a declared sample count, MP3, ADTS AAC, Annex B AVC, and supported AVC/AAC MP4 and Matroska tracks can play without decoding the entire file first. Audio and video windows are bounded. Index memory grows with packet count. Displayed audio waveforms cover the current window.

Indexing, seeking and decoding run synchronously. Large inputs, distant seeks and high resolutions can stall the interface. This is local playback only. Other formats and the Media::open test API still use whole-file decoding with separate 512 MiB input, sample and frame limits. Use trusted files. Validation is incomplete, memory usage can exceed those limits, and playback speed changes pitch.

## Controls

| Action | Keys |
|---|---|
| Play or pause, stop | Space, S |
| Previous, next, repeat current | P, N, R |
| Seek five seconds | Left, Right |
| Volume, mute | Up, Down, M |
| Speed 0.25–3× | Minus, Equals |
| Toggle captions, earlier, later | C, G, H |
| Toggle fullscreen, quit | F, Escape |

## Verification

Set SDL_AUDIODRIVER=dummy to exercise transport without speakers. Run these commands from the repository root.

```sh
cargo test --locked
python tests/matrix.py
python tests/codecs.py
```

Python integration tests require FFmpeg with libx264 and MP3 encoding available. The first suite checks 15 wrapper and codec combinations. The second compares decoded samples and frames with an independent decoder and tests random access. FFmpeg is a test tool only. Linux CI runs both suites. Windows CI builds the desktop app and runs the Rust tests.

## Next priorities

Move indexing and decoding off the UI thread, handle variable presentation timestamps and embedded subtitles, extend interlaced AVC to field motion compensation, and add phase extensions and multichannel audio.
