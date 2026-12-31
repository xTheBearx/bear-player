//! Keep 12-bit JPEG samples through the same colour conversion as display.

use super::{Photo, budget, index};
use crate::color::{Chroma, Planes, Signal};
use crate::jpeg::Picture;

pub(crate) fn deep_jpeg(p: &Picture) -> Option<Photo> {
    let (w, h) = (p.w, p.h);
    budget(w as u32, h as u32, p.depth as u8, 1)?;
    let signal = Signal {
        full: !p.limited || p.chroma == Chroma::Rgb,
        ..Default::default()
    };
    let planes = Planes::new(p.depth, p.chroma, signal, (w, h));
    let recipe = planes.recipe();
    let words = p.planes.as_chunks::<2>().0;
    (words.len() == p.chroma.samples(w, h)).then_some(())?;
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        index::active()?;
        for x in 0..w {
            let [v0, v1, v2] = samples(p, words, x, y);
            for [a, b, c, base] in recipe.rows {
                let value = v0 * a + v1 * b + v2 * c + base * 65535.;
                data.push(value.round().clamp(0., 65535.) as u16);
            }
            data.push(u16::MAX);
        }
    }
    Some(Photo {
        depth: p.depth as u8,
        alpha: vec![],
        rgba16: data.into(),
    })
}

fn samples(p: &Picture, data: &[[u8; 2]], x: usize, y: usize) -> [f32; 3] {
    let get = |at: usize| f32::from(u16::from_le_bytes(data[at]));
    let first = get(y * p.w + x);
    let Some((dx, dy)) = p.chroma.factors() else {
        return [first, 0., 0.];
    };
    let stride = p.w.div_ceil(dx);
    let at = p.w * p.h + y / dy * stride + x / dx;
    [first, get(at), get(at + stride * p.h.div_ceil(dy))]
}

#[test]
fn adjacent_twelve_bit_values_remain_distinct() {
    let p = Picture {
        w: 2,
        h: 1,
        depth: 12,
        planes: vec![0, 8, 1, 8],
        chroma: Chroma::Mono,
        orientation: 1,
        limited: false,
        damaged: false,
    };
    let photo = deep_jpeg(&p).unwrap();
    assert_eq!(photo.depth, 12);
    assert_eq!(photo.rgba16[0], 32776);
    assert_eq!(photo.rgba16[4], 32792);
    assert_eq!(photo.rgba16[7], 65535);
}
