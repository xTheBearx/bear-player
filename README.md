# <img src="packaging/icon.png" width="48" alt=""> Bear Player

Bear Player is a free media player for Windows and Linux. Drag in a movie,
a music folder or a playlist to start playing. Browse photos, adjust captions
while you watch, save a clip or recover footage from a damaged recording.

[Download Bear Player][download] · [Protections][protection]
· [Play a file](#playback) · [Keyboard shortcuts](#controls)
· [Preferences](#preferences) · [View photos](#viewing-photos)
· [Captions](#captions) · [Save a clip](#save-a-clip)
· [Repair a recording](#repair-a-recording)

[download]: https://github.com/xTheBearx/bear-player/releases/latest
[publisher]: https://github.com/xTheBearx/bear-player/blob/main/packaging/Bear-Windows.cer
[protection]: #protection-against-harmful-media-files

This guide covers Bear Player 0.6.9. **Help → About Bear Player** shows
your version and processor architecture. Select **Release notes** to read
about that version on GitHub.

![Dark split view with a paused video and seven queued files](docs/images/player-dark.png)

## Installation and updates

On the [latest release page](https://github.com/xTheBearx/bear-player/releases/latest), choose the download for your computer.

| System | Download | How to install |
|---|---|---|
| Windows, 64-bit Intel or AMD | `bear-player-setup.exe` | Run the installer. It installs for your account and offers a desktop shortcut. |
| Debian 8+, Ubuntu 16.04+ or Linux Mint 18+, 64-bit Intel or AMD | File ending in `_amd64.deb` | Open it in your software installer and choose **Install**. |
| Debian 9+ or Ubuntu 16.04+, ARM64 | File ending in `_arm64.deb` | Open it in your software installer and choose **Install**. |

On Windows you can also download `bear-player.exe` and run it without installing. Installing Bear Player leaves your [default apps](#default-applications) unchanged.

**Upgrading from 0.6.7 or earlier on Windows or Linux?** Install the
latest version manually from the [official downloads][download]. The signing key
changed, so older players that check signatures will reject the new update.
Check the [publisher fingerprint](#safety-and-privacy), close the player,
then run the installer for your system. Your settings and playlists stay
in place. For the standalone Windows player, replace the old executable.

For future updates, choose **Help → Check for updates…**. Compare the
installed and latest versions and choose **Release notes** for details.
Select **Download and verify**, then **Install and quit**. Cancel by
closing the dialog before installation starts. If you have edited a queue,
decide whether to save it first. Confirm the upgrade in the installer.
If verification fails, the player stays open.

For a portable or unmanaged copy, choose **Open download page** and
download the new version yourself.

[Read about protections and their limits][protection]

## Getting started

Open a local movie with **Ctrl+O** or drag a folder onto the player.
Use **Space** to pause and resume. In Split view, the queue on the right
shows what plays next. A still image stays on screen until you move on
or choose a duration. Press **F1** for the searchable offline guide.

## Playback

1. Drag a file onto the window, or press **Ctrl+O** to open files. **Ctrl+D**
   opens a folder in name order without including subfolders.
2. Press **Space** to pause or resume. Hover over a local video's timeline
   to preview a scene. In a wide window you can also see nearby frames.
   Click or drag to seek, even while paused. The last frame stays visible
   until the new one is ready. **Space** still pauses or resumes playback
   after you click the seek bar or adjust the volume slider.
3. Double-click the picture for fullscreen. Move the mouse to bring the
   controls back. Press **Esc** to leave fullscreen.

**Open** replaces the queue. To add more files without clearing it, drag
them onto the window or press **Ctrl+Shift+O**.

Press **F1** or choose **Help → How to use Bear Player** for a quick guide.
**View → Playback statistics** (**F3**) shows details during playback.

### If playback stalls

If the decoder stops unexpectedly, Bear Player can retry near the same
position. A repeat failure within ten seconds of that position stops the
retry. Live streams are excluded.

After a delay or display reset, choose **View → Diagnostics…**. Check
the time to the first frame, the last seek, dropped frames and decoder
restarts. **Copy report** puts the report on your clipboard for you to
share. It leaves out file names and addresses.

If the window stops responding for three seconds, Bear Player records the
last activity and up to 12 recent actions, such as opening a menu or losing
focus. Choose **Help → Open diagnostics folder** to inspect `events.log`
and its previous copy, `previous.log`. Each is limited to 256 KiB.
Private sessions skip these logs. No report is uploaded automatically.

### What can I play?

| Media | Common examples |
|---|---|
| Video | MP4, MKV, WebM, MOV, AVI, WMV, MPEG and unencrypted DVD folders |
| Music | MP3, AAC, M4A, FLAC, WAV, Ogg Vorbis and Opus |
| Photos and slideshows | JPEG, PNG, BMP, GIF, WebP, HEIC / HEIF, AVIF, APNG, TIFF, JPEG XL (JXL), ICO and TGA |
| Animated images | GIF, WebP, APNG, JPEG XL and supported HEIF and AVIF sequences |
| Playlists | M3U, M3U8 and PLS |

Files with the same extension can use different audio and video formats. If a file won't play, press **Ctrl+I** to see its details and compare them with the [full format list](docs/DECODERS.md#playback). You can copy the details even if playback fails.

## Controls

See [all keyboard shortcuts](docs/HELP.md#all-keys) or open **F1** and
search for a command. Press **Tab** and **Shift+Tab** to move focus.

### Using menus

Press **Ctrl+K** or choose **View → Search commands…** to find a command
by name. Type a few words in any order. Press **↑** or **↓** to choose
a result and **Enter** to run it. You can also click anywhere on a row.
Grey commands are unavailable. Press **Esc** or click **×** to cancel.

In **F1** Help, hold **Ctrl** and scroll over the article to adjust the
text size from 75% to 300%. **Ctrl+0** resets the article to 100%.

Point to or click a row marked **›** to open a list beside the menu.
Click the value you want. A check mark shows the current choice. For example,
choose **Playback → Playback speed → 1.5×** to speed up a video.

With a menu open, use **↑** and **↓** to move or **Home** and **End** to
jump to the first or last item. Press **→** to open a side menu and
**Enter** to choose. **←** or **Esc** returns to the main list.

### Desktop

The three buttons at the top left switch layouts without losing your place.
Choose **Split** (**Ctrl+1**) for video beside the queue, **Cinema**
(**Ctrl+2**) for a full-width picture or **Compact** (**Ctrl+3**) for a
small preview above the list. You can also press **Tab** to reach the
selected layout and use the arrow keys to switch. Use **View** to change
the theme or accent color.

On supported versions of Windows, the native title bar matches the selected
theme when you start Bear Player and when you change it. Choose **Follow
system theme** to track the Windows app color mode. Windows contrast themes
take precedence for the title bar.

### Preferences

Choose **View → Preferences…** or press **Ctrl+,**. Search for a
setting or choose a section. Use **Tab** and **Shift+Tab** to move
between settings. If a list is open, press **Enter** to choose the
highlighted value. Tabbing away closes the list without choosing it.

**Apply** saves the current changes and keeps Preferences open. **OK**
saves and closes. **Cancel** discards changes since the last save.

- **Appearance** previews Light, Dark, High contrast and System. The title
  bar changes when you save with **Apply** or **OK**. **Automatic**
  matches the desktop's interface size. You can also choose a fixed size
  from 100% to 300%.
- **Playback** controls skipping missing parts and using the graphics card
  for color conversion. Both options start enabled.
- **Toolbar** previews which buttons will appear. Play stays available.
  Choose **Restore toolbar defaults** to show all buttons again.
- **Keyboard shortcuts** lets you add a shortcut to a listed command.
  Select the command and press an unused key, optionally with **Ctrl**.
  Existing shortcuts stay in place. Select the command again and press
  **Backspace** to remove the extra shortcut. While assigning a key,
  **Esc** cancels just that assignment.

### Picture and chapters

Press **V** to adjust the picture. Open **Rotate**, **Crop** or
**Aspect ratio** and select the value you want. Drag the sliders to zoom
or adjust colors. For video, you can also choose a **Deinterlace** mode
or an overlay under **Frame inspector**. **Reset picture** restores the
original picture settings.

Press **J** to choose a chapter or **Page Up** and **Page Down** to move
between chapters.

**F8** saves a PNG of the current frame without captions. **F9** saves a sheet of 12 previews from a single local video. Both go beside the original file, so the folder must be writable.

### Hardware decoding

Leave **Video → Colours on the graphics card** on to let the GPU handle
colour conversion while the decoder stays isolated.

For a trusted local video, choose **Video → Decode on the graphics card**.
This turns off decoder isolation and its resource limits for the videos
you approve, even if your graphics card cannot decode the format and the
processor takes over. Keep isolation on for unfamiliar files.

- **Cancel** keeps your current settings. Esc and Enter also cancel.
- **Enable for this file** applies to the current video until you change
  queue items. Opening the same file again requires fresh approval.
- **Enable for this session** also applies to subsequent local videos,
  including ones a playlist opens automatically. Choose this only if
  you trust those videos. Approval expires when you quit.

Choose **Decode on the graphics card** again to turn it off. Bear Player
reopens the current video at the same position and keeps it paused if
you paused it. You do not need to restart the player.

**File → Scan before playback** ends any approval and requires isolation.
Turning scanning off leaves hardware decoding off. Check the current
decoder isolation status in **View → Diagnostics…**.

### Windows video acceleration

With both graphics options on, supported Windows systems can keep
decoded frames on the graphics card until they reach the screen. This
can help with high-resolution video. **View → Diagnostics…** shows
**Direct3D 11 shared texture** when this is active. NV12 means 8-bit
video and P010 means 10-bit video.

Bear Player uses regular playback if the driver, format or picture
adjustments prevent sharing. If colours look wrong, turn off **Colours
on the graphics card**. That affects colour conversion only. Turn off
**Decode on the graphics card** to restore isolation.

### Audio

Press **A** and choose an audio track, or press **B** for the next track.
Under **Audio → Crossfade**, choose 1, 3 or 5 seconds to blend tracks
or **0 s** to turn crossfading off.

Bear Player opens the sound device when a track needs it. You can view
photos and play silent videos without keeping an audio queue running.
Pausing keeps the device ready for a quick resume for up to 30 seconds.

Choose **Audio → Output and channels** to switch speakers or headphones.
Films with surround sound play each channel from its own speaker if the
device has 5.1 or 7.1 speakers, and as a stereo mix otherwise. Stereo sound
stays in front unless you choose 5.1 or 7.1 there, which spreads it over
all speakers.

Open **Audio → Equalizer and effects…** (**Ctrl+E**) to hear changes as
you make them. Choose **10 bands** or **31 bands** and drag the equalizer
line. For quieter listening, try **Night** under **Dynamics**. If voices
don't match the picture, adjust **Sound delay**. Double-click the slider
to reset it.

Press **Space** to pause or resume the preview. Choose **Apply** or press
**Enter** to keep your changes. Choose **Cancel** or press **Esc** to
restore the previous sound settings.

### Find quiet or black sections

Choose **Playback → Analyze waveform and black frames** for a seekable
local audio or video file up to 12 hours long. This reads the file in the
background and shows the sound level along the timeline. You can cancel
the analysis or clear the waveform from the same menu.

Once analysis finishes, open **Playback → Skip** and choose **Silence**
or **Black video** when available. **Off** is the default.
**Minimum gap** starts at 2 seconds and also offers 5 and 10 seconds.
Skipping can miss quiet dialogue or a dark scene. It pauses while loop
marks are set and leaves the end of the file alone. Changing the file or
audio track clears the analysis.

### Save a clip

1. Open a seekable local audio or video file and choose the audio track.
2. Press `[` at the start of the clip and `]` at the end. The marked
   section repeats so you can check it.
3. Choose **Playback → Export A–B segment**. The player saves a new file
   beside the original. Choose **Cancel segment export** to stop a job
   in progress. Press **Backslash** to clear the loop.

Bear Player copies samples or whole frames directly for supported PCM WAV
and 8-bit Y4M files. For other supported sources, audio saves as stereo
16-bit WAV and video as uncompressed, constant-frame-rate AVI with stereo
audio when present. These files can be large. Exports are limited to
512 MiB, with a maximum of 120,000 frames for AVI. Shorten the loop if
the clip is too large. Live streams and DVD titles are excluded.

## Captions

Put a subtitle file beside the video using the same base name, such as `movie.mkv` and `movie.en.srt`. You can also drop the subtitle file onto the player or press **T** and choose **Load subtitles…**.

- Press **C** to show or hide subtitles. To display a translation too,
  choose it under **Captions → Second track**.
- Press **G** to show captions earlier or **H** to show them later. If the timing drifts, pause at a spoken line, choose **Sync cue to current time** and select that line. Repeat near the end to correct the drift.
- Press **F4** to search for a phrase. **F5** and **F6** jump to the previous or next line.

Open **Captions → Appearance…** to preview text on the picture. Pick a
font, size, color, outline, background opacity and position.
**Reset appearance** previews the defaults. Choose **Apply** to keep the
result or **Cancel** to restore the original appearance.

Use **Tab** or **Shift+Tab** to move between controls. When two to four
fonts are available, including Auto, click a name or press **←** or **→**.
Point at a shortened name to see it in full. For longer lists, press
**Space**, then **↑** or **↓** and **Enter** to choose. **Esc** closes
the open list first. With the list closed, **Esc** discards your edits.

To estimate the subtitle delay, select the matching audio and captions,
then run **Playback → Analyze waveform and black frames**. Choose
**Captions → Estimate delay from audio**. Bear Player looks for sound
starting near the subtitle times. Check the result against speech and use
**Captions → Undo estimated delay** if needed. If there's no clear match,
use **Sync cue to current time**.

## Playlists and library

Drag rows to reorder the queue. Click the cross on a row to remove it from the list. The file stays on disk.

- **Find a file.** Press **Ctrl+F** to filter by name. Playback still follows the full queue.
- **Save a playlist.** Press **Ctrl+S** to save as M3U, M3U8 or PLS. Open it later under **File → Queue and playlists**.
- **Watch a folder.** Open a local file, press **Ctrl+L** and choose
  **Watch this folder for new files**. New files appear in the queue
  even while playback is paused. Clearing or switching queues stops
  monitoring.
- **Switch queues.** Press **Ctrl+T** for a new queue and **Ctrl+Tab** to switch. Each remembers its own position while the app is open.
- **Bookmark a moment.** Press **Ctrl+B** to name a position. **Ctrl+L** opens the menu with bookmarks, saved playlists and sorting options.
- **Shuffle or repeat.** Press **X** to shuffle. Click the repeat button
  or open **Playback → Repeat**. Choose **One** for the current item,
  **All** for the queue or **Off** to stop repeating. Press **R** for
  the next repeat mode.

Use **Ctrl+click** to select individual rows and **Shift+click** to
extend a range. **Ctrl+A** selects all visible rows. Undo an edit with
**Ctrl+Z** or redo it with **Ctrl+Y**.

Queue edits have their own undo history for each tab. You can reopen a
recently closed queue during the same session. When replacing or closing
an edited queue, choose whether to save, discard the edits or cancel.
Cancelling a save leaves your changes open. The player asks before
clearing Recent or deleting a session recovery record.

### Resume playback

Choose **Playback → Resume profile** to change how Bear Player uses a
remembered position during this session. **Default** continues at that
position. **Movies** backs up 5 seconds and **Audiobooks** backs up 10.
**Music** and **Photos** start at the beginning. Enable history under
**Recent** to remember positions between sessions. Opening a bookmark or
restoring an interrupted queue uses its own saved position.

If the player cannot read your history, it leaves the file untouched.
Back up and repair `history.txt` in your Bear Player settings folder, then
enable **Recent** again. Only clear the list if you want to discard it.
For an unreadable `settings.txt` or `bindings.txt`, close the player,
back up the file, correct it or move it aside, then restart. The folder is
`%APPDATA%\bear-player` on Windows and `$XDG_CONFIG_HOME/bear-player`
on Linux, usually `~/.config/bear-player`. Portable mode uses the
`bear-player` folder beside the executable.

### Viewing photos

Drop a photo or folder onto the window. Choose **Images** in the queue
filter to find pictures in a mixed playlist. While a photo is open, the
**Video** menu is called **Image**. Press **V** to open it.

- **Browse folder thumbnails** shows local pictures from the same folder,
  12 at a time. Click a picture or use the arrow keys and **Enter**.
  Scroll or press **Page Up** or **Page Down** to change pages. **Esc**
  returns to the current picture. Opening a picture outside the queue
  adds it to the end. The browser checks up to 8,192 folder entries.
  Thumbnails use the isolated decoder and respect the antivirus setting.
- **Image information…** shows dimensions and bit depth, plus camera,
  exposure, date and color details when available. The player reads the
  camera orientation and converts supported embedded RGB profiles to sRGB.
- To pick a TIFF page or ICO size, open **Image → Page or entry**.
  **Previous entry** and **Next entry** move one step at a time.
  Bear Player starts with the first TIFF page or a high-resolution icon.
- **Compare image…** (**F7**) opens another image alongside the first.
  Press **F7** again to close the comparison.
- Under **Background**, choose **Checkerboard**, **Black** or **White** to
  inspect transparency. The choice lasts for the session.

#### Zoom and large pictures

Hold **Ctrl** and scroll over a detail, or use **Image → Zoom** for up to
eight times the fitted size. Drag to pan. A small overview helps you find
your place. **Ctrl+Shift+1** selects **Actual pixels**. Press **Ctrl+0** or
choose **Image → Fit image** to center the whole photo. The next photo
starts fitted.

Large pictures may open as a reduced preview. Check **Image information…**
for the original size. In **Actual pixels**, supported single images load
more detail after you stop dragging. If you have rotated, cropped or
adjusted the picture, choose **Reset picture** and try **Ctrl+Shift+1** again.

#### Color and saving

Compatible graphics cards can use higher-precision samples for stills.
Bear Player adapts supported HDR photos for ordinary screens. The colors
and precision you see depend on the display and graphics settings.

Press **F8** to save a PNG of the open image with orientation and
transparency preserved. Zoom, background and picture adjustments affect
only the view. Higher-precision images save as 16-bit PNGs. When you see
**Reduced preview**, the PNG uses the preview dimensions.

### Slideshows

Still images open in **Manual** mode by default. The picture stays on
screen until you click **Previous** or **Next**, press **P** or **N**, or
choose another file. Bear Player may prepare the neighboring local pictures
in the queue for faster browsing. This stops in private mode and while
**Scan before playback** is on.

Choose **Image → Slideshow** and select 1, 2, 3, 5, 10, 15 or 30 seconds
per photo. You can also drag **Auto-advance**, which replaces the timeline
for still images, or press **I** for the next setting. In Manual mode,
**Play** or **Space** starts a five-second slideshow. Press **Space** again
to pause or resume.

Under **Image → Transition**, choose **Fade**, **Dissolve**, **Random**
or **None** (the default). To stop advancing, double-click the slider
or choose **Image → Slideshow → Manual**.

Videos and animated images keep their own timeline. Large supported
animations load frames as needed, so seeking can take a moment. Choose
**Playback → Repeat → One** to loop an animation.

## Partly downloaded files

Open the file while it downloads, including files ending in `.part`, `.crdownload` or `.!qB`. The timeline marks gaps. Bear Player skips them by default. Turn off **Playback → Skip missing parts** if you'd prefer to wait.

Press **Ctrl+R** to reload newly downloaded parts. Some videos need the beginning or end of the file before they can play. If so, the player tells you which part is missing.

### Repair a recording

Choose **File → This file → Repair**. Bear Player looks for intact
sections and saves a separate copy with **(repaired)** in the name beside
the original. It leaves the original unchanged. A working recording made
with the same settings can help. Choose **Repair with a healthy file…**
to supply one.

For H.265 (HEVC), the player copies recovered video without re-encoding
it. It preserves surviving colour and HDR information where possible.
Open **File → Repair activity…** to see what was saved, how much audio
and video was recovered and how Bear Player chose the bit depth.

| Bit depth result | What it means |
| --- | --- |
| **Verified** | A picture checksum matched this bit depth. |
| **Inferred** | Surviving settings or trial decodes pointed to this depth. |
| **Uncertain** | There was too little evidence to settle the choice. |
| **Manual** | The repair used the depth you selected. |

If colours or fine details look wrong, reopen the damaged recording and
choose **File → This file → HEVC repair…**.

- **Preview 8-bit vs 10-bit…** shows the same frame side by side without
  saving a copy. It needs a frame that can be read both ways.
- Choose **8-bit** or **10-bit** if you know the original recording settings.
- **Save both if uncertain** saves two copies when both interpretations
  are plausible. Allow space for both. Too little footage can prevent a
  comparison even when the depth is uncertain.
- Use **Advanced override…** only if you know the saved metadata is wrong.
  Confirm the warning first. The wrong choice can distort the picture.

For several recordings, add them to the queue and choose **File → Queue
and playlists → Repair queued files…**. Review the count and start the
batch. It uses automatic repair once per local path, skips web addresses
and leaves the queue and playback alone. **Repair activity…** shows
progress and individual results. Stopping keeps completed copies.

Repair checks the saved structure and samples key pictures for 8-bit and
10-bit HEVC. A successful check cannot guarantee every frame plays. Check
the copy before deleting anything. Missing footage and lost HDR information
cannot be recreated.

## Open network media

- **Web address.** Press **Ctrl+N** and paste the address. To adjust the
  **Receive buffer** before connecting, press **Tab** and select a size.
  Press **Enter** to open the address or **Ctrl+Enter** for live radio.
  You can pause and resume live radio, but you can't skip ahead.
- **Media server.** On a trusted network, choose **File → Open from → Local media servers**. Pick a server, browse its folders and select a file.

### DVD folders

Open an unencrypted `VIDEO_TS` folder, its parent folder or `VIDEO_TS.IFO`. Use **Video → DVD menu** to choose a title or camera angle, and **J** for chapters. If a graphical menu is unavailable, try the text list.

## Default applications

Choose **File → Default apps…** and select the file types you want Bear Player to open.

- **Windows** — Click **Open Windows Settings**, then confirm Bear Player for each extension.
- **Linux** — Click **Apply selected**. Some extensions, such as JPG and JPEG, share a single choice.

To undo a choice, select another player in your system settings.

## Playback limits

An extension alone cannot tell you whether a file will play. Use
**Ctrl+I** to identify the streams and see the
[format and profile limits](docs/DECODERS.md#playback). Bear Player
plays unencrypted DVD folders. Live radio cannot seek, missing data can
prevent playback and repairs cannot recover pictures that were never
recorded. If a scan refuses a file, check the reason before opening it.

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

**What’s covered.** By default, ordinary files and completed web downloads use the restricted decoder. Live streams and DVD titles play outside it. You can't open them while scanning is on. Separate subtitles, playlists and repairs are handled outside the decoder and aren't covered by the playback scan.

**Hardware decoding.** [The Video menu](#hardware-decoding) lets you
turn off isolation temporarily for trusted local video. Colour conversion
on the graphics card works with isolation on. Scanning always takes
priority over hardware decoding.

**Compatibility mode.** Isolation needs Windows AppContainer support or
Linux system call filtering. The optional `--compatibility` launch flag
turns off decoder isolation and its limits more broadly. Use it only for
trusted media. You can use the graphics options without this flag.

## Safety and privacy

| What you open or save | What to expect |
|---|---|
| Recent files | History is off by default. Enable **Recent → Remember recently played files** to save up to 20 local paths and positions. **Recent → Continue watching** lists unfinished items. Turn history off or choose **Clear the list** to remove saved entries. |
| Shared playlists and bookmarks | Saved playlists can include full file paths. A saved web address can include private information after the `?`. Check these details before sharing. |
| Updates | Bear Player checks for updates only when you ask. |

For a private session, start Bear Player with `--private`. It skips saved
settings, history, bookmarks, seek indexes and session recovery. It also
skips saving window delay reports. Files you explicitly save remain on disk.
Your operating system can still remember files opened through its file picker.
Changes you make to default apps still apply.

<details>
<summary>Windows publisher warning and certificate fingerprint</summary>

Windows may show an unknown publisher warning for self-signed certificates.
The [public certificate][publisher] names `xTheBearx` as the publisher
and is shared with Bear Torrent and Bear PDF. In 0.6.8 or later, choose
**Signing details** in **About Bear Player** or **Check for updates** and select
**Copy fingerprint**. Compare the SHA-256 fingerprint you copied with
this value and with the installer signer.

`160C2F72951DE003913995F9FFCA72054886BE70D5067376BACDC0DE1D62304A`

For [0.6.7](https://github.com/xTheBearx/bear-player/releases/tag/v0.6.7)
the fingerprint is still
`BB9A2D07A240F1B9DB037D6EACB435CCD126DFADC01C26DF794CA750CBE9CD9D`.

To check the signing certificate on the actual Windows installer, open
PowerShell 7 in your downloads folder and run the commands below.

```powershell
$signature = Get-AuthenticodeSignature .\bear-player-setup.exe
$signature.SignerCertificate.GetCertHashString('SHA256')
```

For the public certificate file, use `Get-FileHash .\Bear-Player.cer`
in PowerShell or `sha256sum Bear-Player.cer` on Linux. A matching certificate
file alone cannot verify an installer. You do not need to install the
certificate.

</details>

### Recover an interrupted queue

Turn on **Recent → Recover interrupted sessions** to save the active queue
and playback position about every 10 seconds. This is off by default and
works independently of **Remember recently played files**. One window at
a time can use recovery in the same settings folder.

After a crash, open **Recent** and choose **Restore interrupted queue** or
**Discard interrupted queue**. Nothing reopens until you choose Restore.
If you already have a queue open, the recovered files get a new tab.
An unanswered recovery offer stays available until you decide.

Recovery stores local paths in `recovery.json` beside your settings. It
excludes web addresses and network share names. For queues over 4,096 items
or 1 MiB of path names, only the current local item is kept. A normal exit
clears the current checkpoint. Turning recovery off removes the saved queue.

## More information

- [Offline Help and shortcuts](docs/HELP.md)
- [Release history](https://github.com/xTheBearx/bear-player/releases)
  and [upcoming changes][changes]
- [Report a problem](https://github.com/xTheBearx/bear-player/issues/new/choose)
- [Developer guide][development], [technical documentation][docs]
  and [custom controls][controls]

[changes]: https://github.com/xTheBearx/bear-player/tree/main/changes
[development]: https://github.com/xTheBearx/bear-player/blob/main/DEVELOPMENT.md
[docs]: https://github.com/xTheBearx/bear-player/tree/main/docs
[controls]: https://github.com/xTheBearx/bear-player/blob/main/DEVELOPMENT.md#custom-controls

## License

Copyright (C) 2026 xTheBearx and contributors

Bear Player is free software under the [GNU General Public License, version 3](https://github.com/xTheBearx/bear-player/blob/main/LICENSE). It comes without any warranty. See the [third-party notices](THIRD-PARTY.txt) and [decoder credits](docs/DECODERS.md#numerical-data-and-references) for the libraries and data used, including material from FFmpeg and x264. The license does not cover patents others may hold on media formats.
