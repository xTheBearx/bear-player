## Changed

- Idle and paused windows redraw less often. Controls reuse text textures,
  and software playback can reduce video to the window size while converting
  its colors.
- H.264, HEVC and VP9 playback do less work per picture. Open the frame
  inspector with F10 to request block details, including while paused.
