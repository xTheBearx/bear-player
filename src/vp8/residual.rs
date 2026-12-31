//! Coefficients (RFC 6386 section 13) and transforms (section 14).
use super::*;
use crate::simd::vectorized;

const EXTRA: [&[u8]; 6] = [
    &[159],
    &[165, 145],
    &[173, 148, 140],
    &[176, 155, 140, 135],
    &[180, 157, 141, 134, 130],
    &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129],
];
const ZIG: [usize; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];
const BAND: [usize; 16] = [0, 1, 2, 3, 6, 4, 5, 6, 6, 6, 6, 6, 6, 6, 6, 7];
/// Read the coefficients of a block from position `first`, with the kind of
/// block and the context in `at`. Returns the position after the last one.
fn block(
    r: &mut Reader,
    probs: &[u8; 1056],
    (kind, mut ctx): (usize, usize),
    first: usize,
    q: [i32; 2],
    out: &mut [i16; 16],
) -> usize {
    let at = |i: usize, ctx: usize| -> &[u8; 11] {
        let at = ((kind * 8 + BAND[i]) * 3 + ctx) * 11;
        probs[at..at + 11].try_into().unwrap()
    };
    let mut i = first;
    let mut p = at(i, ctx);
    if !r.bit(p[0]) {
        return 0;
    }
    loop {
        if !r.bit(p[1]) {
            i += 1;
            if i == 16 {
                return 16;
            }
            p = at(i, 0);
            continue;
        }
        let n = if !r.bit(p[2]) {
            1
        } else if !r.bit(p[3]) {
            if !r.bit(p[4]) {
                2
            } else {
                3 + r.bit(p[5]) as i32
            }
        } else {
            let k = if !r.bit(p[6]) {
                r.bit(p[7]) as usize
            } else {
                let big = r.bit(p[8]) as usize;
                2 + 2 * big + r.bit(p[9 + big]) as usize
            };
            let extra = EXTRA[k].iter().fold(0, |v, &p| 2 * v + r.bit(p) as i32);
            [5, 7, 11, 19, 35, 67][k] + extra
        };
        ctx = n.min(2) as usize;
        let n = if r.flag() { -n } else { n };
        out[ZIG[i]] = (n * q[(i > 0) as usize]) as i16;
        i += 1;
        if i == 16 {
            return 16;
        }
        p = at(i, ctx);
        if !r.bit(p[0]) {
            return i;
        }
    }
}
/// Inverse Walsh-Hadamard transform of the averages of 16 blocks.
fn walsh(t: &[i16; 16]) -> [i16; 16] {
    let step = |a: i32, b: i32, c: i32, d: i32| {
        let [u, v, w, x] = [a + d, b + c, a - d, b - c];
        [u + v, w + x, u - v, w - x]
    };
    let mut m = [0; 16];
    for i in 0..4 {
        let [a, b, c, d] = [0, 4, 8, 12].map(|k| t[i + k] as i32);
        for (k, v) in step(a, b, c, d).into_iter().enumerate() {
            m[i + 4 * k] = v;
        }
    }
    let mut out = [0; 16];
    for (o, m) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(m.as_chunks::<4>().0.iter())
    {
        for (o, v) in o.iter_mut().zip(step(m[0], m[1], m[2], m[3])) {
            *o = ((v + 3) >> 3) as i16;
        }
    }
    out
}
#[inline(always)]
fn transpose(t: [[i32; 4]; 4]) -> [[i32; 4]; 4] {
    std::array::from_fn(|i| std::array::from_fn(|j| t[j][i]))
}
vectorized! {
    /// Inverse cosine transform, added to the prediction.
    fn cosine(t: &[i16; 16], out: &mut [u16], stride: usize) {
        let step = |t: [[i32; 4]; 4]| {
            let mut o = [[0; 4]; 4];
            for i in 0..4 {
                let [a, b, c, d] = [t[0][i], t[1][i], t[2][i], t[3][i]];
                let sin = |n: i32| (n * 35468) >> 16;
                let cos = |n: i32| n + ((n * 20091) >> 16);
                let [u, v, w, x] = [a + c, cos(b) + sin(d), a - c, sin(b) - cos(d)];
                o[0][i] = u + v;
                o[1][i] = w + x;
                o[2][i] = w - x;
                o[3][i] = u - v;
            }
            o
        };
        let t = std::array::from_fn(|i| std::array::from_fn(|j| t[4 * i + j] as i32));
        // Intermediate values have 16 bits.
        let t = step(t).map(|v| v.map(|v| v as i16 as i32));
        let t = transpose(step(transpose(t)));
        for (line, t) in out.chunks_mut(stride).zip(t) {
            for (o, v) in line[..4].iter_mut().zip(t) {
                *o = (*o as i32 + ((v + 4) >> 3)).clamp(0, 255) as u16;
            }
        }
    }
}
/// Whether blocks next to the current one had coefficients.
#[derive(Default, Clone)]
pub(super) struct Edge([u8; 9]);

