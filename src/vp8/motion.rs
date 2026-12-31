//! Modes of predicted macroblocks and motion compensation (RFC 6386 sections
//! 16 to 18).
use super::*;
use crate::mc::{self, Place};

pub(super) type Mv = [i16; 2];
const UPDATE_MV: [[u8; 19]; 2] = [
    [
        237, 246, 253, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 250, 250, 252, 254,
        254,
    ],
    [
        231, 243, 245, 253, 254, 254, 254, 254, 254, 254, 254, 254, 254, 254, 251, 251, 254, 254,
        254,
    ],
];
const MODES: [[u8; 4]; 6] = [
    [7, 1, 1, 143],
    [14, 18, 14, 107],
    [135, 64, 57, 68],
    [60, 56, 128, 65],
    [159, 134, 128, 34],
    [234, 188, 128, 28],
];
#[derive(Clone)]
pub(super) struct Context {
    pub y: [u8; 4],
    pub uv: [u8; 3],
    mv: [[u8; 19]; 2],
    pub bias: [bool; 4],
    pub choice: [u8; 3],
}
impl Default for Context {
    fn default() -> Self {
        Self {
            y: [112, 86, 140, 37],
            uv: [162, 101, 204],
            mv: [
                [
                    162, 128, 225, 146, 172, 147, 214, 39, 156, 128, 129, 132, 75, 145, 178, 206,
                    239, 254, 254,
                ],
                [
                    164, 128, 204, 170, 119, 235, 140, 230, 228, 128, 130, 130, 74, 148, 180, 203,
                    236, 254, 254,
                ],
            ],
            bias: [false; 4],
            choice: [0; 3],
        }
    }
}
impl Context {
    pub fn header(&mut self, r: &mut Reader) {
        for p in &mut self.choice {
            *p = r.take(8) as u8
        }
        for a in [&mut self.y[..], &mut self.uv[..]] {
            if r.flag() {
                for p in a {
                    *p = r.take(8) as u8
                }
            }
        }
        for (a, u) in self.mv.iter_mut().zip(UPDATE_MV) {
            for (p, prob) in a.iter_mut().zip(u) {
                if r.bit(prob) {
                    *p = ((r.take(7) as u8) * 2).max(1)
                }
            }
        }
    }
    fn delta(&self, r: &mut Reader, mut mv: Mv) -> Mv {
        for (v, p) in mv.iter_mut().zip(self.mv) {
            let mut mag = 0;
            if r.bit(p[0]) {
                for k in [0, 1, 2, 9, 8, 7, 6, 5, 4] {
                    mag |= (r.bit(p[9 + k]) as i32) << k;
                }
                if mag < 16 || r.bit(p[12]) {
                    mag |= 8
                }
            } else {
                mag = r.tree(
                    &[2, 8, 4, 6, 0, -1, -2, -3, 10, 12, -4, -5, -6, -7],
                    &p[2..],
                ) as i32
            }
            let mag = if mag != 0 && r.bit(p[1]) { -mag } else { mag };
            *v = v.wrapping_add(2 * mag as i16);
        }
        mv
    }

    fn luma(&self, r: &mut Reader, key: bool) -> u8 {
        (if key {
            r.tree(&[-4, 2, 4, 6, 0, -2, -3, -1], &[145, 156, 163, 128])
        } else {
            r.tree(&[0, 2, 4, 6, -2, -3, -1, -4], &self.y)
        }) as u8
    }
    /// Modes of a macroblock that is predicted from the frame itself.
    /// `above` and `left` hold the modes of 4x4 blocks around it.
    pub fn intra(
        &self,
        r: &mut Reader,
        mb: &mut Mb,
        key: bool,
        (above, left): (&mut [u8], &mut [u8]),
    ) {
        mb.mode = self.luma(r, key);
        if mb.mode == B_PRED {
            for (i, b) in mb.small.iter_mut().enumerate() {
                let (a, l) = (&mut above[i % 4], &mut left[i / 4]);
                let start = (*a as usize * 10 + *l as usize) * 9;
                let probs = if key {
                    &KF[start..]
                } else {
                    &[120, 90, 79, 133, 87, 85, 80, 111, 151]
                };
                *b = r.tree(&SMALL, probs) as u8;
                (*a, *l) = (*b, *b);
            }
        } else {
            above.fill(mb.mode);
            left.fill(mb.mode);
        }
        let probs = if key { &[142, 114, 183] } else { &self.uv };
        mb.uv = r.tree(&[0, 2, -2, 4, -3, -1], probs) as u8;
    }

