// The shape of the pixels. Tapes, discs and cameras store pictures narrower
// or wider than they are to be shown.
use crate::{
    avc,
    camera::dv,
    demux::{Codec, Track, raw},
    hevc, mpeg4, theora, vvc,
};
/// Width of a pixel over its height by the number in H.264, HEVC and VVC.
const KINDS: [(usize, usize); 17] = [
    (1, 1),
    (1, 1),
    (12, 11),
    (10, 11),
    (16, 11),
    (40, 33),
    (24, 11),
    (20, 11),
    (32, 11),
    (80, 33),
    (18, 11),
    (15, 11),
    (64, 33),
    (160, 99),
    (4, 3),
    (3, 2),
    (2, 1),
];
/// Height over width by the number in MPEG-1.
const OLD: [f64; 15] = [
    1., 1., 0.6735, 0.7031, 0.7615, 0.8055, 0.8437, 0.8935, 0.9157, 0.9815, 1.0255, 1.0695, 1.095,
    1.1575, 1.2015,
];
/// The value of a kind, or of the two numbers behind the kind 255.
pub(crate) fn listed(kind: usize, own: (usize, usize)) -> Option<f64> {
    let (a, b) = if kind == 255 { own } else { *KINDS.get(kind)? };
    // Kind 0 is unknown.
    (kind > 0 && a > 0 && b > 0).then_some(a as f64 / b as f64)
}
/// Shape from a sequence header of MPEG-1 or MPEG-2.
fn sequence(b: &[u8], [w, h]: [usize; 2]) -> Option<f64> {
    let at = b.windows(4).position(|v| v == [0, 0, 1, 0xb3])?;
    let b = &b[at + 4..];
    let kind = (b.get(3)? >> 4) as usize;
    let mut starts = b.windows(4).filter(|v| v[..3] == [0, 0, 1]);
    // MPEG-2 has an extension here and tells the shape of the whole picture.
    if starts.next().is_none_or(|v| v[3] != 0xb5) {
        return (kind > 0).then(|| OLD.get(kind).map(|v| 1. / v))?;
    }
    let whole = [4. / 3., 16. / 9., 2.21].get(kind.checked_sub(2)?)?;
    Some(whole * h as f64 / w as f64)
}
/// Width of a pixel over its height for a video track whose first packets are
/// `heads` and whose decoded pictures have the given size.
pub(crate) fn pixel(t: &Track, heads: &[Vec<u8>], size: [usize; 2]) -> f64 {
    let [w, h] = size;
    if w == 0 || h == 0 {
        return 1.;
    }
    let v = t.shape.or_else(|| from_codec(t, heads, size)).unwrap_or(1.);
    // Rounding of sizes in the container is no shape.
    let near = (v - 1.).abs() * (w.max(h) as f64) < 1.5;
    if near || !(0.1..=10.).contains(&v) {
        1.
    } else {
        v
    }
}

fn from_codec(t: &Track, heads: &[Vec<u8>], size: [usize; 2]) -> Option<f64> {
    match &t.codec {
        Codec::Avc | Codec::Hevc | Codec::Vvc => parameter_sets(t, heads),
        Codec::Mpeg => std::iter::once(&t.private)
            .chain(heads)
            .find_map(|b| sequence(b, size)),
        Codec::Mpeg4(f @ mpeg4::Flavour::Mpeg4(_)) => {
            let mut scan = mpeg4::Scan::new(*f, &t.private);
            for b in heads {
                scan.read(b);
            }
            let (a, b) = scan.stream.aspect;
            (a > 0 && b > 0).then_some(a as f64 / b as f64)
        }
        // High definition is always wide.
        Codec::Dv => dv_pixel(heads, size),
        Codec::Theora => theora::shape(&t.private),
        _ => None,
    }
}
fn parameter_sets(t: &Track, heads: &[Vec<u8>]) -> Option<f64> {
    let mut sets = raw::sets(&t.codec, &t.private);
    for b in heads {
        sets.extend(raw::sets(&t.codec, b))
    }
    sets.iter().find_map(|s| match t.codec {
        Codec::Avc => avc::shape(s),
        Codec::Hevc => hevc::shape(s),
        _ => vvc::shape(s),
    })
}

fn dv_pixel(heads: &[Vec<u8>], [w, h]: [usize; 2]) -> Option<f64> {
    heads
        .first()
        .filter(|b| dv::system(b, None).is_some())
        .map(|b| {
            let whole = if h >= 720 || dv::wide(b) {
                16. / 9.
            } else {
                4. / 3.
            };
            whole * h as f64 / w as f64
        })
}
#[test]
fn shapes() {
    let mut t = Track::new(Codec::Mpeg, "");
    let dvd = vec![0, 0, 1, 0xb3, 0x2d, 2, 0x40, 0x33, 0, 0, 0, 1, 0xb5, 0x14];
    let film = vec![0, 0, 1, 0xb3, 0x16, 1, 0x20, 0x83, 0, 0, 0, 1, 0xb8, 0];
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-3, "{a} {b}");
    near(pixel(&t, std::slice::from_ref(&dvd), [720, 576]), 64. / 45.);
    near(pixel(&t, &[film], [352, 288]), 1.0921);
    near(pixel(&t, &[], [720, 576]), 1.);
    near(pixel(&t, &[vec![0, 0, 1, 0xb3]], [720, 576]), 1.);
    // The container knows better, unless it only rounds.
    t.shape = Some(1.0005);
    near(pixel(&t, std::slice::from_ref(&dvd), [720, 576]), 1.);
    t.shape = Some(4. / 3.);
    near(pixel(&t, std::slice::from_ref(&dvd), [720, 576]), 4. / 3.);
    t.shape = Some(1000.);
    near(pixel(&t, &[dvd], [720, 576]), 1.);
    assert_eq!(listed(0, (0, 0)), None);
    assert_eq!(listed(255, (3, 0)), None);
    assert_eq!(listed(255, (3, 2)), Some(1.5));
    assert_eq!(listed(14, (0, 0)), Some(4. / 3.));
    assert_eq!(listed(99, (1, 2)), None);
}

#[test]
fn missing_dimensions_always_fall_back_to_square_pixels() {
    let mut t = Track::new(Codec::Dv, "");
    t.shape = Some(2.);
    assert_eq!(pixel(&t, &[], [0, 720]), 1.);
    assert_eq!(pixel(&t, &[], [720, 0]), 1.);
    assert_eq!(pixel(&t, &[], [720, 480]), 2.);
}
