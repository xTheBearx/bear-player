# <img src="packaging/icon.png" width="48" alt=""> Bear Player

Bear Player is a free media player for Windows and Linux. Drag in a movie, a music folder or a playlist to start playing. You can also watch a video while it downloads, adjust subtitles as you watch and recover footage from damaged recordings.

[Download Bear Player](https://github.com/xTheBearx/bear-player/releases/latest) · [Protections](#protection-against-harmful-media-files) · [Play a file](#playback) · [Keyboard shortcuts](#controls) · [Subtitles](#captions) · [Repair a recording](#repair-a-recording)

## Installation and updates

On the [latest release page](https://github.com/xTheBearx/bear-player/releases/latest), choose the download for your computer.

| System | Download | How to install |
|---|---|---|
| Windows, 64-bit Intel or AMD | `bear-player-setup.exe` | Run the installer. It installs for your account and offers a desktop shortcut. |
| Debian 8+, Ubuntu 16.04+ or Linux Mint 18+, 64-bit Intel or AMD | File ending in `_amd64.deb` | Open it in your software installer and choose **Install**. |
| Debian 9+ or Ubuntu 16.04+, ARM64 | File ending in `_arm64.deb` | Open it in your software installer and choose **Install**. |

On Windows you can also download `bear-player.exe` and run it without installing. Installing Bear Player leaves your [default apps](#default-applications) unchanged.

**To update**, choose **File → Check for updates…** and then **Open installer and quit**. Bear Player verifies the download before closing. Confirm the upgrade in the installer. If verification fails, the player stays open. If a release has just appeared, the installers may still be uploading.

## Protection against harmful media files

**Use files from sources you trust.** These checks reduce risk, but no player or antivirus can guarantee a file is safe. The isolated decoder, playlist approval prompt and optional antivirus check are new since [v0.6.4](https://github.com/xTheBearx/bear-player/releases/tag/v0.6.4).

| Risk | What Bear Player does |
|---|---|
| Access to other files or the network | Starts a separate decoder with read-only access to the chosen file. The player grants it no network access or permission to browse your folders. If the decoder can't start, playback stops. |
| A frozen decoder or excessive memory use | Limits each decoder to 3 GiB of memory, 90 seconds to open a file and 20 seconds per playback request. You can pause as long as you like. Larger movies can still play. |
| Damaged or misleading data | Uses Rust's memory checks, validates sizes and frame dimensions, limits buffered pictures and sound, and reports decoding errors. Where possible, it skips damaged sections. Repair saves a separate copy. |
| Unexpected network connections | Asks before adding network addresses from a local or saved playlist to the queue. This includes Windows shares on another computer. Choose **Open local files only** for a mixed playlist or press **Esc** to cancel. Approval applies to that import only. |
| Oversized playlists or captions | Limits local playlist files to 16 MiB and separate text subtitle files to 32 MiB each. |
| Unwanted programs | Reads media and captions as data. On Windows, it restricts where it looks for system libraries and helper programs. Hardware decoding is off by default. |
| Altered updates | Checks the signed installer list, version, size and checksum before offering to run an update. |

**Optional antivirus check.** Before opening a file, choose **File → Scan before playback**. This turns on scanning for this session using Microsoft Defender on Windows or ClamAV on Linux. Keep the scanner and its definitions up to date. If the scanner is missing, reports a threat or can't complete the scan, playback is blocked. On Linux this includes files larger than 2,047 MiB.

**What’s covered.** Ordinary files and completed web downloads use the restricted decoder. Live streams and DVD titles play outside it. You can't open them while scanning is on. Separate subtitles, playlists and repairs are handled outside the decoder and aren't covered by the playback scan.

**Compatibility mode.** Isolation needs Windows AppContainer support or Linux system call filtering. Starting Bear Player with `--compatibility` turns off decoder isolation and its limits and makes hardware decoding available. Use it only with trusted media. While scanning is on, new files always use the restricted decoder.

## Safety and privacy

| What you open or save | What to expect |
|---|---|
| Recent files | History is off by default. Enable **Recent → Remember recently played files** to save up to 20 local paths and positions. **Recent → Continue watching** lists unfinished items. Turn history off or choose **Clear the list** to remove saved entries. |
| Shared playlists and bookmarks | Saved playlists can include full file paths. A saved web address can include private information after the `?`. Check these details before sharing. |
| Updates | Bear Player checks for updates only when you ask. |

For a private session, start Bear Player with `--private`. It skips saved settings, history, bookmarks and seek indexes. Your operating system can still remember files opened through its file picker. Changes you make to default apps still apply.

<details>
<summary>Windows publisher warning and certificate fingerprint</summary>

Bear Player uses a self-signed certificate, so Windows may show an unknown publisher warning. If you're checking the [release certificate](https://github.com/xTheBearx/bear-player/blob/main/packaging/Bear-Player.cer), compare its SHA-256 fingerprint with this value.

`BB9A2D07A240F1B9DB037D6EACB435CCD126DFADC01C26DF794CA750CBE9CD9D`

</details>

## Playback

1. Drag a file onto the window, or press **Ctrl+O** to open files. **Ctrl+D** opens a folder in name order without including subfolders.
2. Press **Space** to pause or resume. Hover over the timeline for a preview of a local video, then click or drag to jump to a different point, even while paused.
3. Double-click the picture for fullscreen, even while you're working in another program. Move the mouse to bring the controls back. Press **Esc** to leave fullscreen.

**Open** replaces the queue. To add more files without clearing it, drag them onto the window or press **Ctrl+A**.

### What can I play?

| Media | Common examples |
|---|---|
| Video | MP4, MKV, WebM, MOV, AVI, WMV, MPEG and unencrypted DVD folders |
| Music | MP3, AAC, M4A, FLAC, WAV, Ogg Vorbis and Opus |
| Images and slideshows | JPEG, PNG, BMP and animated GIF |
| Playlists | M3U, M3U8 and PLS |

Files with the same extension can use different audio and video formats. If a file won't play, press **Ctrl+I** to see its details and compare them with the [full format list](DECODERS.md#playback). You can copy the details even if playback fails.

## Controls

| Action | Shortcut |
|---|---|
| Play or pause / stop | **Space** / **S** |
| Jump back or forward 5 seconds | **←** / **→** |
| Jump back or forward 1 minute | **Ctrl+←** / **Ctrl+→** |
| Adjust volume, up to 150% | **↑** or **↓**, or scroll over the picture |
| Mute or unmute | **M** |
| Previous / next item | **P** / **N** |
| Slower / faster | **−** / **+** |
| Step back / forward one frame | Comma / period |
| Mark the start and end of a loop | `[` then `]` |
| Clear the loop | Backslash |
| Show or hide the queue | **Q** |
| Fullscreen / picture in picture | **F** or **F11** / **Y** |
| Quit | **Ctrl+Q** |

### Desktop

Choose **Split** (**1**) for video beside the queue, **Cinema** (**2**) for a full-width picture or **Compact** (**3**) for a small preview above the list. Switch layouts without losing your place. Use **View** to change the theme or accent color, and **View → Interface size** to make everything larger or smaller.

### Picture and chapters

Press **V** to rotate, crop, zoom or adjust the picture. **Reset picture** restores the original settings. Press **J** to choose a chapter or **Page Up** and **Page Down** to move between chapters.

**F8** saves a PNG of the current frame without captions. **F9** saves a sheet of 12 previews from a single local video. Both go beside the video, so the folder must be writable.

### Audio

Press **A** for audio options or **B** to cycle through available tracks. Choose **Audio → Output and channels** to switch speakers or headphones. Films with surround sound play each channel from its own speaker if the device has 5.1 or 7.1 speakers, and as a stereo mix otherwise. Stereo sound stays in front unless you choose 5.1 or 7.1 there, which spreads it over all speakers.

Press **Ctrl+E** for the equalizer and night mode. If voices don't match the picture, adjust **Sound delay**. Double-click the slider to reset it.

## Captions

Put a subtitle file beside the video using the same base name, such as `movie.mkv` and `movie.en.srt`. You can also drop the subtitle file onto the player or press **T** and choose **Load subtitles…**.

- Press **C** to show or hide subtitles. Use **Captions → Appearance…** to change their size, color or position. Choose **Second track…** to display a translation as well.
- Press **G** to show captions earlier or **H** to show them later. If the timing drifts, pause at a spoken line, choose **Sync cue to current time** and select that line. Repeat near the end to correct the drift.
- Press **F4** to search for a phrase. **F5** and **F6** jump to the previous or next line.

## Playlists and library

Drag rows to reorder the queue. Click the cross on a row to remove it from the list. The file stays on disk.

- **Find a file.** Press **Ctrl+F** to filter by name. Playback still follows the full queue.
- **Save a playlist.** Press **Ctrl+S** to save as M3U, M3U8 or PLS. Open it later under **File → Queue and playlists**.
- **Switch queues.** Press **Ctrl+T** for a new queue and **Ctrl+Tab** to switch. Each remembers its own position while the app is open.
- **Bookmark a moment.** Press **Ctrl+B** to name a position. **Ctrl+L** opens the menu with bookmarks, saved playlists and sorting options.
- **Shuffle or repeat.** Press **X** to shuffle. Press **R** to cycle through repeating one item, repeating the queue and turning repeat off.

### Slideshows

Open a folder of pictures. Each still image stays on screen for five seconds by default. Press **I** to change the interval, **Space** to hold an image and **P** or **N** to move between pictures.

## Partly downloaded files

Open the file while it downloads, including files ending in `.part`, `.crdownload` or `.!qB`. The timeline marks gaps. Bear Player skips them by default. Turn off **Playback → Skip missing parts** if you'd prefer to wait.

Press **Ctrl+R** to reload newly downloaded parts. Some videos need the beginning or end of the file before they can play. If so, the player tells you which part is missing.

### Repair a recording

Choose **File → This file → Repair**. Bear Player looks for intact sections and saves a separate copy with **(repaired)** in the name beside the original. The original stays unchanged.

For H.265 (HEVC) recordings, automatic repair looks for the original bit
depth in surviving video settings, encoder notes and picture checksums.
It copies the recovered video without re-encoding it.

If Bear Player reports **Bit depth uncertain**, both 8-bit and 10-bit
copies may play, but the colours or fine detail can look different. You
can save the other copy when prompted, or reopen the damaged file and
choose **File → This file → HEVC repair…**.

- Choose **8-bit** or **10-bit** if you know how the video was recorded.
- Choose **Save both if uncertain** to compare both copies in the queue.
  Allow enough disk space for two copies. If the depth is known, Bear
  Player saves one copy.

These choices apply only to the current repair. If you have a working
recording made with the same settings, **Repair with a healthy file…**
can supply missing information. Repair cannot recreate missing footage.

## Open network media

- **Web address.** Press **Ctrl+N**, paste the address and press **Enter**. For live radio, use **Ctrl+Enter**. You can pause and resume live radio, but you can't skip ahead.
- **Media server.** On a trusted network, choose **File → Open from → Local media servers**. Pick a server, browse its folders and select a file.

### DVD folders

Open an unencrypted `VIDEO_TS` folder, its parent folder or `VIDEO_TS.IFO`. Use **Video → DVD menu** to choose a title or camera angle, and **J** for chapters. If a graphical menu is unavailable, try the text list.

## Default applications

Choose **File → Default apps…** and select the file types you want Bear Player to open.

- **Windows** — Click **Open Windows Settings**, then confirm Bear Player for each extension.
- **Linux** — Click **Apply selected**. Some extensions, such as JPG and JPEG, share a single choice.

To undo a choice, select another player in your system settings.

## More information

See the [full shortcut list](https://github.com/xTheBearx/bear-player/blob/main/DEVELOPMENT.md#controls) and [custom controls](https://github.com/xTheBearx/bear-player/blob/main/DEVELOPMENT.md#custom-controls) for more ways to use the player. The [developer guide](https://github.com/xTheBearx/bear-player/blob/main/DEVELOPMENT.md) covers building from source, testing and packaging.

## License

Copyright (C) 2026 xTheBearx and contributors

Bear Player is free software under the [GNU General Public License, version 3 or later](https://github.com/xTheBearx/bear-player/blob/main/LICENSE). It comes without any warranty. See the [third-party notices](THIRD-PARTY.txt) and [decoder credits](DECODERS.md#numerical-data-and-references) for the libraries and data used, including material from FFmpeg and x264. The license does not cover patents others may hold on media formats.
