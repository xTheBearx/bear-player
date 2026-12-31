## Fixed

- Reject short or empty APE metadata tags that could stop a file from
  opening or leave Bear Player stuck while building an audio index.
- Reject empty ASF packets before reading packet flags.
- Keep the Help tab open when Esc clears the current search.
- Recover H.264 recordings when bytes in an audio packet look like
  a video frame that uses unrelated decoder settings.
