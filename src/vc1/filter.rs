//! Smoothing and deblocking of reconstructed pictures.

use super::*;

impl Work<'_> {
    // Smooth the edges between intra blocks, section 8.5. Samples are only
    // clamped after both directions.
    pub(super) fn smooth(&mut self, starts: &[usize]) {
        let p = self.p;
        if !p.overlap {
            return;
        }
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let (cols, rows) = (mb * self.mw, mb * self.mh);
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let base = self.offset * stride;
            let on = |x: usize, y: usize| {
                let bits = self.intra[y / mb * self.mw + x / mb];
                bits & if plane == 0 {
                    32 >> (y % 2 * 2 + x % 2)
                } else {
                    4 >> plane
                } != 0
            };
            let wide = &mut self.wide[plane];
            for vertical in [true, false] {
                // Interlaced frames only smooth sideways.
                if p.interlaced && !vertical {
                    break;
                }
                let (dx, dy, d, step) = if vertical {
                    (1, 0, 1, line)
                } else {
                    (0, 1, line, 1)
                };
                for y in dy..rows {
                    if !vertical && y % mb == 0 && starts.contains(&(y / mb)) {
                        continue;
                    }
                    for x in dx..cols {
                        if !on(x, y) || !on(x - dx, y - dy) {
                            continue;
                        }
                        smooth_edge(wide, base + 8 * (y * line + x), d, step);
                    }
                }
            }
            for (o, &v) in self.frame.planes[plane].iter_mut().zip(&*wide) {
                if v != i16::MIN {
                    *o = (v as i32 + 128).clamp(0, 255) as u8
                }
            }
        }
    }
    pub(super) fn deblock(&mut self, starts: &[usize]) {
        let p = self.p;
        for plane in 0..3 {
            let mb = if plane == 0 { 2 } else { 1 };
            let cols = mb * self.mw;
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let data = &mut self.frame.planes[plane][self.offset * stride..];
            for (i, &start) in starts.iter().enumerate() {
                let end = starts.get(i + 1).copied().unwrap_or(self.mh);
                if p.interlaced {
                    filter_fields(
                        data,
                        (stride, p.q),
                        (&self.fields, &self.splits, plane),
                        8 * mb * start..8 * mb * end,
                    )
                } else {
                    let edges = match (p.kind, p.field()) {
                        (P, _) | (B, true) => &self.edges[plane][..],
                        _ => &[],
                    };
                    filter_edges(
                        data,
                        (line, p.q),
                        (cols, mb * start..mb * end),
                        (edges, p.kind == B),
                    )
                }
            }
        }
    }
}

fn smooth_edge(wide: &mut [i16], start: usize, d: usize, step: usize) {
    for i in 0..8 {
        let at = start + i * step;
        // Lost macroblocks have nothing to smooth.
        if wide[at] == i16::MIN || wide[at - d] == i16::MIN {
            continue;
        }
        let outer = wide[at + d] - wide[at - 2 * d];
        let inner = outer + wide[at] - wide[at - d];
        let r = 4 - (i % 2) as i16;
        let a = (outer + r) >> 3;
        let b = (inner + 7 - r) >> 3;
        wide[at - 2 * d] += a;
        wide[at - d] += b;
        wide[at] -= b;
        wide[at + d] -= a
    }
}

#[test]
fn overlap_filter_skips_lost_blocks_and_alternates_rounding() {
    let mut wide = [0i16; 32];
    for row in wide.as_chunks_mut::<4>().0 {
        row.copy_from_slice(&[0, 0, 8, 4]);
    }
    wide[9] = i16::MIN;
    smooth_edge(&mut wide, 2, 1, 4);
    assert_eq!(&wide[..4], &[1, 1, 7, 3]);
    assert_eq!(&wide[4..8], &[0, 2, 6, 4]);
    assert_eq!(&wide[8..12], &[0, i16::MIN, 8, 4]);
    assert_eq!(&wide[28..], &[0, 2, 6, 4]);
}

// ST 421, section 8.6. Test the third pair first. A successful
// gradient test enables its neighbours even if the correction rounds to zero.
fn smooth(p: &mut [u8], i: usize, d: usize, q: i32) -> bool {
    let gradient = |k: usize| {
        let at = |n: usize| p[k + n * d] as i32;
        (2 * (at(0) - at(3)) - 5 * (at(1) - at(2)) + 4) >> 3
    };
    let center = gradient(i - 2 * d);
    let side = gradient(i - 4 * d).abs().min(gradient(i).abs());
    let a = p[i - d] as i32;
    let b = p[i] as i32;
    let limit = (a - b) / 2;
    if center.abs() >= q || side >= center.abs() || limit == 0 {
        return false;
    }
    let change = 5 * (side * center.signum() - center) / 8;
    let correction = change.clamp(limit.min(0), limit.max(0));
    p[i - d] = (a - correction) as u8;
    p[i] = (b + correction) as u8;
    true
}
// The edges of blocks of 8 by 8 in progressive pictures and fields come
// before those between transforms, section 8.6.2, first across lines.

