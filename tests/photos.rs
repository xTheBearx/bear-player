//! Exercise photo dispatch and sample values with independent encoders.

#[path = "photos/limits.rs"]
mod limits;
#[path = "photos/mod.rs"]
mod photos;

use bear_player::Media;
use photos::fixture;

fn open(name: &str) -> Media {
    open_as(name, name)
}

fn open_as(source: &str, name: &str) -> Media {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(name);
    std::fs::write(&path, fixture(source)).unwrap();
    let image = Media::open(&path).unwrap();
    let playback = Media::playback(&path).unwrap();
    assert_eq!((image.w, image.h), (playback.w, playback.h), "{name}");
    assert_eq!(image.frames, playback.frames, "{name}");
    assert_eq!(image.duration(), playback.duration(), "{name}");
    assert!(!playback.is_streaming(), "{name}");
    assert!(playback.photo.is_some(), "{name}");
    for i in 0..image.frames.len() {
        assert_eq!(image.photo_at(i), playback.photo_at(i), "{name}");
    }
    image
}

fn check_swatches(image: &Media) {
    assert_eq!((image.w, image.h), (4, 2));
    let photo = image.photo.as_ref().unwrap();
    assert_eq!(photo.depth, 8);
    assert_eq!(photo.alpha, [255, 128, 64, 0, 255, 255, 255, 128]);
    assert_eq!(&image.frames[0][..9], &[255, 0, 0, 0, 255, 0, 0, 0, 255]);
    assert_eq!(&image.frames[0][12..15], &[255, 255, 0]);
}

fn check_motion(image: Media) {
    assert_eq!(image.frames.len(), 2);
    check_swatches(&image);
    assert!((image.duration() - 0.43).abs() < 1e-6);
    assert_eq!(image.timeline.frame(0.119, image.fps), 0);
    assert_eq!(image.timeline.frame(0.121, image.fps), 1);
    let second = image.photo_at(1).unwrap();
    assert_eq!(second.alpha, [255, 128, 64, 255, 255, 255, 255, 128]);
    assert_eq!(&image.frames[1][..3], &[0, 0, 255]);
    assert_eq!(&image.frames[1][9..12], &[255; 3]);
    // The APNG's second update only replaces the top row.
    assert_eq!(&image.frames[0][12..], &image.frames[1][12..]);
}

#[test]
fn webp_lossless_preserves_transparency() {
    let image = open("still.webp");
    assert_eq!(image.frames.len(), 1);
    check_swatches(&image);
}

#[test]
fn animated_webp_keeps_each_delay_and_opacity_plane() {
    check_motion(open("motion.webp"));
}

fn check_bars(image: &Media) {
    assert_eq!((image.w, image.h), (64, 32));
    assert_eq!(image.frames.len(), 1);
    for (x, value) in [(8, 32), (56, 224)] {
        let start = (16 * image.w + x) * 3;
        for &channel in &image.frames[0][start..start + 3] {
            assert!(channel.abs_diff(value) <= 3, "{channel} vs {value}");
        }
    }
}

#[test]
fn lossy_webp_decodes_the_still_vp8_payload() {
    check_bars(&open("bars.webp"));
}

#[test]
fn heic_clean_aperture_crops_the_padded_canvas() {
    check_bars(&open("bars.heic"));
    check_bars(&open_as("bars.heic", "photo.HEIF"));
}

#[test]
fn avif_retains_ten_bit_precision() {
    let image = open("bars.avif");
    check_bars(&image);
    let photo = image.photo.unwrap();
    assert_eq!(photo.depth, 10);
    assert_eq!(photo.rgba16.len(), 64 * 32 * 4);
    assert_eq!(photo.rgba16[3], u16::MAX);
    let dark = photo.rgba16[0];
    let light = photo.rgba16[4 * 56];
    assert!(dark.abs_diff(8200) <= 128, "{dark}");
    assert!(light.abs_diff(57400) <= 128, "{light}");
}

#[test]
fn apng_with_either_suffix_keeps_frame_delays_and_composition() {
    check_motion(open("motion.apng"));
    check_motion(open_as("motion.apng", "animation.png"));
}

#[test]
fn apng_blends_at_sixteen_bits_then_restores_previous_canvas() {
    let image = open("blend.apng");
    assert_eq!(image.frames.len(), 3);
    let middle = image.photo_at(1).unwrap();
    assert_eq!(middle.depth, 16);
    assert_eq!(&middle.rgba16[..4], &[32767, 0, 32768, 65535]);
    let last = image.photo_at(2).unwrap();
    assert_eq!(&last.rgba16[..4], &[65535, 0, 0, 65535]);
    assert_eq!(&last.rgba16[4..], &[65535; 4]);
}

