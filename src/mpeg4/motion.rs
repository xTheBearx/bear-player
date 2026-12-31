//! Motion compensation: half and quarter sample filters, fields, overlapped
//! blocks and global motion.
use super::Bugs;
use crate::simd::vectorized;
mod global;

mod filters;
use filters::{cubic, half, quarter, sixteenth, warp};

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
}
