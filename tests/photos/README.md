# Synthetic image fixtures

Run `cargo test --locked --test photos` from the repository root. The test
reads the checked-in hex files, writes temporary images and compares the
library and playback paths. It needs no installed image codecs. The isolated
worker tests share the same fixtures.

All pictures are generated here from solid colours. They contain no camera
photos or personal metadata. The script records the source pixels and the
encoder options.

| Fixture | What it checks |
|---|---|
| `still.webp`, `still.tga` | Lossless RGBA swatches, including partial opacity, in WebP and bottom-up run-length encoded Targa. |
| `motion.webp`, `motion.apng` | Two frames lasting 120 and 310 ms. The top row changes colour and opacity. |
| `bars.webp`, `bars.heic`, `bars.avif` | Grey bars near 32 and 224. The HEIC has a clean aperture crop. The AVIF uses full-range ten-bit samples. |
| `blend.apng` | A half-opaque blue pixel over red in a 16-bit canvas. The following frame must restore red and replace green with white. |
| `deep.png`, `deep.tiff`, `deep.jxl` | Four 16-bit RGBA pixels. Two reds differ by one unit. The TIFF uses LZW and the JPEG XL is lossless. |
| `sizes.ico` | A small red icon and a larger translucent green icon stored as PNG entries. |
| `right.jpg` | Four colours identify all eight EXIF transforms. The test replaces the orientation value in memory. |
| `clear.gif` | Transparency after clearing an area and restoring the previous frame. |

## Optional regeneration

Run `python3 tests/photos/generate.py` with Pillow, pillow-heif and an FFmpeg
build that includes libaom and libjxl. The checked-in set was generated with
Pillow 13.0.0, pillow-heif 1.9.0 and FFmpeg 7.1.6. Encoder versions may alter
compressed bytes. Review the decoded samples and timing after regeneration.
