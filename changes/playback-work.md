## Changed

- Isolated playback reuses picture storage and avoids an extra copy of
  each picture. On supported CPUs, H.264, HEVC and VP9 decoding can
  process more samples per instruction.
