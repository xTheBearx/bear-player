//! Motion compensation: half and quarter sample filters, fields, overlapped
//! blocks and global motion.
use super::Bugs;
use crate::simd::vectorized;

pub type Vector = [i32; 2];

/// The prediction of one macroblock.
#[derive(Clone)]
pub struct Block {
    pub y: [u8; 256],
    pub c: [[u8; 64]; 2],
}
impl Block {
    pub const EMPTY: Self = Self {
        y: [0; 256],
        c: [[0; 64]; 2],
    };
    /// The mean of two predictions.
    pub fn mix(&mut self, other: &Self) {
        mean(&mut self.y, &other.y);
        for (a, b) in self.c.iter_mut().zip(&other.c) {
            mean(a, b)
        }
    }
}
vectorized! {
fn mean(a: &mut [u8], b: &[u8]) {
    for (a, b) in a.iter_mut().zip(b) {
        *a = ((*a as u16 + *b as u16 + 1) >> 1) as u8
    }
}
}

/// Samples of a reference with the size up to which they count.
#[derive(Clone, Copy)]
pub struct Plane<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub size: [i32; 2],
}
// Seventeen rows and columns, and room for three more for Windows Media.
const SIDE: usize = 20;
type Buffer = [u8; SIDE * SIDE];
impl<'a> Plane<'a> {
    /// A block that may reach beyond the borders, whose samples repeat. For
    /// fields, `y` counts lines of the field with parity `field`.
    fn fetch<'b>(
        &self,
        [x, y]: Vector,
        (w, h): (usize, usize),
        field: Option<usize>,
        buffer: &'b mut Buffer,
    ) -> (&'b [u8], usize)
    where
        'a: 'b,
    {
        let (step, first) = match field {
            Some(f) => (2, 2 * y as isize + f as isize),
            None => (1, y as isize),
        };
        let last = first + (step * (h - 1)) as isize;
        let [right, bottom] = self.size;
        if x >= 0 && x + w as i32 <= right && first >= 0 && last < bottom as isize {
            let start = first as usize * self.stride + x as usize;
            return (&self.data[start..], self.stride * step);
        }
        for (i, row) in buffer
            .as_chunks_mut::<SIDE>()
            .0
            .iter_mut()
            .take(h)
            .enumerate()
        {
            let line = (first + (i * step) as isize).clamp(0, bottom as isize - 1) as usize;
            let line = &self.data[line * self.stride..][..right as usize];
            for (j, v) in row[..w].iter_mut().enumerate() {
                *v = line[(x + j as i32).clamp(0, right - 1) as usize]
            }
        }
        (&*buffer, SIDE)
    }
}

