//! Super resolution and loop restoration (sections 7.16 and 7.17).
use super::block::{Restore, restore_units};
use super::header::{Header, NONE, SELF_GUIDED, Sequence, WIENER};
use super::tables::*;
use crate::planar::Plane;
use crate::pool::Writer;
use crate::simd::vectorized;
use std::ops::Range;

/// Stretch the lines of a plane to its full width.
pub fn upscale(
    (s, h): (&Sequence, &Header),
    plane: usize,
    p: &Plane<Writer<u16>>,
    out: &mut Plane<Writer<u16>>,
) {
    let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
    let from = (h.width + sx) >> sx;
    let to = (h.upscaled + sx) >> sx;
    let rows = (h.height + sy) >> sy;
    let (step, first) = scale_positions(from, to);
    let last = ((h.mi_cols * 4) >> sx) as i32 - 1;
    let max = (1 << s.depth) - 1;
    // The filter reads 4 samples before and after the line.
    let mut line = vec![0; last as usize + 1 + 16];
    for y in 0..rows {
        line[8..][..last as usize + 1].copy_from_slice(&p.row(y)[..last as usize + 1]);
        let (a, b) = (line[8], line[8 + last as usize]);
        line[..8].fill(a);
        line[9 + last as usize..].fill(b);
        for (x, o) in out.from(0, y)[..to].iter_mut().enumerate() {
            let at = first + (x * step) as i32;
            let f = &UPSCALE_FILTER[(at & 0x3fff) as usize >> 8];
            // The integer part starts one sample early: 3 + 1 before.
            let near = &line[(((at >> 14) + 8 - 3).clamp(0, last + 9)) as usize..][..8];
            let sum: i32 = f.iter().zip(near).map(|(&f, &v)| f as i32 * v as i32).sum();
            *o = ((sum + 64) >> 7).clamp(0, max) as u16;
        }
    }
}

fn scale_positions(from: usize, to: usize) -> (usize, i32) {
    let step = ((from << 14) + to / 2) / to;
    let error = (to * step) as i32 - ((from << 14) as i32);
    let first = (-(((to - from) << 13) as i32) + (to / 2) as i32) / to as i32 + 128 - error / 2;
    let first = (first & 0x3fff) - (1 << 14);

    (step, first)
}
/// Rows of a stripe with the samples around them.
const WIDE: usize = 400;
const HIGH: usize = 70;
pub struct Buffers {
    source: [u16; WIDE * HIGH],
    middle: [i32; WIDE * HIGH],
    filtered: [[i32; WIDE * HIGH]; 2],
    a: [i32; WIDE * HIGH],
    b: [i32; WIDE * HIGH],
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            source: [0; WIDE * HIGH],
            middle: [0; WIDE * HIGH],
            filtered: [[0; WIDE * HIGH]; 2],
            a: [0; WIDE * HIGH],
            b: [0; WIDE * HIGH],
        }
    }
}
/// Inputs for one restoration plane. Only samples beyond a stripe
/// boundary use the unenhanced picture.
pub(super) struct Inputs<'a> {
    pub sequence: &'a Sequence,
    pub header: &'a Header,
    pub plane: usize,
    pub before: &'a Plane<Writer<u16>>,
    pub src: &'a Plane<Writer<u16>>,
    pub units: &'a [Restore],
}

pub(super) fn filter(
    input: Inputs<'_>,
    out: &mut Plane<Writer<u16>>,
    t: &mut Buffers,
    range: Range<usize>,
) {
    let (s, h, plane) = (input.sequence, input.header, input.plane);
    let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
    let (cols, rows) = restore_units(s, h, plane);
    let width = (h.upscaled + sx) >> sx;
    let height = (h.height + sy) >> sy;
    let size = 1 << h.lr_shift[plane];
    let offset = 8 >> sy;
    let mut y = range.start;
    let bottom = range.end.min(height);
    let dimensions = [width, height];
    while y < bottom {
        let extent = stripe_extent(y, sy);
        let lines = (extent.end as usize).min(bottom) - y;
        let unit_row = ((y + offset) / size).min(rows - 1);
        let units = &input.units[unit_row * cols..][..cols];

        let stripe = Stripe::new(&input, dimensions, y..y + lines, extent);
        stripe.columns(units, size, out, t);
        y += lines;
    }
}

