# <img src="packaging/icon.png" width="48" alt=""> Bear Player

An early Rust desktop media player for Windows and Linux. Drop files onto the player or pass paths on the command line. The queue plays in order. Click a track to switch, scroll the list (it stays where you leave it), or click the timeline to seek.

All audio and video decoding, container parsing, playlist parsing and caption timing are implemented in this repository. SDL2 provides windowing, events, RGB presentation and PCM output. It is the only library inside the player that is not written in Rust. On Linux, zbus speaks to the desktop for media keys and the tray. There is no system codec fallback.

The current development build adds background loading and decoding, variable-rate AVC playback, frame stepping and A–B repeat. See the [implementation checklist](ROADMAP.md). See [decoder limits and verification](DECODERS.md) and [format research](STANDARDS.md).

## Desktop

Start in **Split** with the playlist beside the video. Choose **Cinema** for a full-width picture and an optional queue drawer, or **Compact** for a short preview above the playlist. The switch under the menu bar and the keys 1, 2 and 3 change between them and preserve the playback position and pause state. **Queue** and **Details** at the right of it choose what the side panel shows. In fullscreen the picture fills the screen and the controls float over it: a title with the menu, a bar with the position and the main buttons, and the queue or the details on request. They are dark in either look and hide after three seconds of playback without input, unless the queue or the details are open.

A click on a title of the menu bar opens its menu. While one is open, moving the mouse to another title opens that one. The right end of the status bar shows the version.

- **File** opens files, folders or playlists. **Open from** leads to network addresses and media servers, **This file** to details, repair and subtitles, and **Queue and playlists** to all about the list. Open replaces the queue. Add and drag-and-drop append. Folders load recognized media in name order without descending into subfolders. Drag a row onto another row to reorder. The cross in a row takes that file out of the queue, and Delete the playing one. Files on disk stay.
- **Save playlist** writes UTF-8 M3U, M3U8 or PLS with absolute paths. Shuffle visits each entry once per cycle. Repeat cycles through one track, the entire queue and off.
- **Recent → Remember recently played files** is off by default. While it is off, nothing about the files you play is stored, and resume positions last until you quit. Turn it on to keep up to 20 paths with their positions. Turning it off again or choosing **Clear the list** deletes the stored list. A list written by version 0.5 or earlier stays untouched and unused until you turn the setting on or delete it in the same menu.
- **Details** or **Ctrl+I** describes the current file: container, duration, bit rates, codec with profile and level, picture size, frame rate, sample format, colours, sound, languages, tags, and the encoder and the program that wrote the file as far as the file names them. This also works for files that cannot be played. **Copy** puts the text on the clipboard. `cargo run --example details -- FILE` prints the same.
- **View** has dark colours, the default, and light ones, and an optional accent colour. Settings are stored in `bear-player/settings.txt` in APPDATA on Windows or XDG_CONFIG_HOME (normally ~/.config) on Linux. Private sessions keep changes in memory only.
- **Audio** switches between supported AAC tracks in MP4 and Matroska. **Captions** selects supported embedded text or external files such as movie.en.srt. Click or drag the timeline, including while paused.

Matroska and WebM films of 16 MB and more start before all of the file has been read. The player begins with the first seconds, jumps by the seek table of the file, and reads the rest in the background with half of the disk's time. Details shows the bit rate and the number of pictures once that is done. Files without a seek table, damaged files and partial downloads are read completely first. `python3 tests/quick.py` compares every picture and the sound with a complete reading.

Use `--portable` to store settings, the recent list if it is on, and seek indexes in a writable bear-player directory beside the executable. Use `--private` to skip reading and writing both, including in portable mode. These flags apply to Bear Player’s own data. They do not control OS file dialog history.

F3 shows the latest chunk decode time, ready frames, local decoded queue memory, stalls, skipped frames, recovery events, queued audio and estimated audio position minus the displayed frame timestamp. The estimate includes normal time spent displaying a frame. It excludes device latency. Memory excludes decoder reference pictures, worker buffers and process overhead.

## Partly downloaded files

Files with missing parts play as far as their data goes, whether the start, the middle or the end is missing. This covers downloads that reserve the full size and fill it out of order, and files that are cut off. Names ending in `.part`, `.crdownload`, `.!qB` and similar are recognized.

- The timeline marks missing stretches, and Details lists them with their times and share of the file.
- Playback jumps over missing stretches. Turn off **Playback → Skip missing parts** to wait through them instead.
- When playback reaches a gap or the end and the file has changed since, the player opens it again and goes on with the new data. **Ctrl+R** does this at any time.

Some formats describe their contents in one place only. An MP4 or MOV file needs its index, which is at the start or at the end. Matroska, FLV, FLAC, Opus and WAV files need their first few kilobytes. Without that part the player says which part to download first. AVI, MPEG-TS, MPEG-PS, MP3 and raw H.264, H.265 and MPEG video play without their start. Raw H.264 and H.265 files and formats without a clock play what is there without gaps in time.

**File → This file → Repair** rescues damaged recordings, for example after the battery of a camera ran out before it wrote the index of its MP4 or MOV file, or when most of a file was overwritten. The player searches the complete file for stretches of intact data, however far they lie behind damage, and finds out what they contain. It writes a copy named “(repaired)” beside the file, in which the good stretches follow each other with their sound in step, and plays that. The damaged file is not changed. The settings of the pictures come from the file itself, from other recordings in the same folder, from the usual settings of Apple devices or from trying what fits, and the result says which. Guessed settings can change colours slightly. **File → This file → Repair with a healthy file…** takes them from an intact recording of the same camera or program instead, which is the surest way. This works for H.264, H.265, ProRes and Motion JPEG pictures with AAC, Apple Lossless, MP3, AC-3, E-AC-3 or PCM sound in MP4 and MOV files, and for the contents of MPEG-TS, MPEG-PS, Matroska, WebM, AVI and FLV files, whose copies become Matroska files. MPG and AVI files with MPEG-1, MPEG-2, H.264, Xvid, DivX 4 and later, or Motion JPEG pictures can be repaired even if their header is lost. DivX 3 (MS-MPEG4) and HuffYUV pictures do not say their size, so without the header of the AVI file they need another recording of the same kind, in the same folder or chosen as the healthy file. Opus sound cannot be recovered from an MP4 file without an index. `python3 tests/repair.py` checks it.