    fn candidate(&self, b: &Mb, reference: u8) -> Mv {
        let mut mv = b.mv[15];
        if self.bias[b.reference as usize] != self.bias[reference as usize] {
            mv = mv.map(i16::wrapping_neg)
        }

        mv
    }
    fn candidates(&self, [top, left, corner]: [&Mb; 3], reference: u8) -> ([usize; 4], [Mv; 4]) {
        let mut weight = [0; 4];
        let mut cand = [[0; 2]; 4];
        let mut split = 0;
        let mut used = 0;
        for (b, w) in [(top, 2), (left, 2), (corner, 1)] {
            if b.reference == 0 {
                continue;
            }
            split += usize::from(b.mode == 9) * w;
            let mv = self.candidate(b, reference);
            if mv == [0; 2] {
                weight[0] += w;
                continue;
            }
            if mv != cand[used] {
                used += 1;
                cand[used] = mv
            }
            weight[used] += w;
        }
        Self::rank(weight, cand, used, split)
    }
    fn rank(
        mut weight: [usize; 4],
        mut cand: [Mv; 4],
        used: usize,
        split: usize,
    ) -> ([usize; 4], [Mv; 4]) {
        if used == 3 && cand[3] == cand[1] {
            weight[1] += 1
        }
        weight[3] = split;
        if weight[2] > weight[1] {
            weight.swap(1, 2);
            cand.swap(1, 2)
        }
        (weight, cand)
    }

    fn neighbors<'a>(before: &'a [Mb], cols: usize, empty: &'a Mb) -> [&'a Mb; 3] {
        let idx = before.len();
        let x = idx % cols;
        let y = idx / cols;
        let neighbor = |a: usize, b: usize| {
            if x >= a && y >= b {
                &before[idx - a - b * cols]
            } else {
                empty
            }
        };

        [neighbor(0, 1), neighbor(1, 0), neighbor(1, 1)]
    }
    fn constrain(cand: &mut [Mv; 4], idx: usize, [cols, rows]: [usize; 2]) {
        let (x, y) = (idx % cols, idx / cols);
        for mv in &mut cand[1..3] {
            let limit = |v: i16, at: usize, all: usize| {
                (v as i32).clamp(-128 * (at as i32 + 1), 128 * (all - at) as i32) as i16
            };
            *mv = [limit(mv[0], y, rows), limit(mv[1], x, cols)];
        }
    }
    pub fn modes(&self, r: &mut Reader, mb: &mut Mb, before: &[Mb], size: [usize; 2]) {
        let empty = Mb::default();

        let near = Self::neighbors(before, size[0], &empty);
        mb.reference = if !r.bit(self.choice[1]) {
            1
        } else {
            2 + r.bit(self.choice[2]) as u8
        };
        let (weight, mut cand) = self.candidates(near, mb.reference);
        Self::constrain(&mut cand, before.len(), size);
        let best = if weight[1] >= weight[0] {
            cand[1]
        } else {
            [0; 2]
        };
        let probs: [u8; 4] = std::array::from_fn(|i| MODES[weight[i]][i]);
        mb.mode = r.tree(&[-5, 2, -6, 4, -7, 6, -8, -9], &probs) as u8;
        if mb.mode != 9 {
            mb.mv.fill(match mb.mode {
                5 => [0, 0],
                6 => cand[1],
                7 => cand[2],
                _ => self.delta(r, best),
            });
            return;
        }
        self.split_modes(r, mb, [near[0], near[1]], best);
    }
    fn split_value(&self, r: &mut Reader, a: Mv, l: Mv, best: Mv) -> Mv {
        let c = if a == l {
            if a == [0, 0] { 4 } else { 3 }
        } else if a == [0, 0] {
            2
        } else if l == [0, 0] {
            1
        } else {
            0
        };
        let p = [
            [147, 136, 18],
            [106, 145, 1],
            [179, 121, 1],
            [223, 1, 34],
            [208, 1, 1],
        ][c];
        if !r.bit(p[0]) {
            l
        } else if !r.bit(p[1]) {
            a
        } else if !r.bit(p[2]) {
            [0, 0]
        } else {
            self.delta(r, best)
        }
    }
    fn split_modes(&self, r: &mut Reader, mb: &mut Mb, [top, left]: [&Mb; 2], best: Mv) {
        let (w, h) = if !r.bit(110) {
            (1, 1)
        } else if !r.bit(111) {
            (2, 2)
        } else if !r.bit(150) {
            (4, 2)
        } else {
            (2, 4)
        };
        for j in (0..4).step_by(h) {
            for i in (0..4).step_by(w) {
                let k = j * 4 + i;
                let a = if j == 0 { top.mv[12 + i] } else { mb.mv[k - 4] };
                let l = if i == 0 {
                    left.mv[4 * j + 3]
                } else {
                    mb.mv[k - 1]
                };
                let v = self.split_value(r, a, l, best);
                for t in 0..h {
                    mb.mv[k + 4 * t..k + 4 * t + w].fill(v)
                }
            }
        }
    }
}
/// Filters by eighths of a sample, starting 3 samples before.
pub(super) static SIX: [[i16; 8]; 8] = [
    [0, 0, 0, 128, 0, 0, 0, 0],
    [0, 0, -6, 123, 12, -1, 0, 0],
    [0, 2, -11, 108, 36, -8, 1, 0],
    [0, 0, -9, 93, 50, -6, 0, 0],
    [0, 3, -16, 77, 77, -16, 3, 0],
    [0, 0, -6, 50, 93, -9, 0, 0],
    [0, 1, -8, 36, 108, -11, 2, 0],
    [0, 0, -1, 12, 123, -6, 0, 0],
];
pub(super) static LINEAR: [[i16; 8]; 8] = {
    let mut t = [[0; 8]; 8];
    let mut i = 0;
    while i < 8 {
        t[i][3] = 128 - 16 * i as i16;
        t[i][4] = 16 * i as i16;
        i += 1;
    }
    t
};

