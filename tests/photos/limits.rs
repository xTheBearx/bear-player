//! Repeatable large-image measurements without keeping large fixture files.

use bear_player::Media;
use std::time::Instant;

/// Uniform grayscale. Four consecutive DC difference zero and EOB pairs
/// from the default luma tables use three bytes (001010 repeated four times).
pub(super) fn gray_jpeg(w: u16, h: u16, depth: u8) -> Vec<u8> {
    let mut bytes = vec![255, 216, 255, 219, 0, 67, 0];
    bytes.extend([1; 64]);
    let marker = if depth == 8 { 192 } else { 193 };
    bytes.extend([255, marker, 0, 11, depth]);
    bytes.extend(h.to_be_bytes());
    bytes.extend(w.to_be_bytes());
    bytes.extend([1, 1, 17, 0]);
    bytes.extend([255, 218, 0, 8, 1, 1, 0, 0, 63, 0]);
    let count = usize::from(w.div_ceil(8)) * usize::from(h.div_ceil(8));
    assert!(count.is_multiple_of(4));
    bytes.extend([0x28, 0xa2, 0x8a].repeat(count / 4));
    bytes.extend([255, 217]);
    bytes
}

#[test]
#[ignore = "run in release mode to measure 48, 100 and 200 MP photographs"]
fn measure_phone_previews() {
    let sizes = [(8000, 6000, 12), (11520, 8640, 8), (16320, 12240, 8)];
    for (w, h, depth) in sizes {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.jpg");
        std::fs::write(&path, gray_jpeg(w, h, depth)).unwrap();
        let start = Instant::now();
        let image = Media::playback(&path).unwrap();
        let ms = start.elapsed().as_millis();
        let (pw, ph) = (image.w, image.h);
        let source = (w as usize, h as usize);
        assert_eq!(image.photo_source(), Some(source));
        let photo = image.photo.as_ref().unwrap();
        let bytes = image.frames[0].len() + 2 * photo.rgba16.len();
        assert_eq!(image.recovered, 0);
        assert_eq!(photo.depth, depth);
        assert!(pw.max(ph) <= 4096 && bytes <= 512 << 20);
        let rect = [source.0 - 256, source.1 - 256, 256, 256];
        let start = Instant::now();
        let view = Media::playback_region(&path, rect).unwrap();
        let t = start.elapsed().as_millis();
        assert_eq!((view.w, view.h), (256, 256));
        assert_eq!(view.photo.unwrap().depth, depth);
        println!("{w}x{h} {depth}b -> {pw}x{ph} {bytes}B {ms}ms, tile {t}ms");
    }
}

#[test]
fn deep_avif_signals_only_wide_gamut_pq_or_hlg() {
    let mut bytes = super::photos::fixture("bars.avif");
    let at = bytes.windows(4).position(|v| v == b"nclx").unwrap() + 4;
    let source = Media::decode(&bytes).unwrap();
    for (primaries, transfer, label) in [
        (9, 16, Some("BT.2020 PQ")),
        (9, 18, Some("BT.2020 HLG")),
        (1, 16, None),
        (9, 13, None),
    ] {
        bytes[at..at + 4].copy_from_slice(&[0, primaries, 0, transfer]);
        let view = Media::decode(&bytes).unwrap();
        assert_eq!(view.photo, source.photo);
        let tags = view.photo_info().iter().map(String::as_str);
        assert_eq!(
            tags.collect::<Vec<_>>(),
            label.into_iter().collect::<Vec<_>>()
        );
        assert_eq!(view.frames == source.frames, label.is_none());
    }
}

#[test]
fn png_preview_and_native_crop_keep_words_and_partial_alpha() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("extra-wide.png");
    let mut b = Vec::new();
    let mut enc = png_codec::Encoder::new(&mut b, 8193, 3);
    enc.set_color(png_codec::ColorType::Rgba);
    enc.set_depth(png_codec::BitDepth::Sixteen);
    let mut encoder = enc.write_header().unwrap();
    let rgba: [u16; 4] = [0x1234, 0x2345, 0x3456, 0x8080];
    let sample = rgba.map(u16::to_be_bytes);
    let data = sample.as_flattened().repeat(8193 * 3);
    encoder.write_image_data(&data).unwrap();
    encoder.finish().unwrap();
    std::fs::write(&path, b).unwrap();
    let scaled = Media::playback(&path).unwrap();
    let native = Media::playback_region(&path, [8192, 1, 1, 2]).unwrap();
    assert_eq!((scaled.w, scaled.h), (2731, 1));
    for image in [scaled, native] {
        let photo = image.photo.unwrap();
        assert_eq!(photo.depth, 16);
        assert!(photo.rgba16.as_chunks::<4>().0.iter().all(|p| *p == rgba));
        assert_eq!(photo.alpha, vec![128; image.w * image.h]);
    }
}