fn stripe_extent(y: usize, sy: usize) -> Range<isize> {
    let offset = 8 >> sy;
    let stripe = (y + offset) / (64 >> sy);
    let start = (stripe * (64 >> sy)) as isize - offset as isize;
    let end = start + (64 >> sy) as isize;

    start..end
}
#[test]
fn stripe_boundary_scales_for_vertical_subsampling() {
    assert_eq!(stripe_extent(55, 0), -8..56);
    assert_eq!(stripe_extent(56, 0), 56..120);
    assert_eq!(stripe_extent(27, 1), -4..28);
    assert_eq!(stripe_extent(28, 1), 28..60);
}
struct Stripe<'a> {
    input: &'a Inputs<'a>,
    size: [usize; 2],
    y: usize,
    lines: usize,
    extent: Range<isize>,
}

impl<'a> Stripe<'a> {
    fn new(
        input: &'a Inputs<'a>,
        size: [usize; 2],
        range: Range<usize>,
        extent: Range<isize>,
    ) -> Self {
        Self {
            input,
            size,
            y: range.start,
            lines: range.len(),
            extent,
        }
    }
    fn columns(
        &self,
        units: &[Restore],
        size: usize,
        out: &mut Plane<Writer<u16>>,
        t: &mut Buffers,
    ) {
        let width = self.size[0];
        let cols = units.len();
        for (col, unit) in units.iter().enumerate() {
            let x0 = col * size;
            let x1 = if col + 1 == cols { width } else { x0 + size };

            self.filter(unit, x0..x1, out, t);
        }
    }
    fn filter(
        &self,
        unit: &Restore,
        columns: Range<usize>,
        out: &mut Plane<Writer<u16>>,
        t: &mut Buffers,
    ) {
        let (x0, x1) = (columns.start, columns.end);
        let (src, y, lines) = (self.input.src, self.y, self.lines);
        if unit.kind == NONE {
            for y in y..y + lines {
                out.from(x0, y)[..x1 - x0].copy_from_slice(&src.row(y)[x0..x1])
            }
            return;
        }

        self.gather(columns, t);
        let tile = Tile {
            size: [x1 - x0, lines],
            stride: out.stride,
            depth: self.input.sequence.depth as u32,
            output: out.from(x0, y),
        };
        t.apply(unit, tile);
    }
    // Gather the stripe with three samples on every side.
    fn gather(&self, columns: Range<usize>, t: &mut Buffers) {
        let (x0, x1) = (columns.start, columns.end);
        let [width, height] = self.size;
        let (y, lines) = (self.y, self.lines);
        let (start, end) = (self.extent.start, self.extent.end);
        let (before, src) = (self.input.before, self.input.src);
        let w = x1 - x0;

        let rows = t.source.as_chunks_mut::<WIDE>().0;
        for (i, line) in rows.iter_mut().take(lines + 6).enumerate() {
            let at = (y as isize + i as isize - 3).clamp(0, height as isize - 1);
            let row = if at < start {
                before.row(at.max(start - 2) as usize)
            } else if at >= end {
                before.row(at.min(end + 1) as usize)
            } else {
                src.row(at as usize)
            };
            let left = x0.min(3);
            let right = (width - x1).min(3);
            line[3 - left..3 + w + right].copy_from_slice(&row[x0 - left..x1 + right]);
            let (a, b) = (line[3 - left], line[2 + w + right]);
            line[..3 - left].fill(a);
            line[3 + w + right..6 + w].fill(b);
        }
    }
}

struct Tile<'a> {
    size: [usize; 2],
    stride: usize,
    depth: u32,
    output: &'a mut [u16],
}

impl Buffers {
    fn apply(&mut self, unit: &Restore, tile: Tile<'_>) {
        match unit.kind {
            WIENER => wiener(&self.source, &mut self.middle, tile, unit.wiener),
            SELF_GUIDED => self.guided(unit, tile),
            _ => {}
        }
    }

    fn guided(&mut self, unit: &Restore, tile: Tile<'_>) {
        let p = SGR_PARAMS[unit.set as usize & 15];
        let enabled = [p[0] > 0, p[2] > 0];
        if enabled[0] {
            self.guide::<2>(&tile, p[1] as u32, 0);
        }
        if enabled[1] {
            self.guide::<1>(&tile, p[3] as u32, 1);
        }
        combine(
            &self.source,
            &self.filtered,
            enabled,
            unit.weights.map(i32::from),
            tile,
        );
    }

