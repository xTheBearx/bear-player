//! Decode the embedded orange Bear Player mark with transparent rounded corners.
use png_codec::{BitDepth, ColorType, Decoder};
use std::io::Cursor;

pub(super) const ICON: &[u8] = include_bytes!("../../packaging/icon.png");

/// SDL consumes straight RGBA bytes. Keep the alpha from the packaged PNG.
pub fn icon() -> Option<(Vec<u8>, usize)> {
    let mut decoder = Decoder::new(Cursor::new(ICON)).read_info().ok()?;
    let mut rgba = vec![0; decoder.output_buffer_size()?];
    let frame = decoder.next_frame(&mut rgba).ok()?;
    if frame.width != frame.height
        || frame.color_type != ColorType::Rgba
        || frame.bit_depth != BitDepth::Eight
    {
        return None;
    }
    rgba.truncate(frame.buffer_size());
    Some((rgba, frame.width as usize))
}

#[test]
fn program_has_icon() {
    let (rgba, n) = icon().unwrap();
    assert_eq!((n, rgba.len()), (256, 256 * 256 * 4));
    let at = |x: usize, y: usize| &rgba[4 * (y * n + x)..][..4];
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255)] {
        assert_eq!(at(x, y)[3], 0);
    }
    assert_eq!(at(128, 128), [232, 115, 12, 255]);
    assert_eq!(at(128, 60), [255; 4]);
    assert!(rgba.as_chunks::<4>().0.contains(&[106, 38, 0, 255]));
}