`python3 tests/partial.py` damages 41 kinds of files in seven ways each and compares what is left with the whole file.

## Default applications

Open **File → Default apps**. Select individual types across Audio, Video, Images and Playlists. Each visit starts with an empty selection. Clear selection and Cancel leave your system defaults alone. Caption sidecars require a media file and are excluded.

- On Windows, choose **Open Windows Settings** to register Bear Player for the selected extensions under your user account. In Default apps, confirm Bear Player for each extension. On older Windows versions, search for the extension on that page.
- On Linux, choose **Apply selected**. The desktop uses MIME types, so aliases such as JPG and JPEG share one choice. Some desktops also recognize other extensions for the same type. Bear Player creates a per-user launcher and adds missing raw media patterns under XDG_DATA_HOME. This requires GIO and shared-mime-info.
- These explicit changes affect the operating system even in private mode. Keep the executable in its installed location. To undo a choice, select another application in system settings.

## Files from strangers

Films, captions, fonts, playlists and repairs all take their data from files that may have been made to do harm.

- All of these are read by the player's own code in Rust, which checks every access to memory. The compiler rejects unchecked access everywhere except in the modules that [src/lib.rs](src/lib.rs) and its neighbours mark: arithmetic on whole rows of samples, buffers shared by threads, graphics and the operating system.
- A damaged file ends with a message. A fault in a decoder stops that file and not the player.
- Nothing that a file says is ever run. The player starts only `curl`, file dialogs and the installer of an update that you asked for. On Windows these and all libraries come from the folder of the system, so that a program or a DLL that lies beside a film or in the download folder is not used.
- A playlist can lead to addresses on the Internet, which are opened when their turn comes. On Windows, entries on other computers of the network are left out until you open the playlist a second time, because Windows signs in to such a computer by itself.
- Hardware decoding hands the video to the driver of the graphics card, which is not part of this project. It is off by default.

`python3 tests/hostile.py` damages small files of every kind at random and plays or repairs them. It reports crashes, faults, endless loops, excessive memory and pictures of the wrong size. Give it `--cases` and `--jobs` for a longer run.

## Installation and updates