fn check_deep(name: &str) {
    let image = open(name);
    assert_eq!((image.w, image.h), (2, 2));
    assert_eq!(image.frames.len(), 1);
    let photo = image.photo.unwrap();
    assert_eq!(photo.depth, 16);
    // The first two reds differ only in the least significant bit.
    let rgba: [[u16; 4]; 4] = [
        [0x0101, 0x2233, 0x4455, 0x8080],
        [0x0102, 0x2234, 0x4456, 0xFFFF],
        [0xFFFF, 0x0000, 0x8000, 0xFFFF],
        [0xABCD, 0xFEDC, 0x1234, 0x4000],
    ];
    assert_eq!(photo.rgba16.as_ref(), rgba.as_flattened(), "{name}");
    assert_eq!(photo.alpha, [128, 255, 255, 64]);
}

#[test]
fn lzw_tiff_keeps_word_precision() {
    check_deep("deep.tiff");
}

#[test]
fn jpeg_xl_retains_lossless_rgba() {
    check_deep("deep.jxl");
}

#[test]
fn icon_uses_the_largest_entry_and_preserves_alpha() {
    let image = open("sizes.ico");
    assert_eq!((image.w, image.h), (16, 16));
    assert_eq!(image.frames.len(), 1);
    assert_eq!(image.photo.unwrap().alpha, [128; 256]);
    assert_eq!(&image.frames[0][..3], &[0, 255, 0]);
}

#[test]
fn bottom_up_rle_targa_displays_right_side_up() {
    let image = open("still.tga");
    assert_eq!(image.frames.len(), 1);
    check_swatches(&image);
}

fn corners(image: &Media) -> [u8; 4] {
    [(1, 1), (3, 1), (1, 3), (3, 3)].map(|(x, y)| {
        let i = (image.w * y * image.h / 4 + x * image.w / 4) * 3;
        match image.frames[0][i..i + 3] {
            [235..=255, 0..=20, 0..=20] => b'R',
            [0..=20, 235..=255, 0..=20] => b'G',
            [0..=20, 0..=20, 235..=255] => b'B',
            [235..=255, 235..=255, 235..=255] => b'W',
            _ => panic!("unexpected corner colour"),
        }
    })
}

#[test]
fn jpeg_applies_each_exif_transform_once() {
    let image = open("right.jpg");
    assert_eq!((image.w, image.h), (16, 32));
    assert_eq!(corners(&image), *b"BRWG");

    // Replace only the value in the big-endian orientation entry.
    let mut bytes = fixture("right.jpg");
    let tag = [1, 18, 0, 3, 0, 0, 0, 1, 0, 6];
    let at = bytes.windows(tag.len()).position(|w| w == tag).unwrap();
    let expected = [
        b"RGBW", b"GRWB", b"WBGR", b"BWRG", b"RBGW", b"BRWG", b"WGBR", b"GWRB",
    ];
    for (index, &colors) in expected.iter().enumerate() {
        bytes[at + tag.len() - 1] = (index + 1) as u8;
        let image = Media::decode(&bytes).unwrap();
        let size = if index < 4 { (32, 16) } else { (16, 32) };
        assert_eq!((image.w, image.h), size);
        assert_eq!(corners(&image), *colors, "orientation {}", index + 1);
    }
}

#[test]
fn gif_disposal_clears_and_restores_the_opacity_plane() {
    let image = open("clear.gif");
    assert_eq!(image.frames.len(), 3);
    assert_eq!(image.photo_at(0).unwrap().alpha, [255, 0, 0]);
    assert_eq!(image.photo_at(1).unwrap().alpha, [0, 0, 255]);
    assert_eq!(image.photo_at(2).unwrap().alpha, [255, 255, 0]);
}

#[test]
fn png_retains_lossless_rgba() {
    check_deep("deep.png");
}

#[test]
fn incomplete_image_headers_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "still.webp",
        "bars.heic",
        "bars.avif",
        "motion.apng",
        "deep.tiff",
        "deep.jxl",
        "sizes.ico",
        "still.tga",
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, &fixture(name)[..12]).unwrap();
        assert!(Media::open(&path).is_err(), "{name}");
    }
}

#[test]
fn animation_checksums_include_frame_data_and_the_end_marker() {
    let bytes = fixture("motion.apng");
    for tag in [b"fdAT", b"IEND"] {
        let pos = bytes.windows(4).position(|v| v == tag).unwrap();
        let size = u32::from_be_bytes(bytes[pos - 4..pos].try_into().unwrap());
        let mut damaged = bytes.clone();
        damaged[pos + 4 + size as usize] ^= 1;
        assert!(Media::decode(&damaged).is_none());
        assert!(Media::decode(&bytes[..pos]).is_none());
    }
    check_motion(Media::decode(&bytes).unwrap());
}

