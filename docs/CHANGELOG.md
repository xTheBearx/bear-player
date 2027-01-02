# Bear Player change log

## [0.6.8](https://github.com/xTheBearx/bear-player/releases/tag/v0.6.8)

### New

- See the installed version and processor architecture under **Help →
  About Bear Player**. Choose **Release notes** to read about this version.
- Compare installed and latest versions in **Check for updates**. Open
  release notes or copy the signing certificate fingerprint without
  interrupting a download.

### Changed

- Bear Player now shares the Windows signing certificate with Bear Torrent
  and Bear PDF. It also uses this key to verify updates on Windows and
  Linux.

### Fixed

- The native Windows title bar now follows the selected theme at startup
  and when the theme changes, including in Follow system theme mode.
- The update checker sees a release only after its installers, checksums
  and signed update list are available together.

## [0.6.7](https://github.com/xTheBearx/bear-player/releases/tag/v0.6.7)

### New

- Press Ctrl+K or choose View → Search commands… to find a menu command.
  Enter runs the selected command. Escape returns to the player or Help.
- Search the offline guide with F1 and inspect recent diagnostic events.
- Use keyboard navigation and screen reader controls for desktop playback.
- Undo and redo changes to playlists and search Preferences.
- Hold Ctrl and scroll over an article in Help to make the text
  larger or smaller. Ctrl+0 resets the article to its original size.
- Open WebP, HEIC or HEIF, AVIF, APNG, TIFF, JPEG XL, ICO and TGA images.
  Zoom in, drag to pan or press Ctrl+0 to fit the picture.
- Set a slideshow delay with the Auto-advance slider. Photos stay on
  screen until you advance them by default.
- On supported Windows systems, Direct3D 11 can share video frames with
  the renderer on the graphics card. Hardware decoding turns off decoder
  isolation for approved videos. Use it only for trusted local files.
- Set custom shortcuts, recover an interrupted queue and export a clip
  between two playback markers.

### Changed

- Ctrl+K previously opened the View menu. Split, Cinema and Compact
  still use Ctrl+1, Ctrl+2 and Ctrl+3.
- Use the shared Bear menu, dialog and typography styles.
- Confirm verified installer downloads before starting installation.
- Click anywhere on a row in Help, Preferences or Recent files.
- Scroll through a long list of files before confirming a repair.
  The dialog buttons stay in place as the list moves.
- Look for the white Bear mark on orange in the taskbar and launcher.
- Press Esc once to clear a Help search and again to close Help.
  Ctrl+W closes the tab immediately.
- Rust callers of `repair` now pass `RepairOptions::automatic(cancel, report)`
  in place of the two separate arguments. The `repair_with_depth` API
  remains unchanged.
- Choose values directly in side menus and preview caption settings.
- Find Check for updates under Help. Manage hardware decoding under Video
  for one file or the current session.

### Fixed

- Preserve saved settings and history when startup cannot read them.
- Keep dialog keys inside the editor and ignore outdated storage results.
- Protect playlist edits when opening files and replacing a queue.
- Keep a slow import with its original tab and restore the saved position
  when opening a bookmark.
- Keep Space working after a click on the seek bar or volume control.
- Keep Preferences open while changing a setting with the mouse.
- Use Shift+Tab to move backwards through caption settings. Choose
  from a short list of caption fonts in one click.
- Move focus to the requested Help topic when using a screen reader.
- Keep the view selector labels aligned with Queue and Details and center
  each icon and label together.
- Keep keyboard focus on the selected view after a shortcut or menu
  change. Align pointer hits with the drawn edges at fractional zoom.
- Reject short or empty APE metadata tags that could stop a file from
  opening or leave Bear Player stuck while building an audio index.
- Reject empty ASF packets before reading packet flags.
- Keep the Help tab open when Esc clears the current search.
- Recover H.264 recordings when bytes in an audio packet look like
  a video frame that uses unrelated decoder settings.
- Skip invalid ProRes lengths during repair so a zero-byte picture cannot
  keep the scanner at the same position.
- Reject impossible PCM timelines before filling audio gaps and check
  for cancellation during reconstruction.
- Check bitmap dimensions and raw picture rows before unpacking pixels.
- Check that a whole picture fits in the supplied buffer before sending
  its row pitch to SDL.
- Keep the last displayed frame visible while loading a new seek position.
- Restore transparent corners on the Linux tray icon. The taskbar,
  launcher and installer use the white Bear mark on orange.
