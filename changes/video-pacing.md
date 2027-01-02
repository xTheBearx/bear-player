## Changed

- Video now follows individual picture timestamps more closely. Software
  playback can begin preparing the next picture during startup.
- The isolated decoder avoids a full-frame copy when sending pictures.
  The software scaler reuses its sampling positions between frames.
- Supported CPUs do more color conversion and HEVC prediction work per
  instruction.
