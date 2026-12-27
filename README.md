# Bear Player

An early Rust desktop media player for Windows and Linux. Drop files onto the player or pass paths on the command line. The queue plays in order. Click a track to switch, scroll the list, or click the timeline to seek.

All audio and video decoding, container parsing, playlist parsing and caption timing are implemented in this repository. SDL2 provides windowing, events, RGB presentation and PCM output. Fontdue rasterizes interface text. There is no system codec fallback.

**This build does not play H.264, AAC, MP3, HEVC, Opus or VP9.** Most typical MP4 and MKV movies will therefore fail to open. See [format research and document requests](STANDARDS.md).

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
| WAV | PCM 8/16/24/32, float 32/64, A-law and μ-law |
| AIFF, AU | Big-endian integer PCM, plus AU float and G.711 |
| FLAC and Ogg FLAC | Constant, verbatim, fixed and LPC subframes, Rice residuals, stereo decorrelation and frame CRC-16 |
| AVI | Flat movi list, BGR24/32, I420/IYUV or Motion JPEG, supported WAVE audio |
| MOV / MP4 | Single constant-rate Motion JPEG track and/or compatible audio. MOV sowt/twos, raw 8-bit, G.711 or MP4 FLAC. Requires 32-bit chunk offsets and ordinary sample tables |
| MKV / MKA | Constant-rate V_MJPEG with DefaultDuration and/or FLAC or PCM. Known segment size, no lacing or other tracks |
| Y4M | 8-bit planar 420, 422, 444 or mono with limited-range BT.601 conversion |
| M3U, M3U8, PLS | UTF-8, local paths relative to the playlist. No nested expansion, streaming or HLS |
| SRT, WebVTT, SSA, ASS | External UTF-8 plain text cues. Same-stem lowercase files load automatically. Drop a subtitle file to replace them. Styling and positioning are not rendered |

Audio is mono or stereo. Motion JPEG needs baseline sequential frames with explicit Huffman tables, a single scan and no restart markers. Track playback starts at zero, ignores edit lists and timestamp gaps, and assumes continuous samples. No embedded captions, disc menus, network playback, transcoding, capture or hardware decode.

The prototype decodes a whole file synchronously before playback. Input, decoded stereo samples and RGB frames each have a separate 512 MiB limit. Peak memory can be much higher. Use short trusted clips. Large files can stall the interface, exceed memory or fail. Parsers have limited corruption checks. Playback speed changes pitch.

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

Run `cargo test --locked` with SDL_AUDIODRIVER=dummy for the transport test. Run `python tests/matrix.py` with Python 3 and FFmpeg available to create short synthetic test inputs. FFmpeg is only a fixture generator. The Rust example compares decoded PCM and frame fingerprints across containers and checks FLAC corruption rejection. This checks consistency across wrappers, not independent pixel accuracy or standards conformance.

## Development order

1. Move to bounded background demux and decoding, add per-track timestamps and seek indexes, test long clips and malformed inputs.
2. Add MP3 Layer III, AAC-LC and H.264 Baseline, then Main and High. Require independent conformance samples for each profile before advertising support.
3. Extend MP4 and Matroska track selection, embedded captions, chapters and variable frame rate. Add more lossless audio codecs, Vorbis, Opus, VP9, HEVC and AV1.
4. Expand playlists, network inputs, disc playback, filters, capture and conversion. Audit individual VLC modules against a pinned release.
