# Graphics card test, 2026-12-28

Commit e7fe1fd

- system: Microsoft Windows 11 Home
- version: 10.0.26300
- machine: AMD64
- processor: AMD Ryzen 7 4800H with Radeon Graphics
- cards: NVIDIA GeForce RTX 2060, driver 32.0.15.9159; AMD Radeon(TM) Graphics, driver 31.0.12014.6

## Colours in a window

| Renderer | Converts | Largest difference | Result |
|---|---|---|---|
| direct3d | Any | 1 | passed |
| direct3d11 | Any | 1 | FAILED |
| opengl | Fixed | 1 | passed |

## Decoding

### Direct3D 11: AMD Radeon(TM) Graphics

| Video | Result | From the card | Differing | Largest difference | Card, pictures/s | Processor, pictures/s | Error |
|---|---|---|---|---|---|---|---|
| av1-10bit.mp4 | not by the card | 0/58 | 0 | 0 | 619 | 684 |  |
| av1-grain.mp4 | not by the card | 0/58 | 0 | 0 | 709 | 672 |  |
| av1.mp4 | not by the card | 0/58 | 0 | 0 | 629 | 684 |  |
| h264-baseline.mp4 | by the card | 57/58 | 0 | 0 | 780 | 3250 |  |
| h264-interlaced.mp4 | by the card | 57/58 | 0 | 0 | 696 | 1696 |  |
| h264-slices.mp4 | by the card | 57/58 | 0 | 0 | 796 | 2786 |  |
| h264.mp4 | by the card | 57/58 | 0 | 0 | 886 | 3000 |  |
| hevc-10bit.mp4 | by the card | 57/58 | 0 | 0 | 796 | 1560 |  |
| hevc-lists.mp4 | by the card | 57/58 | 0 | 0 | 796 | 1500 |  |
| hevc.mp4 | by the card | 57/58 | 0 | 0 | 848 | 1444 |  |
| speed-av1-10bit-2160p.mp4 | not by the card | 0/64 | 0 | 0 | 56 | 58 |  |
| speed-h264-1080p.mp4 | by the card | 63/64 | 0 | 0 | 320 | 540 |  |
| speed-h264-2160p.mp4 | by the card | 63/64 | 0 | 0 | 98 | 132 |  |
| speed-hevc-10bit-2160p.mp4 | by the card | 63/64 | 0 | 0 | 69 | 71 |  |
| speed-vp9-2160p.webm | by the card | 63/64 | 0 | 0 | 109 | 77 |  |
| vp9-10bit.webm | by the card | 57/58 | 0 | 0 | 650 | 907 |  |
| vp9.webm | by the card | 57/58 | 0 | 0 | 736 | 1054 |  |

### Direct3D 11: NVIDIA GeForce RTX 2060

| Video | Result | From the card | Differing | Largest difference | Card, pictures/s | Processor, pictures/s | Error |
|---|---|---|---|---|---|---|---|
| av1-10bit.mp4 | not by the card | 0/58 | 0 | 0 | 629 | 696 |  |
| av1-grain.mp4 | not by the card | 0/58 | 0 | 0 | 722 | 736 |  |
| av1.mp4 | not by the card | 0/58 | 0 | 0 | 609 | 661 |  |
| h264-baseline.mp4 | by the card | 57/58 | 0 | 0 | 224 | 3000 |  |
| h264-interlaced.mp4 | by the card | 57/58 | 0 | 0 | 542 | 1696 |  |
| h264-slices.mp4 | by the card | 57/58 | 0 | 0 | 650 | 2600 |  |
| h264.mp4 | by the card | 57/58 | 0 | 0 | 650 | 3000 |  |
| hevc-10bit.mp4 | by the card | 57/58 | 0 | 0 | 736 | 1500 |  |
| hevc-lists.mp4 | by the card | 57/58 | 0 | 0 | 796 | 1444 |  |
| hevc.mp4 | by the card | 57/58 | 0 | 0 | 765 | 1444 |  |
| speed-av1-10bit-2160p.mp4 | not by the card | 0/64 | 0 | 0 | 56 | 58 |  |
| speed-h264-1080p.mp4 | by the card | 63/64 | 0 | 0 | 287 | 511 |  |
| speed-h264-2160p.mp4 | by the card | 63/64 | 0 | 0 | 110 | 129 |  |
| speed-hevc-10bit-2160p.mp4 | by the card | 63/64 | 0 | 0 | 91 | 70 |  |
| speed-vp9-2160p.webm | by the card | 63/64 | 0 | 0 | 129 | 78 |  |
| vp9-10bit.webm | by the card | 57/58 | 0 | 0 | 722 | 830 |  |
| vp9.webm | by the card | 57/58 | 0 | 0 | 780 | 1083 |  |
