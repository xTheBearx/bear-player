//! Decode the packaged desktop icon and restore its rounded alpha mask.
use super::Media;

/// The picture of the program.
pub(super) const ICON: &[u8] = include_bytes!("../../packaging/icon.png");
/// The icon as red, green, blue and alpha with its width, which is also its
/// height. Pictures have no alpha here, so the round corners are cut again.
pub fn icon() -> Option<(Vec<u8>, usize)> {
    let mut m = Media::decode(ICON)?;
    let (rgb, n) = (m.frames.pop()?, m.w);
    // As in packaging/icon.svg.
    let radius = n as f64 * 100. / 512.;
    let plain = rgb.get(3 * (n / 2)..)?.first_chunk::<3>()?;
    let inside = |v: usize| {
        let v = v as f64 + 0.5;
        (radius - v).max(v - (n as f64 - radius)).max(0.)
    };
    let mut out = Vec::with_capacity(n * n * 4);
    for (i, pixel) in rgb.as_chunks::<3>().0.iter().enumerate() {
        let far = inside(i % n).hypot(inside(i / n)) - radius;
        out.extend_from_slice(if far > -2. { plain } else { pixel });
        out.push(((0.5 - far).clamp(0., 1.) * 255.) as u8)
    }
    Some((out, n))
}
#[test]
fn program_has_icon() {
    let (rgba, n) = icon().unwrap();
    assert_eq!((n, rgba.len()), (256, 256 * 256 * 4));
    let at = |x: usize, y: usize| &rgba[4 * (y * 256 + x)..][..4];
    // A white ring on orange, with round corners.
    for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255)] {
        assert_eq!(at(x, y)[3], 0)
    }
    for (x, y) in [(128, 0), (128, 128), (20, 20)] {
        assert_eq!(at(x, y), [232, 115, 12, 255])
    }
    assert_eq!(at(128, 60), [255; 4])
}
