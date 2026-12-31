//! The registered Bear Player mark is opaque, including the square corners.

use super::Media;

pub(super) const ICON: &[u8] = include_bytes!("../../packaging/icon.png");

/// Convert the packaged RGB icon to the RGBA layout required by SDL.
pub fn icon() -> Option<(Vec<u8>, usize)> {
    let mut image = Media::decode(ICON)?;
    let rgb = image.frames.pop()?;
    let n = image.w;
    if n != image.h || rgb.len() != n.checked_mul(n)?.checked_mul(3)? {
        return None;
    }
    let mut rgba = Vec::with_capacity(n * n * 4);
    for pixel in rgb.as_chunks::<3>().0 {
        rgba.extend_from_slice(pixel);
        rgba.push(255);
    }
    Some((rgba, n))
}

#[test]
fn program_has_icon() {
    let (rgba, n) = icon().unwrap();
    assert_eq!((n, rgba.len()), (256, 256 * 256 * 4));
    let at = |x: usize, y: usize| &rgba[4 * (y * 256 + x)..][..4];
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255), (128, 128)] {
        assert_eq!(at(x, y), [36, 73, 0, 255]);
    }
    assert_eq!(at(128, 60), [255, 255, 0, 255]);
    assert!(rgba.as_chunks::<4>().0.iter().any(|v| v == [0, 0, 0, 255]));
}