    fn guide<const R: usize>(&mut self, tile: &Tile<'_>, scale: u32, index: usize) {
        box_filter::<R>(
            &self.source,
            tile.size,
            scale,
            tile.depth - 8,
            &mut self.a,
            &mut self.b,
            &mut self.filtered[index],
        );
    }
}
vectorized! {
    fn wiener(
        src: &[u16; WIDE * HIGH], middle: &mut [i32; WIDE * HIGH],
        tile: Tile<'_>, coeffs: [[i8; 3]; 2],
    ) {
        let Tile { size: [w, h], stride, depth, output: out } = tile;
        let first = if depth == 12 { 5 } else { 3 };
        let taps = coeffs.map(|c| {
            let c = c.map(|v| v as i32);
            [c[0], c[1], c[2], 128 - 2 * (c[0] + c[1] + c[2])]
        });
        let offset = 1 << (depth + 6 - first);
        let limit = (1 << (depth + 8 - first)) - 1 - offset;
        let half = 1 << first >> 1;
        let f = taps[1];
        let rows = middle.as_chunks_mut::<WIDE>().0.iter_mut();
        for (o, s) in rows.zip(src.as_chunks::<WIDE>().0).take(h + 6) {
            let s = &s[..w + 6];
            for (x, o) in o[..w].iter_mut().enumerate() {
                let s: &[u16; 7] = s[x..x + 7].try_into().unwrap();
                let pair = |i: usize| (s[i] as i32 + s[6 - i] as i32) * f[i];
                let sum = pair(0) + pair(1) + pair(2) + s[3] as i32 * f[3];
                *o = ((sum + half) >> first).clamp(-offset, limit);
            }
        }
        let second = 14 - first;
        let half = 1 << second >> 1;
        let f = taps[0];
        let max = (1 << depth) - 1;
        for (y, o) in out.chunks_mut(stride).take(h).enumerate() {
            let r: [&[i32]; 7] = std::array::from_fn(|i| &middle[(y + i) * WIDE..][..w]);
            for (x, o) in o[..w].iter_mut().enumerate() {
                let pair = |i: usize| (r[i][x] + r[6 - i][x]) * f[i];
                let sum = pair(0) + pair(1) + pair(2) + r[3][x] * f[3];
                *o = ((sum + half) >> second).clamp(0, max) as u16;
            }
        }
    }
    /// Self guided filter with boxes reaching R samples; those of two use
    /// only every other row.
    fn box_filter<const R: usize>(
        src: &[u16; WIDE * HIGH], size: [usize; 2], eps: u32, up: u32,
        a: &mut [i32; WIDE * HIGH], b: &mut [i32; WIDE * HIGH], out: &mut [i32; WIDE * HIGH],
    ) {
        let [w, h] = size;
        let n = ((2 * R + 1) * (2 * R + 1)) as u32;
        let n2e = n * n * eps;
        let scale = ((1 << 20) + n2e / 2) / n2e;
        let part = (4096 + n / 2) / n;
        let every = if R == 2 { 2 } else { 1 };
        let table = &RATIOS;
        // Row and column 0 of the statistics lie just outside the block.
        let mut squares = [0u32; WIDE];
        let mut sums = [0u32; WIDE];
        for i in (0..h + 2).step_by(every) {
            // Source row 3 is row 0 of the block.
            let top = i + 2 - R;
            let n_wide = w + 6;
            squares[..n_wide].fill(0);
            sums[..n_wide].fill(0);
            for line in src[top * WIDE..].as_chunks::<WIDE>().0.iter().take(2 * R + 1) {
                for ((q, s), &v) in squares[..n_wide]
                    .iter_mut().zip(&mut sums[..n_wide]).zip(&line[..n_wide]) {
                    *q += v as u32 * v as u32;
                    *s += v as u32;
                }
            }
            let (a, b) = (&mut a[i * WIDE..][..w + 2], &mut b[i * WIDE..][..w + 2]);
            let at = 2 - R;
            let mut p = [0u32; WIDE];
            for j in 0..w + 2 {
                let mut q = 0;
                let mut s = 0;
                for d in 0..2 * R + 1 {
                    q += squares[at + j + d];
                    s += sums[at + j + d];
                }
                let round = 1 << up >> 1;
                let q = (q + (1 << (2 * up) >> 1)) >> (2 * up);
                let d = (s + round) >> up;
                let v = (q * n).saturating_sub(d * d);
                p[j] = v.wrapping_mul(scale).wrapping_add(1 << 19) >> 20;
                b[j] = s as i32;
            }
            for j in 0..w + 2 {
                let ratio = table[p[j].min(255) as usize] as u32;
                a[j] = ratio as i32;
                b[j] = (((256 - ratio) * b[j] as u32 * part + 2048) >> 12) as i32;
            }
        }
        for i in 0..h {
            let o = &mut out[i * WIDE..][..w];
            let s = &src[(i + 3) * WIDE + 3..][..w];
            fn rows(t: &[i32; WIDE * HIGH], i: usize, w: usize) -> [&[i32]; 3] {
                std::array::from_fn(|k| &t[(i + k) * WIDE..][..w + 2])
            }
            let (ra, rb) = (rows(a, i, w), rows(b, i, w));
            if R == 1 {
                let sum = |r: &[&[i32]; 3], j: usize| {
                    (r[0][j + 1] + r[1][j] + r[1][j + 1] + r[1][j + 2] + r[2][j + 1]) * 4
                        + (r[0][j] + r[0][j + 2] + r[2][j] + r[2][j + 2]) * 3
                };
                for j in 0..w {
                    o[j] = (sum(&ra, j) * s[j] as i32 + sum(&rb, j) + 256) >> 9;
                }
            } else if i & 1 == 0 {
                let sum = |r: &[&[i32]; 3], j: usize| {
                    (r[0][j + 1] + r[2][j + 1]) * 6
                        + (r[0][j] + r[0][j + 2] + r[2][j] + r[2][j + 2]) * 5
                };
                for j in 0..w {
                    o[j] = (sum(&ra, j) * s[j] as i32 + sum(&rb, j) + 256) >> 9;
                }
            } else {
                let sum = |r: &[&[i32]; 3], j: usize| r[1][j + 1] * 6 + (r[1][j] + r[1][j + 2]) * 5;
                for j in 0..w {
                    o[j] = (sum(&ra, j) * s[j] as i32 + sum(&rb, j) + 128) >> 8;
                }
            }
        }
    }
    fn combine(
        src: &[u16; WIDE * HIGH], filtered: &[[i32; WIDE * HIGH]; 2],

        used: [bool; 2], weights: [i32; 2], tile: Tile<'_>,
    ) {
        let Tile { size: [w, h], stride, depth, output: out } = tile;
        let max = (1 << depth) - 1;
        let [w0, w1] = weights;
        let w2 = 128 - w0 - w1;
        for (y, o) in out.chunks_mut(stride).take(h).enumerate() {
            let s = &src[(y + 3) * WIDE + 3..][..w];
            let f = [0, 1].map(|i| &filtered[i][y * WIDE..][..w]);
            for (x, o) in o[..w].iter_mut().enumerate() {
                let u = (s[x] as i32) << 4;
                let a = if used[0] { f[0][x] } else { u };
                let b = if used[1] { f[1][x] } else { u };
                let v = w1 * u + w0 * a + w2 * b;
                *o = ((v + 1024) >> 11).clamp(0, max) as u16;
            }
        }
    }
}
/// 256 * z / (z + 1), rounded and never zero.
static RATIOS: [u16; 256] = {
    let mut t = [0; 256];
    let mut z = 1;
    while z < 255 {
        t[z] = (((z << 8) + z / 2) / (z + 1)) as u16;
        z += 1;
    }
    t[0] = 1;
    t[255] = 256;
    t
};

#[test]
fn identity_wiener_preserves_depth_and_padding() {
    let mut src = [0; WIDE * HIGH];
    let mut middle = [0; WIDE * HIGH];
    for depth in [8, 10, 12] {
        let sample = (1 << depth) - 1;
        src.fill(sample);
        let mut out = [0; 12];
        let tile = Tile {
            size: [4, 2],
            stride: 6,
            depth,
            output: &mut out,
        };
        wiener(&src, &mut middle, tile, [[0; 3]; 2]);
        for row in out.as_chunks::<6>().0 {
            assert_eq!(&row[..4], &[sample; 4]);
            assert_eq!(&row[4..], &[0; 2]);
        }
    }
}
