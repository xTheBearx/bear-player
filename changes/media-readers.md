## Fixed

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
- Keep the view selector labels aligned with Queue and Details and center
  each icon and label together.
- Keep keyboard focus on the selected view after a shortcut or menu
  change. Align pointer hits with the drawn edges at fractional zoom.
- Check that a whole picture fits in the supplied buffer before sending
  its row pitch to SDL.

## Changed

- Rust callers of `repair` now pass `RepairOptions::automatic(cancel, report)`
  in place of the two separate arguments. The `repair_with_depth` API
  remains unchanged.
