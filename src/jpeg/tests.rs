//! JPEG progressive scans and restart marker regressions.

use super::*;
fn fixture(text: &str) -> Vec<u8> {
    let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        bits = bits << 6 | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8)
        }
    }
    out
}
// The same coefficients in several scans, and with restart markers.
#[test]
fn progressive_scans_and_restarts() {
    let a = fixture(include_str!("../../tests/fixtures/progressive.jpg.b64"));
    let b = fixture(include_str!("../../tests/fixtures/restart.jpg.b64"));
    let p = decode(&a, 0).unwrap();
    let q = decode(&b, 0).unwrap();
    assert_eq!((p.w, p.h, p.chroma), (40, 24, color::Chroma::C420));
    assert!(!p.damaged && !q.damaged);
    assert_eq!(p.planes, q.planes);
    // Two images follow each other for the fields of a frame.
    let pair = decode(&[&b[..], &b[..]].concat(), 48).unwrap();
    assert_eq!((pair.w, pair.h), (40, 48));
    assert_eq!(pair.planes[40..80], q.planes[..40]);
    for (data, good) in [(&a, &p), (&b, &q)] {
        for n in 0..data.len() - 2 {
            // Files which were cut off show the part they have.
            if let Some(cut) = decode(&data[..n], 0) {
                assert_eq!(cut.planes.len(), good.planes.len())
            }
        }
    }
    // One lost interval leaves the others alone.
    let at = marker(&b, b.windows(2).position(|w| w == [255, 0xd0]).unwrap()).unwrap();
    let next = b.windows(2).position(|w| w == [255, 0xd1]).unwrap();
    let lost = decode(&[&b[..at], &b[next..]].concat(), 0).unwrap();
    assert!(lost.damaged);
    for y in 16..24 {
        let row = 40 * y + 16..40 * y + 40;
        assert_eq!(lost.planes[row.clone()], q.planes[row])
    }
}
#[test]
fn upright_pictures() {
    let mut p = Picture {
        w: 3,
        h: 2,
        planes: vec![1, 2, 3, 4, 5, 6],
        depth: 8,
        chroma: color::Chroma::Mono,
        limited: false,
        damaged: false,
        orientation: 6,
    };
    p.upright();
    assert_eq!((p.w, p.h, &p.planes[..]), (2, 3, &[4, 1, 5, 2, 6, 3][..]));
    p.orientation = 8;
    p.upright();
    assert_eq!((p.w, p.h, &p.planes[..]), (3, 2, &[1, 2, 3, 4, 5, 6][..]));
    assert_eq!(
        orientation(b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0"),
        Some(6)
    );
}

#[test]
fn progressive_scan_rejects_impossible_bands_and_duplicate_components() {
    let mut decoder = Decoder::new();
    decoder.steps[0] = Some([1; 64]);
    let mut frame = Frame {
        progressive: true,
        parts: vec![Component::default()],
        ..Default::default()
    };
    for scan in [
        &[1, 0, 0, 0, 1, 0][..],
        &[1, 0, 0, 2, 1, 0],
        &[1, 0, 0, 1, 64, 0],
        &[1, 0, 0, 0, 0, 14],
        &[2, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert_eq!(decoder.scan(&mut frame, scan, &[], 0), None);
    }
    assert_eq!(
        decoder.scan(&mut frame, &[1, 0, 0, 1, 63, 13], &[], 0),
        Some(0)
    );
}

fn single_pixel(samples: &[u8]) -> Frame {
    Frame {
        w: 1,
        h: 1,
        x: 1,
        y: 1,
        depth: 8,
        parts: samples
            .iter()
            .map(|&id| Component {
                id,
                x: 1,
                y: 1,
                pitch: 1,
                samples: vec![id; 8],
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    }
}

#[test]
fn named_rgb_picture_preserves_green_blue_red_plane_order() {
    let result = single_pixel(b"RGB").picture(&Decoder::new());
    assert_eq!(result.chroma, color::Chroma::Rgb);
    assert_eq!(result.planes, b"GBR");
}

#[test]
fn adobe_ink_and_luma_transforms_apply_the_black_plane() {
    let samples = [255, 0, 127, 255];
    let mut decoder = Decoder::new();
    decoder.adobe = Some(0);
    let ink = single_pixel(&samples).picture(&decoder);
    assert_eq!(ink.chroma, color::Chroma::Rgb);
    assert_eq!(ink.planes, [0, 126, 254]);
    decoder.adobe = Some(2);
    let luma = single_pixel(&samples).picture(&decoder);
    assert_eq!(luma.chroma, color::Chroma::C444);
    assert_eq!(luma.planes, [0, 255, 128]);
}

#[test]
fn missing_second_field_doubles_rows_and_marks_damage() {
    let mut first = single_pixel(&[42]).picture(&Decoder::new());
    first.damaged = false;
    let joined = join_fields(first, None, 1, 1);
    assert!(joined.damaged);
    assert_eq!((joined.w, joined.h), (1, 2));
    assert_eq!(joined.planes, [42, 42]);
}
#[test]
fn quicktime_escapes_each_marker_byte_independently() {
    let mut out = Vec::new();
    escape(&mut out, &[0, 255, 255, 1]);
    assert_eq!(out, [0, 255, 0, 255, 0, 1]);
}