Download the installer for your platform from [GitHub Releases](https://github.com/xTheBearx/bear-player/releases). Run `bear-player-setup.exe` on 64-bit Windows. The wizard installs for your account, offers a desktop shortcut and can launch the player. On Linux, open the matching amd64 or arm64 `.deb` with a graphical package installer. It works on Debian 8 (9 on ARM64), Ubuntu 16.04, Linux Mint 18 and everything newer that is based on them. Installing Bear Player leaves existing file defaults alone.

Choose **File → Check for updates** to compare your installed version with the latest stable GitHub release. Checks run on demand, including in private mode. **Open installer and quit** downloads the matching installer, checks who signed it and verifies its length and SHA-256, then opens it and closes the player. Confirm the upgrade in the installer. On Linux, configure a package installer as the handler for `.deb` files. If a download or verification fails the player stays open. If a release has just appeared, wait for the installers to be published and check again.

The updater uses curl and needs public HTTPS access to GitHub. Every release has a list of its installers, `bear-player-update.txt`, with their SHA-256 and the version. It is signed with the key of the [certificate](packaging/Bear-Player.cer) that is built into the player. Without a valid signature for exactly that version and installer nothing is installed, on Windows and Linux alike. This stops installers that were exchanged on the release page and old ones under a new number. The key is a secret of this repository's `release-signing` environment, so it does not stop someone who controls the whole GitHub account and runs the signing job. Versions before 0.6.0 check the SHA-256 from GitHub only. No account tokens are needed. Downloading an update leaves a `bear-update-*` folder in the system temporary directory for the external installer. It can be removed after installation.

## Packages

The Windows installer is a per-user Inno Setup package with a Start menu entry and an uninstaller. The Linux package targets Debian-based desktops. `packaging/linux-old.sh` builds it in a container with Ubuntu 14.04, so that the player needs no newer C library than glibc 2.18, and with SDL inside, as old systems have one that is too old. It needs Docker, Rust 1.93, Python 3.11+ and dpkg. `python3 tests/distros.py` then installs the package on Debian 8 to 13 and Ubuntu 16.04 to 26.04 and plays a film on each. Ubuntu 14.04 itself is left out because its touch library stops every program of this kind. After an ordinary release build, `python3 packaging/linux.py` makes a package for systems as new as yours. The packager checks the extracted executable against the release binary. On Windows, build with `.\packaging\windows.ps1` in PowerShell (Inno Setup 6 or 7). The Windows packaging script tests installation and removal in a fresh temporary directory unless the account already has Bear Player installed.

### Self-signing on Windows

With Windows SDK `signtool.exe` on PATH, run `.\packaging\windows.ps1 -SelfSign` after building the release. The first run creates a three-year RSA code-signing certificate named `Bear Player (Self-Signed)` in the current user's Personal store. The private key stays on that machine. Later runs under the same account reuse the newest valid matching key. A new profile or an expired key produces a different fingerprint.

The script signs a copy of the player, the uninstaller and the setup program with SHA-256. It exports the public certificate to `target\release\Bear-Player.cer` and prints its SHA-256 fingerprint. No trust settings are changed. Self-signatures do not establish public publisher identity. Windows may display a warning. Verify against a fingerprint obtained separately from the download. These local builds have no trusted timestamp. Release automation uses a separate, persistent certificate.

### Tagged Windows releases

Publish a GitHub release for a tag matching the Cargo version, such as `v0.5.0`. Only published releases trigger the workflow. The release page then offers the installers together with the license and the notices of others. After the build and tests, a separate hosted Windows runner uses the `release-signing` environment, restricted to `v*` tags. The environment holds the password-protected PFX as the `BEAR_PFX_BASE64` secret, its independent `BEAR_PFX_PASSWORD` secret and the public `BEAR_CERT_SHA256` variable. Limit tag creation and workflow edits to trusted maintainers. A compromised signing job could access both secrets.

The job checks the fingerprint, signs the player, installer and uninstaller with SHA-256 and requests RFC 3161 timestamps. It temporarily trusts the public certificate only on the disposable runner. It removes the private key before testing installation. Signing or verification failure stops publication of the assets. End-user trust settings stay unchanged. The same job signs the list of installers for the updater with `packaging/update.ps1`, and the publishing job verifies that list with OpenSSL before it uploads anything.

The initial release certificate fingerprint (SHA-256) is `BB9A2D07A240F1B9DB037D6EACB435CCD126DFADC01C26DF794CA750CBE9CD9D`. Verify the release's `Bear-Player.cer` using `Get-FileHash .\Bear-Player.cer -Algorithm SHA256`. The downloadable certificate contains only the public key. GitHub secrets cannot be read back through the settings page. Keep a backup of the PFX and its password in a safe place that is not on GitHub. Players accept updates only from the certificate they were built with. If it has to change, put the new one into `packaging/Bear-Player.cer`. Users of older versions then have to install that release by hand once.

## Build and run

Use 64-bit Rust 1.93 or newer with Cargo.

- Windows: use the MSVC Rust toolchain, Visual Studio C++ Build Tools and CMake 3.31 on PATH. Cargo builds SDL2 from source. File dialogs use Windows PowerShell and Windows Forms. The release executable is in target/release/bear-player.exe.
- Linux (Debian, Ubuntu or Mint): install build-essential, libsdl2-dev, fonts-dejavu-core and zenity (or kdialog) for file dialogs. The release executable is in target/release/bear-player.
- Without a sound device the player stays silent, and it uses the first one that is connected later. The interface uses Segoe UI on Windows and the first of Inter, Noto Sans and DejaVu Sans on Linux. Set BEAR_FONT to the path of another TrueType font to override this.

```sh
cargo build --release --locked
cargo run --release -- "clip.avi" "album.m3u8"
```

## Playback

| Files | Implemented subset |
|---|---|
| MP2 | MPEG-1 and low-sample-rate MPEG-2 Layer II with indexed seeking |
| ASF video | WMV1, WMV2 and all of VC-1: WMV3 Simple and Main and WVC1 Advanced profile with progressive pictures, interlaced frames and fields. Indexed seeking and optional ASF audio |
| ASF audio | Indexed PCM, A-law, μ-law, MP2, MP3, AC-3 and WMA Standard v1 and v2, including variable blocks in v2 and a subset in v1. Experimental WMA Voice mono ten- and sixteen-pole comfort noise, fixed-codebook speech and adaptive speech types 2–16 with spectral denoising and pitch enhancement checked against seven Windows encoder profiles. Experimental WMA Lossless literal blocks, independent channel boundaries, joint stereo and one to eight prediction stages with resets and continuations, including unprefixed Windows profile 0x01a1. Experimental WMA Pro one- to eight-channel vector and run/level frames tested at 36 rates from 8 to 192 kHz in WAV and ASF. Low-rate 32 kHz profile 0x20c6 plays base audio only. See [decoder limits](DECODERS.md). |
| AC-3 and E-AC-3 | Indexed elementary streams, MPEG-TS, Matroska and DVD AC-3 in program streams. Stereo output. See [supported modes](DECODERS.md) |
| M1V, M2V, MPG, MPEG, VOB | MPEG-1 and MPEG-2 in 4:2:0, 4:2:2 and 4:4:4 with frame and field pictures and every prediction mode. Layer II/III and AC-3 audio in program streams |
| TS, MTS, M2TS | First program with H.264, H.265, H.266, MPEG-4 Part 2, MPEG-1/2 or VC-1 video and AAC (ADTS or LATM), AC-3, E-AC-3, DTS, Opus or Layer II/III audio |
| MP3 | MPEG-1/2/2.5 Layer III from 8 to 48 kHz, CBR, VBR and free format, tags, gapless trimming |
| AAC / M4A | AAC Main, LC and LTP and HE-AAC v1/v2 in every standard channel layout, mixed to stereo. ADTS, LATM in transport streams, or MP4. No SSR, ELD, LD or USAC |
| H.264 / AVC | Annex B or length-prefixed AVC. Baseline, Extended, Main, High, High 10, High 4:2:2, High 4:4:4 Predictive and CAVLC 4:4:4 Intra with 8–14 bits, frames, fields and mixed pairs. See [checks and limits](DECODERS.md) |
| DTS, DTS-HD | Core with extensions up to 7.1 channels and 96 kHz, lossless Master Audio up to 192 kHz and DTS Express, mixed to stereo, as raw streams and in WAV, AVI, Matroska, MP4, MPEG-TS and DVD files. See [checks and limits](DECODERS.md) |
| WAV / RF64 / BW64 | Integer PCM from 8 to 32 bits, float 32/64, A-law, μ-law, IMA and Microsoft ADPCM. Dolby Digital or DTS data stored as samples is decoded, other such data is reported instead of played as noise |
| AIFF, AU | Big-endian integer PCM, plus AU float and G.711 |
| Apple Lossless | 16, 20, 24 and 32 bit, one to eight channels, in MP4, MOV and Matroska |
| FLAC and Ogg FLAC | Constant, verbatim, fixed and LPC subframes, Rice residuals, stereo decorrelation and frame CRC-16 |
| AV1 | Main, High and Professional profiles with 8, 10 and 12 bits and film grain in IVF, OBU, WebM, Matroska and MP4, including fragmented MP4 |
| VP8 | All profiles in IVF, WebM, Matroska and AVI |
| VP9 | Profiles 0–3 with all chroma layouts and changing picture sizes in IVF, WebM, Matroska and MP4 |
| HEVC / H.265 | Main, Main 10, Main Still Picture and range extension profiles: 8–16 bits, monochrome, 4:2:0, 4:2:2 and 4:4:4, with all slice, tile and wavefront layouts. Annex B, MP4, Matroska and MPEG-TS. See [checks and limits](DECODERS.md) |
| VVC / H.266 | Main 10 and Main 10 4:4:4 with their still picture variants, 8–10 bits tested, with every coding tool. Raw files, MP4, MOV, Matroska, MPEG-TS, FLV and AVI. The lowest layer of layered streams is shown. See [checks and limits](DECODERS.md) |
| MPEG-4 Part 2 (Xvid, DivX) | Simple and Advanced Simple profiles with B pictures, global motion, quarter samples and interlaced coding in AVI, Matroska, MP4, MOV, 3GP, MPEG-TS and raw files. See [checks and limits](DECODERS.md) |
| MS-MPEG4, WMV1, WMV2 | Versions 1 to 3, known as DIV3, MP42 and MP43, and Windows Media Video 7 and 8 in AVI, Matroska and ASF |
| H.263, Sorenson Spark, VP6 | H.263 and H.263+ in AVI, 3GP and raw files, Spark and progressive VP6 in FLV and AVI |
| ProRes | 422 Proxy, LT, 422, HQ, 4444 and 4444 XQ, progressive and interlaced, in MOV, MP4, Matroska and MXF. Alpha is ignored. See [checks and limits](DECODERS.md) |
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
| PNG | Grayscale, RGB, indexed and alpha images. Packed samples, 8/16-bit, Adam7 and noninterlaced. Alpha composited on black. No animation or color profile transforms |
| BMP | Uncompressed Windows DIB, 1/4/8-bit palette, 16-bit RGB555, 24/32-bit BGR |
| GIF | GIF87a and GIF89a including animation, transparency, interlace and disposal. Plays one cycle per queue entry. Use Repeat 1 for continuous looping |
| Y4M | Planar 420, 422, 440, 444, 411 or mono with 8 to 16 bits |
| M3U, M3U8, PLS | UTF-8, local paths relative to the playlist. No nested expansion, streaming or HLS |
| SRT, WebVTT, SSA, ASS | External UTF-8 cues with selected ASS and SSA style fields. Same-stem sidecars are detected. Drop a subtitle file to select it |
| SUP and IDX/SUB | External Blu-ray PGS display sets and the first DVD VobSub track. Use the IDX file with its matching SUB file |

Decoded audio is mono or stereo. Decoded pictures are shown with 8 bits per channel. High dynamic range video is tone mapped. Text captions include MP4 tx3g and Matroska UTF-8, ASS or SSA BlockGroups. See DVD folders for limited disc navigation. Transcoding and hardware decode are unavailable.

The graphics card converts the colours of video, and turns, mirrors, crops and scales the picture. SDL converts ordinary video, which is 8-bit 4:2:0 in BT.601 or limited-range BT.709. A small colour program does the rest: 8 to 16 bits, 4:2:2 and 4:4:4, BT.2020 and high dynamic range (PQ and HLG), which is shown in standard range. The program needs Direct3D 9, which SDL chooses by default on Windows, Direct3D 11, or OpenGL 2 on Linux. The environment variable `SDL_RENDER_DRIVER` selects another one, such as `direct3d11`. Without them, or if the driver rejects the program, the processor converts such video. It also does so for interlaced pictures while they are filtered, changed brightness or colours, and comparisons. Turn off **Video → Colours on the graphics card** if a driver shows wrong colours. The entry is missing where SDL finds no card.

**Video → Decode on the graphics card** leaves the decoding of H.264, HEVC, VP9 and AV1 to the card as well. This is off at first. On Windows an AMD Radeon and a GeForce RTX 2060 gave exactly the pictures of the processor in H.264, HEVC and VP9. Intel cards, Linux drivers and AV1 have not been tried on real cards yet. It works with 8-bit 4:2:0 video, and with 10-bit video in HEVC, VP9 and AV1, as far as the card supports the codec. The processor decodes everything else, and takes over by itself when a card refuses a video. The details of the file show under **Decoded by** what is in use.

- Windows uses Direct3D 11 and the driver that is installed.
- Linux uses VA-API. Install `intel-media-va-driver`, or `mesa-va-drivers` for AMD. NVIDIA cards need the separate `nvidia-vaapi-driver`. Your user needs access to `/dev/dri/renderD128`, which usually means membership in the group `render`.
- With several cards the first one that can decode a video is used. `BEAR_CARD=2` takes the second.
- The pictures are copied back to memory, so that everything else works as before. The frame inspector shows no blocks for them.

`python3 tests/graphics.py` tests the card of a computer and saves a report in `tests/results/graphics`. It builds the player, draws in small windows with every renderer, and compares the pictures that the card decodes from the videos in `tests/graphics` with those of the processor. It downloads nothing besides what Cargo needs, and the report names the system, processor, cards and drivers, but no user, computer or folder.

Adaptive deinterlacing is on by default for interlaced AVC and Y4M marked top or bottom field first. Press D to cycle through weave, single-rate bob, vertical blend and adaptive filtering. The filter keeps the leading field and interpolates combed moving regions along local edges. It outputs one picture per pair. Decoded reference samples remain unchanged.

## Large local files

The desktop uses Media::playback. WAV, RF64, BW64, AU, fixed-header Y4M, native FLAC with a declared sample count, MP3, ADTS AAC, Annex B AVC, and supported AVC/AAC MP4 and Matroska tracks can play without decoding the entire file first. Audio and video windows are bounded. Index memory grows with packet count. Displayed audio waveforms cover the current window.

There is no single file duration cap. MP4 indexes up to 4 million samples per track. At 30 fps and 48 kHz AAC-LC with 1,024 samples per packet, video alone reaches roughly 37 hours and audio roughly 23 hours 42 minutes. Matroska shares the packet limit across audio and video, or roughly 14 hours 27 minutes at those rates. Annex B counts up to 4 million NAL start codes. These are theoretical ceilings. Metadata size and available memory can limit playback earlier.

The Linux suite exercises pause, forward and backward seek, resume, and track switching on sparse files larger than 4 GiB. The MP4 fixture places real video, AAC and timed text samples above the 32-bit offset limit using co64. RF64 and Y4M tests read known samples or frames past that boundary. An additional opt-in test runs a fully allocated 274-second MP4 through desktop playback, pause, seek and resume. See Verification below.

When playback falls behind, the player presents successive frames without the normal loop delay and limits queued audio lead. Sustained overload can slow playback or interrupt audio. A loader thread indexes media. A separate worker owns the active decoder. New open and seek requests replace pending ones and discard stale results. Large scans check for cancellation between blocks. An individual decode or file read can still delay a replacement. This is local playback only. Supported MKV and WebM files can exceed 512 MiB. The index accepts unknown-length segments and clusters, Xiph, fixed-size and EBML audio lacing, Motion JPEG video and PCM audio. Media::open uses indexed playback for large files. Whole-file decoding retains separate 512 MiB input, sample and frame limits. Use trusted files. Validation is incomplete, memory usage can exceed those limits, and unusual content can produce audible artifacts at extreme speeds.

## Audio

**Audio → Equalizer and effects** shows the equalizer as a line across the frequencies, with a point for every octave (10 bands) or third of an octave (31 bands). Drag a point, or draw across the graph to move all points on the way. While sound plays, bars behind the line show how loud each third of an octave is, on the scale at the right, where 0 dB is the loudest possible tone. Amber is what the equalizer, bass and treble add, and an outline is what they remove. Normalization, ReplayGain, dynamics and the volume come later and are not part of it. The settings of the 10 and the 31 bands are independent. Bass and treble apply broad filters. Changes are heard while the sound goes on, except for the sound delay, which starts from the same position again when you let go. The slider for the delay covers one second, and the keys and the mouse wheel go up to five. Normalization adjusts gain gradually from recent signal power. ReplayGain uses a track gain tag when found in the first MiB of ID3, FLAC or Ogg metadata. Dynamics offers compression and a night mode. **Show spectrum** replaces the waveform for audio-only tracks.

Use Earlier and Later for 50 ms audio adjustments up to five seconds. Audio outside the playback interval becomes silence. Speed changes use waveform similarity overlap-add for pitch preservation. This works best on sustained signals and can smear sharp transients.

**Audio → Output and channels** selects an SDL device or requests mono, stereo, 5.1 or 7.1 output. Surround is a stereo matrix upmix with a silent LFE channel. This does not decode discrete surround sources. The previous output stays active if the device rejects the new configuration.

Ordered audio-only queues preload the next entry at normal speed with zero audio offset and no A–B loop. Ready tracks share the output queue across the transition. Press Z to cycle through 1, 3 or 5 seconds of linear crossfade and off. The overlap is limited to half of either track. A slow open, encoder padding or an unavailable successor can still produce gaps.

## Playlists and library

The title row above the files has four controls. The name of the queue lists all open queues, each with a cross to close it, and makes new ones. The plus adds files, a folder or a network address to the end of the queue. The magnifier searches. The three dots hold sorting, filters, saved playlists, bookmarks and the ways to remove files. Ctrl+L opens the last menu, Ctrl+T makes a new queue and Ctrl+Tab goes to the next one. The queue that is shown is the one that plays. Each queue remembers its selection and playback position in memory, even in private mode. Two queues can resume the same file at different points. Closing another queue does not disturb playback.

Ctrl+F filters the visible queue by filename. Press Enter to retain the filter or Escape while typing to clear it. **Sort and filter** can also show audio, video or images only. Filters affect visibility and the entries exported by **Save the files shown here**. Playback still follows the full queue. Sort by name, episode number or extension, or reverse the current queue. Episode labels recognize S02E10 and 2x10.

Save a named snapshot or a smart playlist under **Saved playlists**. A smart playlist stores the filter and the folders represented by the queue, then scans them again when reopened. **Watch this folder for new files** checks every five seconds and appends newly discovered paths without removing existing entries. Monitoring ends when the queue is cleared or switched.

Ctrl+B records a named bookmark for a local file or a seekable network address. The bookmark stores the full address, including any query parameters. Live streams do not support bookmarks or A–B loops. **Recent → Continue watching** lists unfinished tracks. Named lists and bookmarks are local to the active profile and unavailable in private mode.

For audio, the player looks for compatible embedded JPEG/PNG images near the beginning of ID3 or FLAC data, then common cover and folder image filenames. For video, hover over the timeline for thumbnails.

## Slideshows

Open a folder or add still images to the queue. Each image displays for five seconds. Press I to cycle through 10, 15, 30, 1, 2, 3 and 5 seconds. Use Space to hold the current image, P and N to move between slides, and Repeat all to loop. Animated GIFs use frame delays instead. Images are decoded in memory with an 8192-pixel limit on either axis and a 512 MiB decoded frame budget.

## Picture and chapters

Open **Video** or press V. The menu changes rotation, horizontal mirroring, centered crop, display aspect and zoom. Discs, tapes and cameras often store pictures narrower than they are meant to look, and the player widens them as the file asks. Zoom, brightness, contrast, saturation and gamma have sliders. Reset picture restores the original geometry and colors. Y turns the current window into a small pinned picture. Press Y or Escape to restore it. Window managers may ignore pinning.

Hover over the timeline to preview a source frame without seeking. F8 saves the current filtered video pixels without captions or display scaling. F9 creates a 4 × 3 sheet of evenly spaced source frames. PNGs are saved beside the source using a timestamp. The directory needs to be writable. Wait for the save message before quitting. Previews and sheets open the media independently and may be slow on long GOPs.

Chapters appear on the timeline and in the J menu. The player reads MP4 chpl, top-level chapters from the first Matroska edition, and UTF-8 sidecars such as `movie.chapters`. Use one start time and title per line, for example `00:03:17.500 Opening credits`. A standalone number is in seconds.

## Captions

Press T to load or switch tracks. The player looks for matching captions in the background. A track you select takes priority over late search results. **Appearance** changes font, size, color, outline, backing and vertical position. **Second track** places a translation opposite the primary text. Preferred language comes from BEAR_SUBTITLE_LANG or LANG, matched against sidecar names such as `movie.en.srt` and Matroska language codes. Set BEAR_SUBTITLE_FONT to a local font to add it to the font selector.

Press F4, type a phrase and press Enter or click a result. F5 and F6 jump to adjacent text cues. For drifting subtitles, pause at the first spoken line, choose **Sync cue to current time** and select that line. Repeat at a later line. The first point corrects the offset and the second corrects the rate. Reset timing in Appearance. Both tracks share these corrections.

ASS and SSA support named styles and selected dialogue overrides for font, size, bold, primary color, outline and alignment. Overrides apply to the entire cue. Complex animation, drawing, karaoke, precise script scaling and arbitrary positioning remain unsupported. Matroska can supply up to eight compatible embedded fonts. Bitmap captions use their authored colors and coordinates. Cropped PGS objects, VobSub color changes and embedded bitmap tracks are outside the current subset.

## Controls

| Action | Keys |
|---|---|
| Split, Cinema, Compact | 1, 2, 3 |
| Open files, open folder, append files, save queue | Ctrl+O, Ctrl+D, Ctrl+A, Ctrl+S or Ctrl+Y |
| Show queue, remove current, shuffle | Q, Delete, X |
| File details, open the file again | Ctrl+I or Ctrl+J, Ctrl+R |
| View menu with colours | Ctrl+K |
| Audio menu, next audio track, caption menu | A, B, T |
| Equalizer and effects | Ctrl+E |
| Network address, with the one that was copied | Ctrl+N, Ctrl+V |
| Play or pause, stop | Space, S |
| Pause and step one frame backward or forward | Comma or Shift+E, period or E |
| Mark loop start, end and clear | Left bracket, right bracket, backslash |
| Toggle playback diagnostics | F3 |
| Previous, next, cycle repeat | P, N, R or L |
| Seek 5 seconds | Left, Right |
| Seek 3 seconds, 10 seconds, 1 minute, 5 minutes | Shift, Alt, Ctrl or Ctrl+Alt with Left, Right |
| Cycle audio crossfade | Z |
| Volume up to 150%, mute | Up, Down or the mouse wheel on the picture, M |
| Speed 0.25–3× | Minus, Equals or Plus |
| Picture options, cycle deinterlacing | V, D |
| Chapter menu, previous or next chapter | J, Page Up or Shift+P, Page Down or Shift+N |
| Save PNG frame or contact sheet | F8 or Shift+S, F9 |
| Picture in picture, pin or unpin window | Y, U |
| Toggle captions, earlier, later | C or Shift+V, G, H |
| Toggle fullscreen | F, F11 or a double click on the picture, also while another program is active |
| Close menu / leave fullscreen / quit | Escape |
| Quit | Ctrl+Q |

Where a key was free, it does the same as in VLC.

The volume goes up to 150%, and the slider has a mark at 100%. Beyond the mark, a limiter holds back passages that would become too loud, so that they do not crackle. On the full screen, the upper right corner shows the volume for a moment after every change, without bringing up the other controls.

In the menus for video and sound, Tab goes from slider to slider and the arrow keys move the chosen one. On the line of the equalizer Left and Right choose the frequency, Up and Down change it. The mouse wheel moves the slider under the mouse, unless the menu is longer than the window and has to scroll. A double click puts a slider or a point back.

## Custom controls

Copy [bindings.txt](packaging/bindings.txt) into the same directory as settings.txt and restart the player. Map an SDL key name with an optional Ctrl+ prefix or WheelUp / WheelDown to a command. Escape stays available for closing menus. Menus keep normal wheel scrolling. Private mode skips the file.

Supported commands include `pause`, `stop`, `next`, `previous`, `volume_up`, `volume_down`, `seek_forward`, `seek_backward`, `frame_forward`, `frame_backward`, `fullscreen`, `mute`, `captions`, `screenshot`, `queue`, `details`, `reload`, `slower`, `faster`, `open`, `repeat`, `shuffle`, `picture_in_picture`, `bookmark`, `search` and `disabled`. Play, stop, next and previous media keys work when SDL receives those events.

## Verification

All checks run on your own computer:

```sh
python3 tests/local.py --quick
python3 tests/local.py
```

The first command takes a few minutes and checks the format, the unit tests and the release build. The second adds the comparisons with FFmpeg, a check for 64-bit ARM, the Windows build with mingw-w64 and the unit tests of that build under Wine. Steps whose tools are missing are listed as skipped. Give a word to run single steps, as in `python3 tests/local.py windows`, and `--list` to see them all. The output of each step is kept in target/local.

GitHub workflows only run when a release is published. Nothing starts on a push or a pull request.

The steps can also be run directly. Set SDL_AUDIODRIVER=dummy to exercise transport without speakers. The transport test covers SDL file and text drops, the output menu, delayed caption reads, bookmarks and queue switching. It also checks the track details and playback clock after every crossfade setting.

On Windows, play a film and open **Audio → Output and channels**. Switch away with Alt+Tab, connect or disconnect an unused audio device and switch back. Check that the menu updates, the window responds and playback continues while moving and resizing it. Drop one file and then several files from Explorer and check the queue for each file.

```sh
cargo test --locked
python tests/matrix.py
python tests/stumble.py
python tests/restless.py
python tests/codecs.py
```

Python integration tests require FFmpeg with libx264 and MP3 encoding available. The first suite checks 15 wrapper and codec combinations. The second compares decoded samples and frames with an independent decoder and tests random access. FFmpeg is a test tool only.

`tests/stumble.py` plays Matroska files while the program and the file come late again and again, some of them damaged, and fails if playback ever stands still. `tests/restless.py` opens menus, chooses and switches to other programs at random, and fails if the window ever stops answering or the film does not go on.

Run `python tests/av1_matrix.py --full` for 36 generated AV1 sequences with and without encoder lookahead. This optional test needs FFmpeg with libaom and 8-, 10- and 12-bit encoding. It compares 720 displayed frames and checks indexed seeking. Omit `--full` for the 160×120 subset. Use `--full --delta-lf` for 18 five-frame sequences with adaptive quantization and superblock deblocking adjustments. Use `--motion` for rotation, zoom and pan playback and seek tests.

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

The generator writes 5,480 moving 960×544 AVC I_PCM frames at 20 fps plus a 48 kHz AAC tone. Both the generator and the Rust test check allocation on Linux. The test requires all 5,480 frames in sequence, renders through SDL, checks pause and resume and compares seek results with frames seen during continuous playback. It leaves the movie at the chosen path for reuse. The dummy audio clock can run at a different rate from wall time. See [test interpretation](DECODERS.md#test-interpretation) for the thresholds and limitations.

## Next priorities

See [ROADMAP.md](ROADMAP.md) for feature coverage and outstanding tests.


### Continuous playback

Set BEAR_SOAK to the same dense test movie and use the same SDL settings as the sustained test. Run `cargo test --release --locked --bin bear-player endurance -- --ignored --nocapture`. The two-hour test loops the movie, checks displayed frame order at each wrap and reports stalls and Linux resident memory every minute. Set BEAR_ENDURANCE_SECONDS to run a shorter smoke test.

### Resolution and file-size checks

Use dummy SDL drivers and run `cargo test --release --locked --bin bear-player display_matrix -- --ignored --nocapture` to exercise 720p, 1080p and 4K at 24, 25, 30, 50, 60 and 120 fps. Each short raw Y4M source has 12 different frames. The test verifies presentation order and pixel values while reporting actual speed. A successful order check does not imply real-time performance.

The Desktop and Large media workflows run only when a tagged GitHub release is published. Branch pushes, pull requests and tag pushes alone do not trigger them. The Two hour playback workflow never starts by itself: choose it under Actions on GitHub and press Run workflow.

The Large media workflow tests one fully allocated 1080p50 Y4M file at a time. To run locally, set BEAR_DENSE_GB to 10 or 25 and run `cargo test --release --locked --bin bear-player dense_movie -- --ignored --nocapture`. Provide free space in your temporary directory for the requested file plus overhead. Set the variable to 0 for a 128 MB smoke test. The test checks every frame number, a mid-playback pause, five paused seeks and final resume. The separate 4 GiB MP4 test covers AVC with audio.

### Automatic color and HDR

The renderer uses AVC video usability information, MP4 nclx/nclc or Matroska Colour metadata for 4:2:0 video. It supports full and limited range, BT.601, BT.709 and BT.2020 non-constant luminance. Untagged content keeps the limited-range BT.601 fallback. AVC metadata takes precedence. MPEG-2 sequence display information and full-range Y4M tags are also recognized.

PQ and HLG are mapped to 8-bit SDR for the desktop, thumbnails and captures. Conversion keeps the original AVC sample depth through the matrix and applies a highlight knee in linear light. The HLG reference display is 1,000 cd/m². This is a fixed rendering policy. Dynamic metadata, display profiling and native HDR output are unsupported.

### Compare and inspect

While a video is open, choose **Compare video** in the Video menu or press **F7**. Pick the reference file. Both views follow the primary timestamp on playback, pause, seek and stepping. Only the primary soundtrack plays. The reference holds its last frame if it finishes first. F7 closes the comparison. Each pane shows its source frame number.

**F10** cycles through frame information, motion vectors, a quantization grid and off. For indexed AVC files, the inspector shows picture type, bit depth, compressed packet bytes and the ratio to RGB24. Hover over a macroblock for the luma quantizer, transform size and motion at the central 4×4 partition in pixels. Cyan shows list 0, gold list 1. Green-to-red grid colors indicate increasing quantization. Reset rotation, mirror, crop and zoom to see the spatial overlay. Field and MBAFF pictures currently show frame data only. Other codecs provide basic timestamp, dimensions and frame rate.

### Open network media

Press **Ctrl+N**, paste an HTTP or HTTPS URL with **Ctrl+V**, then press **Enter** to download and open a seekable file. Use **Ctrl+Enter** for live MP3, MP2, AC-3 or ADTS AAC radio. Pause and resume are supported on radio. Seeking is disabled. The network menu sets the receive buffer for future transfers between 64 KiB and 4 MiB.

Network playback requires curl on PATH. curl handles transport only. The player decodes media in Rust. Desktop playlists can include HTTP and HTTPS entries. Prefix radio URLs with `radio+` in a playlist. The player excludes remote media from automatic history. Saving a playlist explicitly includes the URL.

Finite downloads use a temporary file deleted when playback releases it. Set BEAR_NETWORK_MIB to override the 8192 MiB transfer limit. The player reads the lowest advertised bitrate of a finite, unencrypted HLS playlist with same-origin MPEG-TS or packed audio segments. Static single-period DASH supports AVC and AAC via SegmentList or SegmentTemplate with explicit SegmentTimeline entries. It selects the first supported representation of each type. HLS also accepts a simple fragmented MP4 initialization map. Live HLS starts near the live edge, prefetches one segment and switches between same-resolution variants using measured transfer speed. It requires independently decodable constant-rate segments with aligned sequence numbers and stable audio/video formats. Live pause is supported within the server’s rolling window. Seeking is disabled. Expired segments are skipped on reload. Byte ranges, ad discontinuities and interleaved radio metadata are unsupported. The network tests use local HTTP and HTTPS servers. The HTTPS test requires OpenSSL and FFmpeg.

For a live audio receiver, use **Ctrl+N** with an address such as `rtp://127.0.0.1:5004` (local UDP bind address) or an `rtsp://` session URL. RTP accepts static payload types 0, 8, 10 and 11, including IPv4 multicast. RTSP negotiates one PCMA, PCMU or L16 mono/stereo audio track using RTSP/1.0 and interleaved TCP. After the first packet, UDP audio and H.264 playback wait for missing sequence numbers until the oldest buffered packet reaches 40 ms or 32 packets accumulate. In-order packets pass through immediately. Duplicate or late packets are ignored and timestamp gaps up to half a second are filled with silence. For live H.264 video, open an RTSP video session or use a dynamic payload number such as `rtp://127.0.0.1:5004?h264=96`. Single NAL, STAP-A and FU-A packets are supported, with parameter sets from SDP or in band. Packet loss requires a new keyframe. Use low-delay streams in display order with a fixed frame rate signaled in the SPS. RTSP negotiates the first supported track of each kind and plays them together. Interleaved RTCP sender reports align the initial audio and video timestamps with up to two seconds of correction. The player replies with receiver reports and a session-local CNAME. Without reports, the first audio sample and first decoded video frame share a starting point. Video lookahead while waiting for audio is bounded at three pictures, 4096 packets or 8 MiB. Missing audio is padded with silence. Continuous clock drift correction, standalone UDP RTCP, authentication, adaptive jitter buffering and long-session keepalives remain open.

### Desktop media controls

Play/Pause, Stop, Previous and Next work while editing text. Holding
a media key ignores repeated key-down events. Stop pauses the device,
clears queued sound and rewinds a file to zero. It also cancels a
pending file open. For live playback Stop disconnects the source and
Play reconnects. Linux clients see Stopped after Stop and Paused after
Pause, even when both positions are zero.

On Linux, run `cargo build --locked` and then
`dbus-run-session -- bash tests/mpris.sh` for a private session test.
With `python3-gi` installed for the system Python, two simulated tray
hosts check registration across a host restart, metadata, middle-click
and scroll commands. The test uses dummy SDL devices. Use the
[physical check](#physical-desktop-check) for real keys and icon visibility.

On Linux, the player registers `org.mpris.MediaPlayer2.bearplayer` on the session bus. Playback, volume, rate, previous/next, shuffle, repeat, seeking, metadata and opening URIs work with MPRIS clients. Private mode replaces the track title with Bear Player. The StatusNotifierItem icon requires a desktop with a tray host. Bear Player registers the icon when the host appears and registers it again if the panel restarts. Click to minimize or restore, middle-click to play or pause, and scroll to adjust volume. A missing session bus does not prevent playback.

The Windows notification icon supports minimize/restore, middle-click playback and a right-click menu for transport and quit. Bear Player restores the icon after Explorer restarts and retries every five seconds while the tray is unavailable. Hotkeys remain independent of icon registration. With media loaded and the Windows player in the background, the tray window requests Play/Pause, Stop, Previous and Next system hotkeys. Keys owned by another application may be unavailable. Returning to the player releases those registrations and SDL handles the keys. On Linux, desktop shortcuts can use MPRIS. The Linux session test runs under a private D-Bus session. Physical tray presentation and global key routing still need desktop testing.

Under **File → Open from → Local media servers**, Bear Player sends an IPv4 SSDP MediaServer search on demand. Select a server by address and navigate its UPnP AV ContentDirectory folders. Select a track to open its HTTP resource with the normal network player. Discovery, control and advertised resource addresses require the responding private, link-local or loopback IP. Use trusted networks and servers. DLNA servers must offer ordinary HTTP resources the player can decode. This client does not advertise itself as a renderer or transcode media.

### DVD folders

Open an unencrypted VIDEO_TS directory, its parent folder or VIDEO_TS.IFO. Each title becomes a queue item. Opening VTS_nn_0.IFO limits the queue to that title set. **Video → DVD menu** lists titles and direct disc or root menu button destinations. **J** opens the selected title’s chapters. The indexed reader seeks across split VOBs without merging them on disk.

For titles with separate or interleaved angles, choose an angle in the DVD menu to restart the title with that camera. Chapter buttons within the title retain the angle.

When the menu contains an MPEG still or starts with an independently decodable picture, the player displays it beside the controls. Animated menus loop the indexed MPEG pictures in the first highlighted cell, up to the next new button group or the 4 MiB scan limit. A damaged continuation holds the last picture. The first menu subpicture stream uses the first menu program chain’s palette, with the selected button’s color and opacity applied inside its bounds. Click an outlined region to follow its destination. The root menu takes priority over the disc menu. The text list remains available on small screens or when the picture cannot be decoded.

The player provides native text controls for JumpTT, JumpVTS_TT and JumpVTS_PTT buttons from the first highlighted navigation pack in the first 4 MiB of each menu VOB. The menu evaluates direct jump conditions when opened using the current angle, title, chapter and button numbers. It hides jumps that require unknown registers. LinkPGCN buttons can follow pre-commands in the first menu language unit. Each button runs in a trial register bank with a 256-instruction limit. Selecting a valid button commits its register changes for the current disc. Opening a different disc or non-DVD media resets them. Supported paths use moves, arithmetic, bitwise operations, conditional Goto and direct jumps. At title entry and natural completion, the player evaluates the first program chain’s pre-commands and the last chain’s post-commands respectively. Supported branches include direct title and chapter jumps and LinkPGCN, LinkPGN and LinkPTTN destinations that map to indexed chapters. Entry chains stop at a repeated title or after 16 titles. Repeat and manual track changes take priority. Seamless camera switching, mid-title cell commands and general VM execution remain unsupported. Use a mounted directory for disc images.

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

## License

Copyright (C) 2026 xTheBearx and contributors

Bear Player is free software: you can redistribute it and change it under the terms of the [GNU General Public License](LICENSE), version 3 or any later version. It comes without any warranty.

It contains tables from FFmpeg and x264, and some decoders were written with the source of FFmpeg as a reference. [DECODERS.md](DECODERS.md#numerical-data-and-references) says which, and [THIRD-PARTY.txt](THIRD-PARTY.txt) holds the notices of the authors and of the libraries in use. `python3 packaging/notices.py` writes that file anew after a change of dependencies. The license does not cover patents that others may hold on video and sound formats.
