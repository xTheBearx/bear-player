//! Motion compensation (section 8.5.2).
use super::Frame;
use super::block::{Mi, Mv};
use super::header::Header;
use super::tables::*;
use crate::mc::{self, Place, ROW, across, finish};
use crate::planar::Plane;
use crate::pool::Writer;
use std::sync::Arc;

/// Most lines needed when the reference is five times as large.
const TALL: usize = (63usize * 80).div_ceil(16) + 8;

#[derive(Default)]
pub struct Buffers {
    plain: mc::Buffers,
    tall: Vec<u16>,
}
/// Size of a reference relative to the frame, in units of 1 / 16384.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scale {
    x: i64,
    y: i64,
}
impl Scale {
    /// References may be from half to 16 times smaller.
    pub fn new(frame: [usize; 2], reference: [usize; 2]) -> Option<Self> {
        let ok = |a: usize, b: usize| 2 * a >= b && a <= 16 * b;
        let of = |a: usize, b: usize| ((b << 14) / a) as i64;
        (ok(frame[0], reference[0]) && ok(frame[1], reference[1])).then(|| Self {
            x: of(frame[0], reference[0]),
            y: of(frame[1], reference[1]),
        })
    }
    fn same(self) -> bool {
        self.x == 1 << 14 && self.y == 1 << 14
    }
}
/// Vector of a chroma block covering several luma blocks.
fn average(v: &[Mv]) -> Mv {
    let n = v.len() as i32;
    let of = |f: fn(&Mv) -> i16| {
        let sum: i32 = v.iter().map(|v| f(v) as i32).sum();
        ((sum + if sum < 0 { -n / 2 } else { n / 2 }) / n) as i16
    };
    Mv {
        y: of(|v| v.y),
        x: of(|v| v.x),
    }
}
/// Limits of vectors in 1/16 samples, so that blocks stay near the picture.
struct Range {
    x: [i32; 2],
    y: [i32; 2],
}
/// The references of a frame and how to read them.
pub struct Sources<'a> {
    pub refs: &'a [Option<Arc<Frame>>; 3],
    pub scales: [Option<Scale>; 3],
}
impl Sources<'_> {
    /// Wait for the lines of a reference that a block needs. `end` is the
    /// line after the block in luma samples, `mv` the largest vector.
    fn wait(&self, r: usize, scale: Scale, end: usize, mv: i32) -> Option<()> {
        let frame = self.refs[r].as_ref()?;
        let height = frame.planes[0].h as i64;
        // Vectors count eighths. Filters reach four lines further, and the
        // same again covers rounding of chroma.
        let last = end as i64 + (mv >> 3) as i64 + 1;
        let last = if scale.same() {
            last + 12
        } else {
            ((last * scale.y) >> 14) + 24
        };
        // Vectors that point far outside are changed to end near the edge.
        frame.lines.wait(last.max(24).min(height) as usize);
        Some(())
    }
}
/// Predict all planes of a block.
pub fn predict(
    (h, sources): (&Header, &Sources),
    (planes, buffers): (&mut [Plane<Writer<u16>>; 3], &mut Buffers),
    m: &Mi,
    [row, col]: [usize; 2],
) -> Option<()> {
    let (wide, high) = (
        WIDE[m.size as usize] as usize,
        HIGH[m.size as usize] as usize,
    );
    for (i, &r) in m.refs.iter().enumerate() {
        if r > 0 {
            let r = r as usize - 1;
            let mv = m.mv[i].iter().map(|v| v.y as i32).max()?;
            sources.wait(r, sources.scales[r]?, 8 * (row + high), mv)?;
        }
    }
    for (plane, dest) in planes.iter_mut().enumerate() {
        let area = Area::new(h, (wide, high), (row, col), plane);
        area.predict(sources, (dest, buffers), m, plane)?;
    }
    Some(())
}
struct Area {
    sub: (usize, usize),
    at: [usize; 2],
    size: [usize; 2],
    range: Range,
    max: i32,
}
impl Area {
    fn new(
        h: &Header,
        (wide, high): (usize, usize),
        (row, col): (usize, usize),
        plane: usize,
    ) -> Self {
        let (sx, sy) = h.format.sub(plane);
        let (bw, bh) = ((8 * wide) >> sx, (8 * high) >> sy);
        let (x, y) = ((8 * col) >> sx, (8 * row) >> sy);
        let limit = |at: usize, size: usize, all: usize, s: usize| {
            let from = -((at * 128) as i32) >> s;
            let to = ((all as i32 - size as i32 - at as i32) * 128) >> s;
            let spare = (4 + ((8 * size) >> s) as i32) << 4;
            [from - spare, (to + spare - 16).max(from - spare)]
        };
        let range = Range {
            x: limit(col, wide, h.cols, sx),
            y: limit(row, high, h.rows, sy),
        };

        Self {
            sub: (sx, sy),
            at: [x, y],
            size: [bw, bh],
            range,
            max: (1 << h.format.depth) - 1,
        }
    }
    fn predict(
        &self,
        sources: &Sources,
        (dest, buffers): (&mut Plane<Writer<u16>>, &mut Buffers),
        m: &Mi,
        plane: usize,
    ) -> Option<()> {
        let filter = &TAPS[(m.filter as usize & 3) * 16..][..16];
        for (i, &r) in m.refs.iter().enumerate() {
            if r == 0 {
                break;
            }
            let r = r as usize - 1;
            let scale = sources.scales[r]?;
            let source = &sources.refs[r].as_ref()?.planes[plane].view();
            self.each(m, i, |at, size, mv| {
                let place = Place {
                    at,
                    size,
                    second: i == 1,
                    max: self.max,
                };
                let stride = dest.stride;
                let out = (dest.from(at[0], at[1]), stride);
                let sample = self.sample(mv, place, scale, filter);
                sample.paint(source, out, buffers)
            })
        }
        Some(())
    }
    fn sample<'a>(
        &self,
        mv: Mv,
        place: Place,
        scale: Scale,
        filter: &'a [[i16; 8]],
    ) -> Sampling<'a> {
        let (sx, sy) = self.sub;
        let [x, y] = place.at;
        let range = &self.range;
        let mv = [
            ((mv.x as i32 * 2) >> sx).clamp(range.x[0], range.x[1]),
            ((mv.y as i32 * 2) >> sy).clamp(range.y[0], range.y[1]),
        ];
        let luma = [x << sx, y << sy];

        Sampling {
            place,
            luma,
            mv,
            scale,
            filter,
        }
    }
    fn each(&self, m: &Mi, i: usize, mut go: impl FnMut([usize; 2], [usize; 2], Mv)) {
        let [x, y] = self.at;
        let [bw, bh] = self.size;
        let (sx, sy) = self.sub;
        let mv = &m.mv[i];
        if m.size >= BLOCK_8X8 {
            go([x, y], [bw, bh], mv[0]);
            return;
        }
        for by in 0..bh / 4 {
            for bx in 0..bw / 4 {
                let b = by * (bw / 4) + bx;
                let mv = match (sx, sy) {
                    (0, 0) => mv[b],
                    (0, _) => average(&[mv[b], mv[b + 2]]),
                    // The second block averages the ones in the middle.
                    (_, 0) => average(&[mv[b], mv[b + 1]]),
                    _ => average(mv),
                };
                go([x + 4 * bx, y + 4 * by], [4, 4], mv);
            }
        }
    }
}
struct Sampling<'a> {
    place: Place,
    luma: [usize; 2],
    mv: [i32; 2],
    scale: Scale,
    filter: &'a [[i16; 8]],
}
impl Sampling<'_> {
    fn paint(self, source: &Plane<&[u16]>, out: (&mut [u16], usize), buffers: &mut Buffers) {
        if self.scale.same() {
            let Self {
                filter, mv, place, ..
            } = self;
            let limits = [source.w, source.h];
            let filters = mv.map(|v| Some(v as usize & 15).filter(|&v| v > 0).map(|v| &filter[v]));
            let mv = mv.map(|v| v >> 4);

            mc::put(
                (source, limits),
                out,
                (place, mv, filters),
                &mut buffers.plain,
            );
        } else {
            self.scaled(source, out, buffers)
        }
    }
    fn offset(&self) -> [i64; 2] {
        let Self {
            place: p,
            luma,
            mv,
            scale,
            ..
        } = *self;
        let start = |at: usize, luma: usize, mv: i32, s: i64| {
            let base = (at as i64 * s) >> 14;
            let fraction = ((16 * luma as i64 * s) >> 14) & 15;
            (base << 4) + ((mv as i64 * s) >> 14) + fraction
        };
        let x = start(p.at[0], luma[0], mv[0], scale.x);
        let y = start(p.at[1], luma[1], mv[1], scale.y);

        [x, y]
    }
    fn rows(&self, source: &Plane<&[u16]>, b: &mut Buffers, [x, y]: [i64; 2], step_y: i64) {
        let Self {
            place: p,
            filter,
            scale,
            ..
        } = *self;
        let step_x = (16 * scale.x) >> 14;
        let [w, h] = p.size;
        let lines = ((((h as i64 - 1) * step_y + 15) >> 4) + 8) as usize;
        b.tall.resize(TALL * ROW, 0);
        let (last_x, last_y) = (source.w as i64 - 1, source.h as i64 - 1);
        for (r, o) in b.tall.chunks_mut(ROW).take(lines).enumerate() {
            let line = source.row(((y >> 4) + r as i64 - 3).clamp(0, last_y) as usize);
            for (c, o) in o[..w].iter_mut().enumerate() {
                let at = x + step_x * c as i64;
                let f = &filter[at as usize & 15];
                let mut sum = 0;
                for (k, f) in f.iter().enumerate() {
                    let s = line[((at >> 4) + k as i64 - 3).clamp(0, last_x) as usize];
                    sum += s as i32 * *f as i32;
                }
                finish::<0>(o, sum, p.max);
            }
        }
    }
    /// Predict from a reference of another size.
    fn scaled(self, source: &Plane<&[u16]>, (out, stride): (&mut [u16], usize), b: &mut Buffers) {
        let [x, y] = self.offset();
        let step_y = (16 * self.scale.y) >> 14;
        self.rows(source, b, [x, y], step_y);
        let Self {
            place: p, filter, ..
        } = self;
        let [w, h] = p.size;
        let lines = out.chunks_mut(stride);
        for (r, o) in lines.take(h).enumerate() {
            let at = (y & 15) + step_y * r as i64;
            let f = &filter[at as usize & 15];
            let src = &b.tall[(at >> 4) as usize * ROW..];
            if p.second {
                across::<1>((src, ROW), f, &mut o[..w], p.max);
            } else {
                across::<0>((src, ROW), f, &mut o[..w], p.max);
            }
        }
    }
}

#[test]
fn chroma_averages_signed_pairs_in_subblock_order() {
    let area = Area {
        sub: (1, 0),
        at: [8, 16],
        size: [4, 8],
        range: Range {
            x: [0; 2],
            y: [0; 2],
        },
        max: 255,
    };
    let mut block = Mi::default();
    block.mv[0] = [1, 2, 5, 8].map(|x| Mv { x, y: -x });
    let mut got = Vec::new();
    area.each(&block, 0, |at, size, v| got.push((at, size, v.x, v.y)));
    assert_eq!(got, [([8, 16], [4, 4], 2, -2), ([8, 20], [4, 4], 4, -4)]);
}
