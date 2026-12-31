//! Exercise photo dispatch and sample values with independent encoders.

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