// Where a prediction goes.
struct Target<'a> {
    data: &'a mut [u8],
    stride: usize,
    w: usize,
    h: usize,
}
vectorized! {
/// Bilinear half sample positions. `low` is one when halves round down.
fn half(t: &mut Target, src: &[u8], stride: usize, half: [bool; 2], low: u16) {
    let (w, h) = (t.w, t.h);
    for (i, out) in t.data.chunks_mut(t.stride).take(h).enumerate() {
        let out = &mut out[..w];
        let a = &src[i * stride..][..w + half[0] as usize];
        match half {
            [false, false] => out.copy_from_slice(a),
            [true, false] => {
                for (o, (a, b)) in out.iter_mut().zip(a.iter().zip(&a[1..])) {
                    *o = ((*a as u16 + *b as u16 + 1 - low) >> 1) as u8
                }
            }
            [false, true] => {
                let b = &src[(i + 1) * stride..][..w];
                for (o, (a, b)) in out.iter_mut().zip(a.iter().zip(b)) {
                    *o = ((*a as u16 + *b as u16 + 1 - low) >> 1) as u8
                }
            }
            [true, true] => {
                let b = &src[(i + 1) * stride..][..w + 1];
                for (x, o) in out.iter_mut().enumerate() {
                    let sum = a[x] as u16 + a[x + 1] as u16 + b[x] as u16 + b[x + 1] as u16;
                    *o = ((sum + 2 - low) >> 2) as u8
                }
            }
        }
    }
}
/// The eight tap filter along rows. It sees `n + 1` samples and mirrors
/// there, so that no block needs more of its neighbours.
fn across(out: &mut [u8], src: &[u8], stride: usize, n: usize, rows: usize, low: i16) {
    for (out, row) in out.as_chunks_mut::<16>().0.iter_mut().zip(src.chunks(stride)).take(rows) {
        let mut t = [0i16; 24];
        for i in 0..=n {
            t[3 + i] = row[i] as i16
        }
        for i in 0..3 {
            t[2 - i] = t[3 + i];
            t[4 + n + i] = t[3 + n - i];
        }
        for (x, o) in out[..n].iter_mut().enumerate() {
            let a = (t[x + 3] + t[x + 4]) * 20 - (t[x + 2] + t[x + 5]) * 6;
            let b = (t[x + 1] + t[x + 6]) * 3 - (t[x] + t[x + 7]);
            *o = ((a + b + 16 - low) >> 5).clamp(0, 255) as u8
        }
    }
}
/// The same along columns.
fn down(out: &mut [u8], src: &[u8], stride: usize, n: usize, low: i16) {
    let line = |y: usize, k: usize| {
        let i = y as isize + k as isize - 3;
        let i = if i < 0 { -1 - i } else { i } as usize;
        let i = if i > n { 2 * n + 1 - i } else { i };
        &src[i * stride..][..n]
    };
    for (y, out) in out.as_chunks_mut::<16>().0.iter_mut().take(n).enumerate() {
        let l: [&[u8]; 8] = std::array::from_fn(|k| line(y, k));
        for (x, o) in out[..n].iter_mut().enumerate() {
            let t = |k: usize| l[k][x] as i16;
            let a = (t(3) + t(4)) * 20 - (t(2) + t(5)) * 6;
            let b = (t(1) + t(6)) * 3 - (t(0) + t(7));
            *o = ((a + b + 16 - low) >> 5).clamp(0, 255) as u8
        }
    }
}
/// Average with samples in rows of sixteen.
fn blend(out: &mut [u8], src: &[u8], stride: usize, n: usize, rows: usize, low: u16) {
    for (out, src) in out.as_chunks_mut::<16>().0.iter_mut().zip(src.chunks(stride)).take(rows) {
        for (o, s) in out[..n].iter_mut().zip(&src[..n]) {
            *o = ((*o as u16 + *s as u16 + 1 - low) >> 1) as u8
        }
    }
}
}
/// Quarter sample positions of a square block.
fn quarter(t: &mut Target, src: &[u8], stride: usize, [dx, dy]: [usize; 2], low: u16, old: bool) {
    let n = t.w;
    if dx | dy == 0 {
        return half(t, src, stride, [false; 2], 0);
    }
    let mut out = [0; 16 * 17];
    let signed = low as i16;
    if dx & 1 == 1 && dy != 0 && old {
        return ancient(t, src, stride, [dx, dy], low);
    }
    if dy == 0 {
        across(&mut out, src, stride, n, n, signed);
        if dx != 2 {
            blend(&mut out, &src[dx / 2..], stride, n, n, low)
        }
    } else if dx == 0 {
        down(&mut out, src, stride, n, signed);
        if dy != 2 {
            blend(&mut out, &src[dy / 2 * stride..], stride, n, n, low)
        }
    } else {
        let mut rows = [0; 16 * 17];
        across(&mut rows, src, stride, n, n + 1, signed);
        if dx != 2 {
            blend(&mut rows, &src[dx / 2..], stride, n, n + 1, low)
        }
        down(&mut out, &rows, 16, n, signed);
        if dy != 2 {
            blend(&mut out, &rows[dy / 2 * 16..], 16, n, n, low)
        }
    }
    for (o, s) in t
        .data
        .chunks_mut(t.stride)
        .zip(out.as_chunks::<16>().0.iter())
        .take(t.h)
    {
        o[..n].copy_from_slice(&s[..n])
    }
}
/// Diagonal positions as libavcodec had them before 2003: the mean of all
/// four neighbours.
fn ancient(t: &mut Target, src: &[u8], stride: usize, [dx, dy]: [usize; 2], low: u16) {
    let n = t.w;
    let signed = low as i16;
    let [mut rows, mut columns, mut both] = [[0; 16 * 17]; 3];
    across(&mut rows, src, stride, n, n + 1, signed);
    down(&mut columns, &src[dx / 2..], stride, n, signed);
    down(&mut both, &rows, 16, n, signed);
    let near = &rows[dy / 2 * 16..];
    let full = &src[dy / 2 * stride + dx / 2..];
    for y in 0..n {
        for x in 0..n {
            let i = 16 * y + x;
            let pair = columns[i] as u16 + both[i] as u16;
            t.data[y * t.stride + x] = if dy == 2 {
                (pair + 1 - low) >> 1
            } else {
                (pair + near[i] as u16 + full[y * stride + x] as u16 + 2 - low) >> 2
            } as u8
        }
    }
}