/// Quantizer steps of the first and the other coefficients.
#[derive(Clone, Copy)]
pub(super) struct Steps {
    y: [i32; 2],
    y2: [i32; 2],
    uv: [i32; 2],
}
impl Steps {
    pub fn new(q: i32, delta: [i32; 5]) -> Self {
        let at = |n: i32| (q + n).clamp(0, 127) as usize;
        Self {
            y: [DC[at(delta[0])], AC[at(0)]],
            y2: [2 * DC[at(delta[1])], (AC[at(delta[2])] * 155 / 100).max(8)],
            uv: [DC[at(delta[3])].min(132), AC[at(delta[4])]],
        }
    }
}
/// Coefficients of the 24 blocks of a macroblock.
pub(super) struct Coeffs {
    values: [[i16; 16]; 24],
    /// 0 for no coefficients, 1 for only the first.
    kind: [u8; 24],
}
impl Default for Coeffs {
    fn default() -> Self {
        Self {
            values: [[0; 16]; 24],
            kind: [0; 24],
        }
    }
}
impl Coeffs {
    /// Read a macroblock. Returns whether it has any coefficients.
    pub fn read(
        &mut self,
        r: &mut Reader,
        probs: &[u8; 1056],
        m: &Mb,
        above: &mut Edge,
        left: &mut Edge,
        q: &Steps,
    ) -> bool {
        self.kind = [0; 24];
        let small = m.small();
        if m.skip {
            above.0[..8].fill(0);
            left.0[..8].fill(0);
            if !small {
                above.0[8] = 0;
                left.0[8] = 0;
            }
            return false;
        }
        let mut any = false;
        let (mut kind, mut first) = (3, 0);
        if !small {
            (kind, first) = (0, 1);
            let ctx = (above.0[8] + left.0[8]) as usize;
            let mut t = [0; 16];
            let n = block(r, probs, (1, ctx), 0, q.y2, &mut t);
            above.0[8] = (n > 0) as u8;
            left.0[8] = (n > 0) as u8;
            if n > 0 {
                any = true;
                for (i, v) in walsh(&t).into_iter().enumerate() {
                    self.values[i][0] = v;
                    self.kind[i] = (v != 0) as u8;
                }
            }
        }
        for i in 0..24 {
            let (x, y) = if i < 16 {
                (i % 4, i / 4)
            } else {
                let base = i / 4 * 2 - 4;
                (base + i % 2, base + i % 4 / 2)
            };
            let q = if i < 16 { q.y } else { q.uv };
            if i == 16 {
                (kind, first) = (2, 0);
            }
            let ctx = (above.0[x] + left.0[y]) as usize;
            let n = block(r, probs, (kind, ctx), first, q, &mut self.values[i]);
            above.0[x] = (n > 0) as u8;
            left.0[y] = (n > 0) as u8;
            if n > 0 {
                any = true;
                self.kind[i] = if n > 1 { 2 } else { 1 };
            }
        }
        any
    }
    /// Add a block to its prediction and clear it.
    pub fn add(&mut self, i: usize, out: &mut [u16], stride: usize) {
        match self.kind[i] {
            0 => return,
            1 => {
                let v = (self.values[i][0] as i32 + 4) >> 3;
                for line in out.chunks_mut(stride).take(4) {
                    for o in &mut line[..4] {
                        *o = (*o as i32 + v).clamp(0, 255) as u16;
                    }
                }
            }
            _ => cosine(&self.values[i], out, stride),
        }
        self.values[i] = [0; 16];
    }
}