fn filter_edges(
    p: &mut [u8],
    (line, q): (usize, usize),
    (cols, rows): (usize, std::ops::Range<usize>),
    (blocks, all): (&[Edge], bool),
) {
    for vertical in [false, true] {
        for inner in [false, true] {
            if inner && blocks.is_empty() {
                continue;
            }
            let pass = Pass {
                line,
                q,
                cols,
                blocks,
                all,
                vertical,
                inner,
            };
            pass.apply(p, rows.clone());
        }
    }
}

struct Pass<'a> {
    line: usize,
    q: usize,
    cols: usize,
    blocks: &'a [Edge],
    all: bool,
    vertical: bool,
    inner: bool,
}

type Step = (usize, usize);

impl Pass<'_> {
    fn apply(&self, p: &mut [u8], rows: std::ops::Range<usize>) {
        let (dx, dy, across, along) = if self.vertical {
            (1, 0, 1, self.line)
        } else {
            (0, 1, self.line, 1)
        };
        for y in rows.start + if self.inner { 0 } else { dy }..rows.end {
            for x in (if self.inner { 0 } else { dx })..self.cols {
                self.parts(p, (x, y), (dx, dy), (across, along));
            }
        }
    }

    fn parts(
        &self,
        p: &mut [u8],
        (x, y): (usize, usize),
        direction: (usize, usize),
        (across, along): Step,
    ) {
        let extra = usize::from(self.inner) * across;
        for part in 0..2 {
            if self.enabled(y * self.cols + x, part, direction) {
                let start = 8 * (y * self.line + x);
                let base = start + 4 * (part * along + extra);
                smooth_group(p, base, (across, along), self.q);
            }
        }
    }

    fn enabled(&self, i: usize, part: usize, (dx, dy): (usize, usize)) -> bool {
        if self.blocks.is_empty() {
            return true;
        }
        let a = self.blocks[i];
        let mask = 1 + u8::from(self.vertical);
        if self.inner && a.split & mask == 0 {
            return false;
        }
        let b = if self.inner {
            a
        } else {
            self.blocks[i - dy * self.cols - dx]
        };
        let low = part * (1 + dx);
        let high = low + 1 + dy;
        let (u, v) = if self.inner { (high, low) } else { (low, high) };
        let same = (a.vector, a.same) == (b.vector, b.same);
        let empty = a.coded & (1 << u) == 0 && b.coded & (1 << v) == 0;
        !((self.inner || !self.all) && same && empty)
    }
}

fn smooth_group(p: &mut [u8], base: usize, (across, along): Step, q: usize) {
    if smooth(p, base + 2 * along, across, q as i32) {
        for i in [0, 1, 3] {
            smooth(p, base + i * along, across, q as i32);
        }
    }
}
// Figures 153 to 156 for interlaced frames. Horizontal edges join samples two
// lines apart. A field transform has no such edge inside a macroblock.
type Fields<'a> = (&'a [bool], &'a [[u8; 6]], usize);

fn field_shape(
    (fields, splits, plane): Fields,
    w: usize,
    (x, y, parity): (usize, usize, usize),
) -> (bool, u8) {
    let mb = if plane == 0 { 16 } else { 8 };
    let k = y / mb * (w / mb) + x / mb;
    let field = plane == 0 && fields[k];
    let block = if plane > 0 {
        3 + plane
    } else {
        x / 8 % 2 + 2 * if field { parity } else { y / 8 % 2 }
    };
    (field, splits[k][block])
}

fn filter_fields(
    p: &mut [u8],
    (w, q): (usize, usize),
    info: Fields<'_>,
    rows: std::ops::Range<usize>,
) {
    for y in (rows.start + 8..=rows.end.saturating_sub(8)).step_by(4) {
        for x in (0..w).step_by(4) {
            horizontal_field_edges(p, (w, q), info, (x, y));
        }
    }
    for x in (4..w).step_by(4) {
        for y in rows.clone().step_by(8) {
            vertical_field_edges(p, (w, q), info, (x, y));
        }
    }
}

fn horizontal_field_edges(
    p: &mut [u8],
    (w, q): (usize, usize),
    info: Fields,
    (x, y): (usize, usize),
) {
    for parity in 0..2 {
        let (field, shape) = field_shape(info, w, (x, y, parity));
        let step = if field { 16 } else { 8 };
        if y % step == 0 || (y % step == step / 2 && shape & 1 != 0) {
            smooth_group(p, (y + parity) * w + x, (2 * w, 1), q)
        }
    }
}

fn vertical_field_edges(
    p: &mut [u8],
    (w, q): (usize, usize),
    info: Fields,
    (x, y): (usize, usize),
) {
    for parity in 0..2 {
        if x % 8 == 0 || field_shape(info, w, (x, y, parity)).1 & 2 != 0 {
            smooth_group(p, (y + parity) * w + x, (1, 2 * w), q)
        }
    }
}