pub(super) struct Prediction<'a> {
    pub from: &'a Frame,
    pub size: [usize; 2],
    pub version: u32,
    pub buffers: &'a mut mc::Buffers,
}
impl Prediction<'_> {
    fn extent(&self, plane: usize) -> [usize; 2] {
        if plane == 0 {
            self.size
        } else {
            self.size.map(|v| v / 2)
        }
    }
    fn put(
        &mut self,
        (out, first): (&mut Canvas, usize),
        (plane, source): (usize, &Plane<&[u16]>),
        (at, n): ([usize; 2], usize),
        [dy, dx]: Mv,
    ) {
        let version = self.version;
        let taps = if version == 0 { &SIX } else { &LINEAR };
        let place = Place {
            at,
            size: [n; 2],
            second: false,
            max: 255,
        };
        let filter = |v: i16| (v & 7 != 0).then(|| &taps[v as usize & 7]);
        let stride = out[plane].stride;
        let before = first * if plane == 0 { 16 } else { 8 };
        let to = out[plane].from(at[0], at[1] - before);
        let size = self.extent(plane);
        let mv = [dx as i32 >> 3, dy as i32 >> 3];
        let filters = [filter(dx), filter(dy)];
        mc::put(
            (source, size),
            (to, stride),
            (place, mv, filters),
            self.buffers,
        );
    }
    /// Predict the macroblock at column x and row y. `out` starts at row `first`. The reference
    /// has a size of `size` luma samples.
    pub(super) fn inter(
        &mut self,
        (out, first): (&mut Canvas, usize),
        (x, y): (usize, usize),
        m: &Mb,
    ) {
        let (from, version) = (self.from, self.version);
        // The filters and those of chroma samples need some more lines.
        let lowest = m.mv.iter().fold(i16::MIN, |a, mv| a.max(mv[0])) as isize >> 3;
        let lines = (16 * y as isize + lowest + 32).max(1) as usize;
        from.lines.wait(lines.min(from.planes[0].h));
        let sources = from.planes.each_ref().map(Plane::view);

        let put =
            |plane: usize, at, n, mv| self.put((out, first), (plane, &sources[plane]), (at, n), mv);
        predict((x, y), m, version, put);
    }
}
fn chroma(v: [Mv; 4], version: u32) -> Mv {
    std::array::from_fn(|i| {
        let sum: i32 = v.iter().map(|v| v[i] as i32).sum();
        let v = (sum + sum.signum() * 4) / 8;
        (if version == 3 { v & !7 } else { v }) as i16
    })
}

fn luma(at: [usize; 2], mv: [Mv; 4], put: &mut impl FnMut(usize, [usize; 2], usize, Mv)) {
    if mv == [mv[0]; 4] {
        put(0, at, 8, mv[0]);
    } else {
        for (j, mv) in mv.into_iter().enumerate() {
            put(0, [at[0] + j % 2 * 4, at[1] + j / 2 * 4], 4, mv);
        }
    }
}
fn predict(
    (x, y): (usize, usize),
    m: &Mb,
    version: u32,
    mut put: impl FnMut(usize, [usize; 2], usize, Mv),
) {
    if m.mode != SPLIT {
        put(0, [16 * x, 16 * y], 16, m.mv[0]);
        for plane in 1..3 {
            put(plane, [8 * x, 8 * y], 8, chroma([m.mv[0]; 4], version));
        }
        return;
    }
    for i in 0..4 {
        let (col, row) = (i % 2, i / 2);
        let k = col * 2 + row * 8;
        let mv = [0, 1, 4, 5].map(|j| m.mv[k + j]);
        let at = [16 * x + 8 * col, 16 * y + 8 * row];
        luma(at, mv, &mut put);
        for plane in 1..3 {
            put(
                plane,
                [8 * x + 4 * col, 8 * y + 4 * row],
                4,
                chroma(mv, version),
            );
        }
    }
}

#[test]
fn chroma_rounds_signed_motion_and_masks_version_three() {
    assert_eq!(chroma([[3, -3]; 4], 0), [2, -2]);
    assert_eq!(chroma([[3, -3]; 4], 3), [0, -8]);
    assert_eq!(chroma([[16, -16]; 4], 3), [8, -8]);
}