/// The global motion of a sprite picture.
#[derive(Clone, Copy, Default, Debug)]
pub struct Warp {
    /// Points that do more than shift the picture.
    pub points: usize,
    pub accuracy: u32,
    /// For luma and chroma, in x and y.
    pub offset: [[i32; 2]; 2],
    /// By which x and y move on for each column and each row.
    pub delta: [[i32; 2]; 2],
}

/// What stays the same for all blocks of a macroblock.
pub struct Motion<'a> {
    pub planes: [Plane<'a>; 3],
    /// The visible size, to which some vectors are limited.
    pub size: [i32; 2],
    /// Position of the macroblock.
    pub at: Vector,
    pub quarter: bool,
    pub low: bool,
    pub bugs: Bugs,
}
impl Motion<'_> {
    fn chroma(&self, out: &mut Block, at: Vector, half_at: [bool; 2], low: u16) {
        for (c, p) in out.c.iter_mut().zip(&self.planes[1..]) {
            let mut b = [0; SIDE * SIDE];
            let (src, stride) = p.fetch(at, (9, 9), None, &mut b);
            let t = &mut Target {
                data: c,
                stride: 8,
                w: 8,
                h: 8,
            };
            half(t, src, stride, half_at, low)
        }
    }
    /// One vector for everything.
    pub fn whole(&self, out: &mut Block, mv: Vector) {
        let low = self.low as u16;
        let mut b = [0; SIDE * SIDE];
        let bits = 1 + self.quarter as i32;
        let at = [0, 1].map(|i| self.at[i] * 16 + (mv[i] >> bits));
        let (src, stride) = self.planes[0].fetch(at, (17, 17), None, &mut b);
        let t = &mut Target {
            data: &mut out.y,
            stride: 16,
            w: 16,
            h: 16,
        };
        if self.quarter {
            let part = mv.map(|v| (v & 3) as usize);
            quarter(t, src, stride, part, low, self.bugs.old_quarter);
            let v = mv.map(|v| self.coarse(v));
            let at = [0, 1].map(|i| self.at[i] * 8 + (v[i] >> 1));
            self.chroma(out, at, v.map(|v| v & 1 != 0), low);
        } else {
            half(t, src, stride, mv.map(|v| v & 1 != 0), low);
            self.chroma(out, at.map(|v| v >> 1), mv.map(|v| v & 3 != 0), low);
        }
    }
    /// The chroma vector, in half samples, for a quarter sample luma vector.
    fn coarse(&self, v: i32) -> i32 {
        let v = if self.bugs.quarter_chroma_2 {
            (v >> 1) + [0, 0, 1, 1, 0, 0, 0, 1][v as usize & 7]
        } else if self.bugs.quarter_chroma {
            v >> 1 | v & 1
        } else {
            v / 2
        };
        v >> 1 | v & 1
    }
    /// One vector for the lines of each field.
    pub fn fields(&self, out: &mut Block, mv: [Vector; 2], select: [bool; 2]) {
        let low = self.low as u16;
        for f in 0..2 {
            let [x, y] = mv[f];
            let field = Some(select[f] as usize);
            let mut b = [0; SIDE * SIDE];
            let bits = 1 + self.quarter as i32;
            let at = [self.at[0] * 16 + (x >> bits), self.at[1] * 8 + (y >> bits)];
            let (src, stride) = self.planes[0].fetch(at, (17, 9), field, &mut b);
            let (chroma, part) = if self.quarter {
                let part = [x, y].map(|v| (v & 3) as usize);
                for x in [0, 8] {
                    let t = &mut Target {
                        data: &mut out.y[16 * f + x..],
                        stride: 32,
                        w: 8,
                        h: 8,
                    };
                    quarter(t, &src[x..], stride, part, low, self.bugs.old_quarter);
                }
                let v = [x / 2, y >> 1].map(|v| v >> 1 | v & 1);
                (v.map(|v| v >> 1), v.map(|v| v & 1 != 0))
            } else {
                let t = &mut Target {
                    data: &mut out.y[16 * f..],
                    stride: 32,
                    w: 16,
                    h: 8,
                };
                half(t, src, stride, [x & 1 != 0, y & 1 != 0], low);
                if self.bugs.half_chroma {
                    let v = [x >> 1 | x & 1, y >> 1];
                    (v.map(|v| v >> 1), v.map(|v| v & 1 != 0))
                } else {
                    ([x >> 2, y >> 2], [x & 3 != 0, y & 3 != 0])
                }
            };
            let at = [self.at[0] * 8 + chroma[0], self.at[1] * 4 + chroma[1]];
            for k in 0..2 {
                let plane = &self.planes[k + 1];
                let mut b = [0; SIDE * SIDE];
                let (mut src, mut stride) = plane.fetch(at, (9, 5), field, &mut b);
                let mut joined = [0; SIDE * 5];
                if self.bugs.edge_overlap && k == 0 && select[f] && part[1] && self.outside(mv[f]) {
                    for (i, row) in joined
                        .as_chunks_mut::<SIDE>()
                        .0
                        .iter_mut()
                        .take(4)
                        .enumerate()
                    {
                        row[..9].copy_from_slice(&src[i * stride..][..9])
                    }
                    let mut b = [0; SIDE * SIDE];
                    let first = [at[0], 2 * at[1]];
                    let (row, _) = self.planes[2].fetch(first, (9, 1), None, &mut b);
                    joined[4 * SIDE..][..9].copy_from_slice(&row[..9]);
                    (src, stride) = (&joined, SIDE);
                }
                let t = &mut Target {
                    data: &mut out.c[k][8 * f..],
                    stride: 16,
                    w: 8,
                    h: 4,
                };
                half(t, src, stride, part, low);
            }
        }
    }
    /// Whether the luma block of a field vector leaves the picture. Some
    /// versions of libavcodec then put the first line of the second chroma
    /// plane over the last one of the first.
    fn outside(&self, [x, y]: Vector) -> bool {
        let [w, h] = self.planes[0].size;
        let bits = 1 + self.quarter as i32;
        let part = (1 << bits) - 1;
        let [px, py] = [self.at[0] * 16 + (x >> bits), self.at[1] * 8 + (y >> bits)];
        px < 0 || py < 0 || px >= w - (x & part) - 15 || py >= h / 2 - (y & part) - 7
    }
    /// A block of eight by eight whose vector does not leave the picture far.
    fn limited(&self, (x, y): (i32, i32), mv: Vector, out: &mut [u8], stride: usize) {
        let bits = 1 + self.quarter as i32;
        let mut at = [x + (mv[0] >> bits), y + (mv[1] >> bits)];
        let mut part = mv.map(|v| v & ((1 << bits) - 1));
        for i in 0..2 {
            at[i] = at[i].clamp(-16, self.size[i]);
            if at[i] == self.size[i] {
                part[i] = 0
            }
        }
        let mut b = [0; SIDE * SIDE];
        let (src, from) = self.planes[0].fetch(at, (9, 9), None, &mut b);
        let t = &mut Target {
            data: out,
            stride,
            w: 8,
            h: 8,
        };
        if self.quarter {
            let part = part.map(|v| v as usize);
            quarter(t, src, from, part, self.low as u16, self.bugs.old_quarter)
        } else {
            half(t, src, from, part.map(|v| v != 0), self.low as u16)
        }
    }
    // Chroma for the sum of four luma vectors in half samples.
    fn sum_chroma(&self, out: &mut Block, sum: Vector) {
        let round = |v: i32| {
            let a = v.abs();
            let r = [0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2][a as usize & 15];
            (r + (a >> 3 & !1)) * v.signum()
        };
        let mv = sum.map(round);
        self.limited_chroma(out, mv, mv.map(|v| v & 1 != 0), 1)
    }
    fn limited_chroma(&self, out: &mut Block, mv: Vector, mut part: [bool; 2], bits: u32) {
        let mut at = [0, 1].map(|i| self.at[i] * 8 + (mv[i] >> bits));
        for i in 0..2 {
            at[i] = at[i].clamp(-8, self.size[i] >> 1);
            if at[i] == self.size[i] >> 1 {
                part[i] = false
            }
        }
        self.chroma(out, at, part, self.low as u16)
    }
    /// One vector for each luma block.
    pub fn four(&self, out: &mut Block, mv: [Vector; 4]) {
        let mut sum = [0; 2];
        for (i, v) in mv.into_iter().enumerate() {
            let (x, y) = (i % 2 * 8, i / 2 * 8);
            let at = (self.at[0] * 16 + x as i32, self.at[1] * 16 + y as i32);
            self.limited(at, v, &mut out.y[16 * y + x..], 16);
            for k in 0..2 {
                sum[k] += if self.quarter { v[k] / 2 } else { v[k] }
            }
        }
        self.sum_chroma(out, sum)
    }
    /// Blocks weighted with the predictions for the vectors around them. The
    /// four by four vectors include those of the neighbours.
    pub fn overlapped(&self, out: &mut Block, mv: &[[Vector; 4]; 4]) {
        // Eighths for the own vector, the vertical and the horizontal one.
        const OWN: [[u8; 4]; 4] = [[4, 5, 5, 5], [5, 5, 5, 5], [5, 5, 6, 6], [5, 5, 6, 6]];
        const VERTICAL: [[u8; 4]; 4] = [[2, 2, 2, 2], [1, 1, 2, 2], [1, 1, 1, 1], [1, 1, 1, 1]];
        let mut sum = [0; 2];
        for i in 0..4 {
            let (bx, by) = (i % 2, i / 2);
            let at = (
                self.at[0] * 16 + 8 * bx as i32,
                self.at[1] * 16 + 8 * by as i32,
            );
            let (cx, cy) = (bx + 1, by + 1);
            let own = mv[cy][cx];
            let around = [
                own,
                mv[cy - 1][cx],
                mv[cy + 1][cx],
                mv[cy][cx - 1],
                mv[cy][cx + 1],
            ];
            let mut p = [[0; 64]; 5];
            for (p, v) in p.iter_mut().zip(around) {
                self.limited(at, v, p, 8)
            }
            for y in 0..8 {
                for x in 0..8 {
                    let (u, v) = (x.min(7 - x), y.min(7 - y));
                    let (a, b) = (OWN[v][u], VERTICAL[v][u]);
                    let k = 8 * y + x;
                    let s = |q: usize, w: u8| p[q][k] as u16 * w as u16;
                    let value = s(0, a) + s(1 + y / 4, b) + s(3 + x / 4, 8 - a - b);
                    out.y[(8 * by + y) * 16 + 8 * bx + x] = ((value + 4) >> 3) as u8
                }
            }
            for k in 0..2 {
                sum[k] += own[k]
            }
        }
        self.sum_chroma(out, sum)
    }
    /// The bicubic filter of Windows Media Video 8. `shift` adds a quarter
    /// sample to the right.
    pub fn cubic(&self, out: &mut Block, mv: Vector, shift: bool) {
        let mut at = [0, 1].map(|i| self.at[i] * 16 + (mv[i] >> 1));
        let mut part = mv.map(|v| v & 1 != 0);
        let mut shift = shift;
        for i in 0..2 {
            at[i] = at[i].clamp(-16, self.size[i]);
            if at[i] <= -16 || at[i] >= self.size[i] {
                part[i] = false;
                shift &= i != 0
            }
        }
        let mut b = [0; SIDE * SIDE];
        let (src, stride) =
            self.planes[0].fetch(at.map(|v| v - 1), (SIDE - 1, SIDE - 1), None, &mut b);
        cubic(
            &mut out.y,
            src,
            stride,
            2 * part[0] as usize + shift as usize,
            part[1],
        );
        self.limited_chroma(out, mv, mv.map(|v| v & 3 != 0), 2)
    }
    /// The motion of the background.
    pub fn global(&self, out: &mut Block, w: &Warp) {
        let Self { at: [x, y], .. } = *self;
        if w.points == 1 {
            return self.shifted(out, w);
        }
        let round = (1 << (2 * w.accuracy + 1)) - self.low as i32;
        let start = |plane: usize, side: i32| {
            [0, 1].map(|i| {
                w.offset[plane][i]
                    .wrapping_add(w.delta[i][0].wrapping_mul(side).wrapping_mul(x))
                    .wrapping_add(w.delta[i][1].wrapping_mul(side).wrapping_mul(y))
            })
        };
        let luma = start(0, 16);
        warp(&mut out.y, 16, &self.planes[0], luma, w, round);
        let chroma = start(1, 8);
        for (c, p) in out.c.iter_mut().zip(&self.planes[1..]) {
            let size = [0, 1].map(|i| (self.planes[0].size[i] + 1) >> 1);
            warp(c, 8, &Plane { size, ..*p }, chroma, w, round)
        }
    }
    // One point only shifts the picture, in up to sixteenths of a sample.
    fn shifted(&self, out: &mut Block, w: &Warp) {
        let bits = w.accuracy + 1;
        let low = self.low as u16;
        for k in 0..3 {
            let side = if k == 0 { 16 } else { 8 };
            let v = w.offset[usize::from(k > 0)];
            let mut at = [0, 1].map(|i| self.at[i] * side + (v[i] >> bits));
            let mut part = v.map(|v| (v << (4 - bits)) & 15);
            for i in 0..2 {
                let end = self.size[i] >> u32::from(k > 0);
                at[i] = at[i].clamp(-side, end);
                if at[i] == end {
                    part[i] = 0
                }
            }
            let n = side as usize;
            let mut b = [0; SIDE * SIDE];
            let (src, stride) = self.planes[k].fetch(at, (n + 1, n + 1), None, &mut b);
            let data = if k == 0 {
                &mut out.y[..]
            } else {
                &mut out.c[k - 1][..]
            };
            if k == 0 && (part[0] | part[1]) & 7 == 0 {
                let t = &mut Target {
                    data,
                    stride: n,
                    w: n,
                    h: n,
                };
                half(t, src, stride, part.map(|v| v != 0), low);
            } else {
                sixteenth(data, n, src, stride, part.map(|v| v as u16), 128 - low)
            }
        }
    }
}
vectorized! {
fn sixteenth(out: &mut [u8], n: usize, src: &[u8], stride: usize, part: [u16; 2], round: u16) {
    let [x, y] = part;
    let f = [(16 - x) * (16 - y), x * (16 - y), (16 - x) * y, x * y];
    for (i, out) in out.chunks_exact_mut(n).enumerate() {
        let a = &src[i * stride..][..n + 1];
        let b = &src[(i + 1) * stride..][..n + 1];
        for (j, o) in out.iter_mut().enumerate() {
            let sum = f[0] * a[j] as u16
                + f[1] * a[j + 1] as u16
                + f[2] * b[j] as u16
                + f[3] * b[j + 1] as u16;
            *o = ((sum + round) >> 8) as u8
        }
    }
}
/// `x` counts quarter samples and `y` tells about a half one.
fn cubic(out: &mut [u8; 256], src: &[u8], stride: usize, x: usize, y: bool) {
    let tap = |a: u8, b: u8, c: u8, d: u8| {
        ((9 * (b as i16 + c as i16) - a as i16 - d as i16 + 8) >> 4).clamp(0, 255) as u8
    };
    // Rows with one line above and two below.
    let rows = |half: bool| {
        let mut rows = [[0; 16]; 19];
        for (y, row) in rows.iter_mut().enumerate() {
            let s = &src[y * stride..][..19];
            if half {
                for (x, o) in row.iter_mut().enumerate() {
                    *o = tap(s[x], s[x + 1], s[x + 2], s[x + 3])
                }
            } else {
                row.copy_from_slice(&s[1 + x / 2..][..16])
            }
        }
        rows
    };
    let columns = |out: &mut [u8; 256], rows: &[[u8; 16]; 19]| {
        for (i, out) in out.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            if y {
                for (x, o) in out.iter_mut().enumerate() {
                    *o = tap(rows[i][x], rows[i + 1][x], rows[i + 2][x], rows[i + 3][x])
                }
            } else {
                *out = rows[i + 1]
            }
        }
    };
    columns(out, &rows(x != 0));
    if x & 1 != 0 {
        // Between a half sample and the full one next to it.
        let mut other = [0; 256];
        columns(&mut other, &rows(false));
        for (o, v) in out.iter_mut().zip(other) {
            *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
        }
    }
}
}
/// Samples along any affine path.
fn warp(out: &mut [u8], n: usize, p: &Plane, at: [i32; 2], w: &Warp, round: i32) {
    let bits = w.accuracy + 1;
    let s = 1 << bits;
    let [right, bottom] = p.size.map(|v| v - 1);
    for (i, out) in out.chunks_exact_mut(n).enumerate() {
        let mut v = [0, 1].map(|k| at[k].wrapping_add(w.delta[k][1].wrapping_mul(i as i32)));
        for o in out {
            let f = v.map(|v| (v >> 16) & (s - 1));
            let [x, y] = v.map(|v| v >> 16 >> bits);
            let (x0, x1) = (x.clamp(0, right), (x + 1).clamp(0, right));
            let (y0, y1) = (y.clamp(0, bottom), (y + 1).clamp(0, bottom));
            let s0 = &p.data[y0 as usize * p.stride..];
            let s1 = &p.data[y1 as usize * p.stride..];
            let row = |r: &[u8]| r[x0 as usize] as i32 * (s - f[0]) + r[x1 as usize] as i32 * f[0];
            *o = ((row(s0) * (s - f[1]) + row(s1) * f[1] + round) >> (2 * bits)) as u8;
            v = [0, 1].map(|k| v[k].wrapping_add(w.delta[k][0]))
        }
    }
}