fn compare_windows(bytes: &[u8]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("animation");
    std::fs::write(&path, bytes).unwrap();
    let eager = Media::open(&path).unwrap();
    let mut player = Media::playback(&path).unwrap();
    assert!(!eager.is_streaming());
    assert!(player.is_streaming());
    assert_eq!(player.duration(), eager.duration());
    let details = bear_player::details(&path, Some(&mut player));
    let count = eager.frames.len().to_string();
    assert_eq!(details.get("Picture", "Frames"), Some(count.as_str()));
    if bytes.starts_with(b"\x89PNG") {
        assert_eq!(details.get("Picture", "Codec"), Some("APNG"));
    }
    let last = eager.frames.len() - 1;
    for i in [0, last, 0, 1, last, 1, 0] {
        player.prepare(i).unwrap();
        assert_eq!(player.frames.len(), 1);
        assert_eq!(player.origin(), i);
        assert_eq!(player.frames[0], eager.frames[i]);
        assert_eq!(player.photo_at(0), eager.photo_at(i));
        let start = eager.timeline.start(i, eager.fps);
        assert_eq!(player.timeline.frame(start, player.fps), i);
    }
}

#[test]
fn gif_stream_restores_disposed_pixels_after_a_backward_seek() {
    let mut gif = fixture("clear.gif");
    gif[6..8].copy_from_slice(&1024u16.to_le_bytes());
    gif[8..10].copy_from_slice(&700u16.to_le_bytes());
    compare_windows(&gif);
}

#[test]
fn webp_stream_replays_partial_updates_after_a_backward_seek() {
    let mut webp = fixture("motion.webp");
    let edge = &1024u32.to_le_bytes()[..3];
    webp[24..27].copy_from_slice(edge);
    webp[27..30].copy_from_slice(edge);
    compare_windows(&webp);
}

#[test]
fn apng_stream_keeps_deep_samples_and_delays() {
    use png_codec::{BitDepth, ColorType, Encoder};
    let mut bytes = Vec::new();
    let mut encoder = Encoder::new(&mut bytes, 512, 512);
    encoder.set_color(ColorType::Grayscale);
    encoder.set_depth(BitDepth::Sixteen);
    encoder.set_animated(3, 1).unwrap();
    let mut writer = encoder.write_header().unwrap();
    for i in 1..=3u16 {
        writer.set_frame_delay(i * 5, 100).unwrap();
        let gray = (0x7170 + i).to_be_bytes().repeat(512 * 512);
        writer.write_image_data(&gray).unwrap();
    }
    writer.finish().unwrap();
    compare_windows(&bytes);
}

#[test]
fn gif_larger_than_whole_file_limit_keeps_a_single_frame() {
    let mut gif = fixture("clear.gif");
    gif[6..8].copy_from_slice(&1024u16.to_le_bytes());
    gif[8..10].copy_from_slice(&1024u16.to_le_bytes());
    gif.pop();
    let frames = gif[25..].to_vec();
    gif.extend(frames.repeat(49));
    gif.push(0x3b);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long.gif");
    std::fs::write(&path, gif).unwrap();
    let mut player = Media::playback(&path).unwrap();
    assert!(player.is_streaming());
    assert_eq!(player.timeline.display_times().0.len(), 150);
    assert_eq!(player.frames.len(), 1);
    player.prepare(149).unwrap();
    assert_eq!(player.origin(), 149);
    assert_eq!(player.frames.len(), 1);
    assert_eq!(&player.photo.unwrap().alpha[..3], &[255, 255, 0]);
}

#[test]
fn icon_can_open_each_size_independently() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sizes.ico");
    std::fs::write(&path, fixture("sizes.ico")).unwrap();
    let default = Media::playback(&path).unwrap();
    assert_eq!(default.photo_pages(), (1, 2));
    for (i, side) in [8, 16].into_iter().enumerate() {
        let page = Media::playback_page(&path, i).unwrap();
        assert_eq!(page.photo_pages(), (i, 2));
        assert_eq!((page.w, page.h), (side, side));
        assert!(!page.is_streaming());
    }
    assert!(Media::playback_page(&path, 2).is_err());
}

