//! Validate decoded picture storage before either playback path presents it.

use bear_player::Planes;

/// The colours of a picture, unless it is RGB. What follows relies on the size
/// of the picture, and the graphics card reads it without looking.
pub(super) fn planes(pixels: &[u8], (w, h): (usize, usize)) -> Result<Option<Planes>, String> {
    let planes = Planes::read(pixels, w, h);
    if planes.is_none() && pixels.len() != w * h * 3 {
        return Err("A picture does not have the size of the video".into());
    }
    Ok(planes)
}

#[test]
fn rgb_requires_exactly_three_bytes_per_pixel() {
    assert!(planes(&[0; 12], (2, 2)).unwrap().is_none());
    for n in [0, 11, 13] {
        assert!(planes(&[0; 13][..n], (2, 2)).is_err());
    }
}
