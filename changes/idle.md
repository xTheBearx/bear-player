## Changed

- Empty and paused windows stop redrawing when nothing changes. Background
  work, accessibility actions and desktop controls can wake the player.
- Watched folders use Linux and Windows file notifications when available.
  New files can appear in the queue without waiting for the next scan.
- Silent videos and photos no longer keep a sound device playing silence.
  After 30 seconds on pause, the player releases the audio device and
  reopens it when playback resumes.
