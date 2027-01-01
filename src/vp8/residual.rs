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

#[inline(always)]
fn magnitude(r: &mut Reader, p: &[u8; 11]) -> i32 {
    if !r.bit(p[2]) {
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
    }
}
struct Tokens<'a, 'b> {
    r: &'a mut Reader<'b>,
    probs: &'a [u8; 1056],
}
impl Tokens<'_, '_> {
    fn context(probs: &[u8; 1056], kind: usize, i: usize, ctx: usize) -> &[u8; 11] {
        let at = ((kind * 8 + BAND[i]) * 3 + ctx) * 11;
        probs[at..at + 11].try_into().unwrap()
    }
    /// Read the coefficients of a block from position `first`, with the kind of
    /// block and the context in `at`. Returns the position after the last one.
    fn block(
        &mut self,
        (kind, mut ctx): (usize, usize),
        first: usize,
        q: [i32; 2],
        out: &mut [i16; 16],
    ) -> usize {
        let mut zero = false;
        for i in first..16 {
            let p = Self::context(self.probs, kind, i, ctx);
            if !zero && !self.r.bit(p[0]) {
                return if i == first { 0 } else { i };
            }
            zero = !self.r.bit(p[1]);
            if zero {
                ctx = 0;
                continue;
            }
            let n = magnitude(self.r, p);
            ctx = n.min(2) as usize;
            let n = if self.r.flag() { -n } else { n };
            out[ZIG[i]] = (n * q[(i > 0) as usize]) as i16;
        }
        16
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
#[derive(Default)]
pub(super) struct Coeffs {
    values: [[i16; 16]; 24],
    /// 0 for no coefficients, 1 for only the first.
    kind: [u8; 24],
}
impl Coeffs {
    /// Read a macroblock. Returns whether it has any coefficients.
    pub fn read(
        &mut self,
        (r, probs): (&mut Reader, &[u8; 1056]),
        m: &Mb,
        (above, left): (&mut Edge, &mut Edge),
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

        let mut tokens = Tokens { r, probs };
        let dc = !small && self.averages(&mut tokens, (above, left), q);
        self.blocks(&mut tokens, (above, left), q, small) || dc
    }
    fn averages(
        &mut self,
        tokens: &mut Tokens,
        (above, left): (&mut Edge, &mut Edge),
        q: &Steps,
    ) -> bool {
        let mut any = false;
        let ctx = (above.0[8] + left.0[8]) as usize;
        let mut t = [0; 16];
        let n = tokens.block((1, ctx), 0, q.y2, &mut t);
        above.0[8] = (n > 0) as u8;
        left.0[8] = (n > 0) as u8;
        if n > 0 {
            any = true;
            for (i, v) in walsh(&t).into_iter().enumerate() {
                self.values[i][0] = v;
                self.kind[i] = (v != 0) as u8;
            }
        }

        any
    }

    fn edges(i: usize) -> (usize, usize) {
        if i < 16 {
            (i % 4, i / 4)
        } else {
            let base = i / 4 * 2 - 4;
            (base + i % 2, base + i % 4 / 2)
        }
    }
    fn blocks(
        &mut self,
        tokens: &mut Tokens,
        (above, left): (&mut Edge, &mut Edge),
        q: &Steps,
        small: bool,
    ) -> bool {
        let mut any = false;
        let (mut kind, mut first) = if small { (3, 0) } else { (0, 1) };
        for i in 0..24 {
            let (x, y) = Self::edges(i);
            let q = if i < 16 { q.y } else { q.uv };
            if i == 16 {
                (kind, first) = (2, 0);
            }
            let ctx = (above.0[x] + left.0[y]) as usize;
            let n = tokens.block((kind, ctx), first, q, &mut self.values[i]);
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

#[test]
fn skipped_small_blocks_keep_the_luma_dc_context() {
    let mut above = Edge([1; 9]);
    let mut left = Edge([1; 9]);
    let mut c = Coeffs::default();
    let mut r = Reader::new(&[]);
    let steps = Steps::new(0, [0; 5]);
    for mode in [B_PRED, DC_PRED] {
        let mb = Mb {
            skip: true,
            mode,
            ..Mb::default()
        };
        assert!(!c.read((&mut r, &[128; 1056]), &mb, (&mut above, &mut left), &steps));
        assert_eq!(above.0[..8], [0; 8]);
        assert_eq!(above.0[8], u8::from(mode == B_PRED));
        assert_eq!(left.0, above.0);
    }
}