fn tiff_pages() -> Vec<u8> {
    let mut bytes = fixture("deep.tiff");
    // Append a second directory referencing the same LZW strip but
    // with the top row on the right (orientation 6).
    let start = bytes.len();
    let entries = bytes[83..263].to_vec();
    bytes[263..].copy_from_slice(&(start as u32).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    let split = 7 * 12;
    bytes.extend(&entries[..split]);
    bytes.extend([18, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]);
    bytes.extend(&entries[split..]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn tiff_page_selection_uses_its_own_directory_and_orientation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("book.tiff");
    let mut bytes = tiff_pages();
    std::fs::write(&path, &bytes).unwrap();
    let first = Media::playback(&path).unwrap();
    let second = Media::playback_page(&path, 1).unwrap();
    assert_eq!(first.photo_pages(), (0, 2));
    assert_eq!(second.photo_pages(), (1, 2));
    assert_eq!(first.photo.unwrap().rgba16[0], 0x0101);
    assert_eq!(second.photo.unwrap().rgba16[0], 0xffff);
    assert!(Media::playback_page(&path, usize::MAX).is_err());
    // A back edge in the directory chain must terminate.
    let end = bytes.len();
    bytes[end - 4..].copy_from_slice(&81u32.to_le_bytes());
    assert!(Media::decode(&bytes).is_none());
}

#[test]
fn oversized_png_reports_source_size_and_respects_playback_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("banner.png");
    let pixels = [31, 32, 33].repeat(16384 * 4);
    let mut bytes = vec![];
    let mut encoder = png_codec::Encoder::new(&mut bytes, 16384, 4);
    encoder.set_color(png_codec::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    writer.finish().unwrap();
    std::fs::write(&path, bytes).unwrap();
    let preview = Media::playback(&path).unwrap();
    assert_eq!(preview.photo_source(), Some((16384, 4)));
    assert_eq!((preview.w, preview.h), (4096, 1));
    assert_eq!(&preview.frames[0][..3], &[31, 32, 33]);
    let tile = Media::playback_region(&path, [16381, 3, 3, 1]).unwrap();
    assert_eq!(tile.photo_source(), preview.photo_source());
    assert_eq!(tile.frames[0], [31, 32, 33].repeat(3));
}

#[test]
fn oversized_jpeg_reduces_before_assembling_the_picture() {
    let bytes = limits::gray_jpeg(16384, 8, 8);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("banner.jpg");
    std::fs::write(&path, bytes).unwrap();
    let preview = Media::playback(&path).unwrap();
    assert_eq!(preview.photo_source(), Some((16384, 8)));
    assert_eq!((preview.w, preview.h), (4096, 2));
    assert_eq!(preview.recovered, 0);
    assert!(preview.frames[0].iter().all(|&v| v == 128));
    let tile = Media::playback_region(&path, [16365, 5, 19, 3]).unwrap();
    assert_eq!(tile.photo_source(), preview.photo_source());
    assert_eq!(tile.frames[0], [128; 19 * 3 * 3]);
}

#[test]
fn jpeg_regions_follow_all_eight_exif_transforms() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("view.jpg");
    let mut bytes = fixture("right.jpg");
    let tag = [1, 18, 0, 3, 0, 0, 0, 1, 0, 6];
    let at = bytes.windows(tag.len()).position(|w| w == tag).unwrap();
    for turn in 1..=8 {
        bytes[at + tag.len() - 1] = turn;
        std::fs::write(&path, &bytes).unwrap();
        let image = Media::playback(&path).unwrap();
        let (x, y) = (image.w - 11, image.h - 10);
        let view = Media::playback_region(&path, [x, y, 9, 7]).unwrap();
        assert_eq!(view.photo_source(), Some((image.w, image.h)));
        assert_eq!((view.w, view.h), (9, 7));
        for row in 0..7 {
            let start = ((y + row) * image.w + x) * 3;
            let expected = &image.frames[0][start..start + 27];
            assert_eq!(&view.frames[0][27 * row..][..27], expected);
        }
    }
}

#[test]
fn native_view_rejects_invalid_rectangles_and_animated_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo");
    for name in ["right.jpg", "bars.avif", "deep.png"] {
        std::fs::write(&path, fixture(name)).unwrap();
        for rect in [[0; 4], [usize::MAX, 0, 1, 1], [0, 0, 4097, 1]] {
            assert!(Media::playback_region(&path, rect).is_err());
        }
    }
    std::fs::write(&path, fixture("motion.webp")).unwrap();
    assert!(Media::playback_region(&path, [0, 0, 1, 1]).is_err());
}

#[test]
fn native_views_preserve_deep_samples_and_opacity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo");
    for name in ["bars.avif", "bars.heic", "deep.png", "deep.tiff"] {
        std::fs::write(&path, fixture(name)).unwrap();
        let image = Media::playback(&path).unwrap();
        let view = Media::playback_region(&path, [1, 0, 1, 1]).unwrap();
        assert_eq!(view.photo_source(), Some((image.w, image.h)));
        assert_eq!(view.frames[0], &image.frames[0][3..6]);
        let original = image.photo.unwrap();
        let current = view.photo.unwrap();
        assert_eq!(original.depth, current.depth);
        if current.depth > 8 {
            assert_eq!(current.rgba16.as_ref(), &original.rgba16[4..8]);
        }
    }
}
