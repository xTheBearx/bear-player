// Deblocking filter, ITU-T H.264 section 8.7. It runs once all slices of a
// picture are present, or behind the slices when a job decodes them all.
use super::{
    frame::*,
    header::Header,
    params::Sps,
    sample::{Mid, Sample},
    slice::Grid,
    tables::chroma_qp,
};
use crate::pool::Writer;
use std::ops::Range;
// H.264 tables 8-16 and 8-17.
const ALPHA: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20,
    22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226,
    255, 255,
];
const BETA: [i32; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
const TC0: [[i32; 4]; 52] = [
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 0],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 0, 1],
    [-1, 0, 1, 1],
    [-1, 0, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 1],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 1, 2],
    [-1, 1, 2, 3],
    [-1, 1, 2, 3],
    [-1, 2, 2, 3],
    [-1, 2, 2, 4],
    [-1, 2, 3, 4],
    [-1, 2, 3, 4],
    [-1, 3, 3, 5],
    [-1, 3, 4, 6],
    [-1, 3, 4, 6],
    [-1, 4, 5, 7],
    [-1, 4, 5, 8],
    [-1, 4, 6, 9],
    [-1, 5, 7, 10],
    [-1, 6, 8, 11],
    [-1, 6, 8, 13],
    [-1, 7, 10, 14],
    [-1, 8, 11, 16],
    [-1, 9, 12, 18],
    [-1, 10, 13, 20],
    [-1, 11, 15, 23],
    [-1, 13, 17, 25],
];

type Strengths = [u8; 4];

/// Limits of one edge: alpha, beta, the clipping bound of every strength and
/// the largest sample.
type Limits = (i32, i32, [i32; 4], i32);

/// Filter all `N` lines of an edge side by side. The results equal `line`.
#[inline(always)]
fn lanes_any<P: Sample, const N: usize, const CHROMA: bool>(
    p: &mut [P],
    (at, across, along): (usize, usize, usize),
    bs: Strengths,
    (alpha, beta, bounds, max): Limits,
) {
    let chroma = CHROMA;
    let v = P::Mid::of;
    let zero = v(0);
    let taps = if chroma { 2..6 } else { 0..8 };
    // Samples p3 to q3, one array for each distance from the edge.
    let mut t = [[zero; N]; 8];
    // Chroma may have fewer lines than four in front of an edge.
    let line = |j: usize| at + j * across - 4 * across;
    if across == 1 {
        for i in 0..N {
            let row: &[P; 8] = p[line(0) + i * along..][..8].try_into().unwrap();
            for j in taps.clone() {
                t[j][i] = row[j].mid()
            }
        }
    } else {
        for j in taps.clone() {
            let row: &[P; N] = p[line(j)..][..N].try_into().unwrap();
            for (t, s) in t[j].iter_mut().zip(row) {
                *t = s.mid()
            }
        }
    }
    let s: [u8; N] = std::array::from_fn(|i| bs[i * 4 / N]);
    let base: [P::Mid; N] = std::array::from_fn(|i| v(bounds[bs[i * 4 / N] as usize & 3]));
    let gap = |a: P::Mid, b: P::Mid| (a - b).max(b - a);
    let bound = |x: P::Mid, l: P::Mid| x.max(zero - l).min(l);
    let (al, be, small) = (v(alpha), v(beta), v((alpha >> 2) + 2));
    let mut on = [false; N];
    let mut any = false;
    for i in 0..N {
        let (p1, p0, q0, q1) = (t[2][i], t[3][i], t[4][i], t[5][i]);
        on[i] = (s[i] != 0) & (gap(p0, q0) < al) & (gap(p1, p0) < be) & (gap(q1, q0) < be);
        any |= on[i]
    }
    if !any {
        return;
    }
    let mut o = t;
    let (two, three, four) = (v(2), v(3), v(4));
    let top = v(max);
    for i in 0..N {
        let pick = |c: bool, a: P::Mid, b: P::Mid| if c { a } else { b };
        let [p3, p2, p1, p0, q0, q1, q2, q3] = std::array::from_fn(|j| t[j][i]);
        let strong = s[i] == 4;
        let ap = !chroma & (gap(p2, p0) < be);
        let aq = !chroma & (gap(q2, q0) < be);
        // Strengths one to three.
        let c = base[i];
        let tc = c + pick(chroma | ap, v(1), zero) + pick(aq, v(1), zero);
        let d = bound(((q0 - p0) * four + p1 - q1 + four) >> 3, tc);
        let mid = (p0 + q0 + v(1)) >> 1;
        let weak = [
            p2,
            pick(ap, p1 + bound((p2 + mid - two * p1) >> 1, c), p1),
            (p0 + d).max(zero).min(top),
            (q0 - d).max(zero).min(top),
            pick(aq, q1 + bound((q2 + mid - two * q1) >> 1, c), q1),
            q2,
        ];
        // Strength four.
        let close = gap(p0, q0) < small;
        let (ap, aq) = (ap & close, aq & close);
        let hard = [
            pick(ap, (two * p3 + three * p2 + p1 + p0 + q0 + four) >> 3, p2),
            pick(ap, (p2 + p1 + p0 + q0 + two) >> 2, p1),
            pick(
                ap,
                (p2 + two * (p1 + p0 + q0) + q1 + four) >> 3,
                (two * p1 + p0 + q1 + two) >> 2,
            ),
            pick(
                aq,
                (q2 + two * (q1 + q0 + p0) + p1 + four) >> 3,
                (two * q1 + q0 + p1 + two) >> 2,
            ),
            pick(aq, (q2 + q1 + q0 + p0 + two) >> 2, q1),
            pick(aq, (two * q3 + three * q2 + q1 + q0 + p0 + four) >> 3, q2),
        ];
        for j in if chroma { 2..4 } else { 0..6 } {
            o[j + 1][i] = pick(on[i], pick(strong, hard[j], weak[j]), t[j + 1][i])
        }
    }
    if across == 1 {
        for i in 0..N {
            if on[i] {
                let row: &mut [P; 8] = (&mut p[line(0) + i * along..][..8]).try_into().unwrap();
                for j in if chroma { 3..5 } else { 1..7 } {
                    row[j] = P::clip_mid(o[j][i], max)
                }
            }
        }
    } else {
        for j in if chroma { 3..5 } else { 1..7 } {
            let row: &mut [P; N] = (&mut p[line(j)..][..N]).try_into().unwrap();
            for (t, s) in o[j].iter().zip(row) {
                *s = P::clip_mid(*t, max)
            }
        }
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn lanes_wide<P: Sample, const N: usize, const CHROMA: bool>(
    p: &mut [P],
    place: (usize, usize, usize),
    bs: Strengths,
    limits: Limits,
) {
    lanes_any::<P, N, CHROMA>(p, place, bs, limits)
}
fn lanes<P: Sample, const N: usize, const CHROMA: bool>(
    p: &mut [P],
    place: (usize, usize, usize),
    bs: Strengths,
    limits: Limits,
) {
    #[cfg(target_arch = "x86_64")]
    if super::inter::wide() {
        // SAFETY: the processor supports AVX2.
        return unsafe { lanes_wide::<P, N, CHROMA>(p, place, bs, limits) };
    }
    lanes_any::<P, N, CHROMA>(p, place, bs, limits)
}

/// Filter the lines across one edge. `across` steps over the edge, `along`
/// follows it. Every strength covers `run` lines.
#[allow(clippy::too_many_arguments)]
fn edge<P: Sample>(
    p: &mut [P],
    at: usize,
    across: usize,
    along: usize,
    run: usize,
    bs: Strengths,
    (a, b): (i32, i32),
    chroma: bool,
    depth: usize,
) {
    let (a, b) = (a.clamp(0, 51) as usize, b.clamp(0, 51) as usize);
    let up = depth as u32 - 8;
    let (alpha, beta) = (ALPHA[a] << up, BETA[b] << up);
    if alpha == 0 || beta == 0 {
        return;
    }
    let limits = (alpha, beta, TC0[a].map(|v| v << up), (1 << depth) - 1);
    let place = (at, across, along);
    match (run, chroma) {
        _ if bs[1..] == [0; 3] => line(p, place, run, bs, chroma, limits),
        (4, false) => lanes::<P, 16, false>(p, place, bs, limits),
        (4, true) => lanes::<P, 16, true>(p, place, bs, limits),
        (2, true) => lanes::<P, 8, true>(p, place, bs, limits),
        _ => line(p, place, run, bs, chroma, limits),
    }
}
/// Filter line by line, for short edges.
fn line<P: Sample>(
    p: &mut [P],
    (at, across, along): (usize, usize, usize),
    run: usize,
    bs: Strengths,
    chroma: bool,
    (alpha, beta, bounds, max): Limits,
) {
    for (k, &s) in bs.iter().enumerate() {
        if s == 0 {
            continue;
        }
        let base = bounds[s as usize & 3];
        for i in 0..run {
            let q = at + (k * run + i) * along;
            let g = |i: usize| p[q + i * across - 4 * across].int();
            let (p1, p0, q0, q1) = (g(2), g(3), g(4), g(5));
            if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
                continue;
            }
            if chroma {
                let (x, y) = if s == 4 {
                    ((2 * p1 + p0 + q1 + 2) >> 2, (2 * q1 + q0 + p1 + 2) >> 2)
                } else {
                    let tc = base + 1;
                    let d = (((q0 - p0) * 4 + p1 - q1 + 4) >> 3).clamp(-tc, tc);
                    (p0 + d, q0 - d)
                };
                p[q - across] = P::clip(x, max);
                p[q] = P::clip(y, max);
                continue;
            }
            let (p2, q2) = (g(1), g(6));
            let (ap, aq) = ((p2 - p0).abs() < beta, (q2 - q0).abs() < beta);
            if s == 4 {
                let small = (p0 - q0).abs() < (alpha >> 2) + 2;
                if ap && small {
                    let p3 = g(0);
                    p[q - across] = P::clip((p2 + 2 * (p1 + p0 + q0) + q1 + 4) >> 3, max);
                    p[q - 2 * across] = P::clip((p2 + p1 + p0 + q0 + 2) >> 2, max);
                    p[q - 3 * across] = P::clip((2 * p3 + 3 * p2 + p1 + p0 + q0 + 4) >> 3, max)
                } else {
                    p[q - across] = P::clip((2 * p1 + p0 + q1 + 2) >> 2, max)
                }
                if aq && small {
                    let q3 = p[q + 3 * across].int();
                    p[q] = P::clip((q2 + 2 * (q1 + q0 + p0) + p1 + 4) >> 3, max);
                    p[q + across] = P::clip((q2 + q1 + q0 + p0 + 2) >> 2, max);
                    p[q + 2 * across] = P::clip((2 * q3 + 3 * q2 + q1 + q0 + p0 + 4) >> 3, max)
                } else {
                    p[q] = P::clip((2 * q1 + q0 + p1 + 2) >> 2, max)
                }
                continue;
            }
            let tc = base + ap as i32 + aq as i32;
            let d = (((q0 - p0) * 4 + p1 - q1 + 4) >> 3).clamp(-tc, tc);
            let mid = (p0 + q0 + 1) >> 1;
            if ap {
                let v = ((p2 + mid - 2 * p1) >> 1).clamp(-base, base);
                p[q - 2 * across] = P::clip(p1 + v, max)
            }
            if aq {
                let v = ((q2 + mid - 2 * q1) >> 1).clamp(-base, base);
                p[q + across] = P::clip(q1 + v, max)
            }
            p[q - across] = P::clip(p0 + d, max);
            p[q] = P::clip(q0 - d, max)
        }
    }
}

/// The picture being filtered.
pub struct Filter<'a, P: Sample> {
    pub planes: &'a mut [Writer<P>; 3],
    pub motion: &'a Motion,
    pub grid: &'a Grid,
    pub cols: usize,
    pub rows: usize,
    /// Fields of the picture: 1 top, 2 bottom, 3 frame.
    pub side: u8,
    pub mbaff: bool,
    /// Chroma format, or zero when only `luma` is filtered.
    pub format: usize,
    pub luma: usize,
    pub depth: [usize; 2],
}
/// Motion of one 4x4 block with picture codes instead of list positions.
type Cell = ([u32; 2], [Vector; 2]);

impl<P: Sample> Filter<'_, P> {
    /// Rows of macroblocks that are filtered together.
    fn unit(&self) -> usize {
        if self.side == 3 && !self.mbaff { 1 } else { 2 }
    }
    pub fn run(&mut self) {
        self.units(0..self.rows / self.unit())
    }
    /// Filter some rows, rows of pairs, or rows of one field.
    fn units(&mut self, units: Range<usize>) {
        for u in units {
            for x in 0..self.cols {
                if self.mbaff {
                    self.macroblock(x, u * 2);
                    self.macroblock(x, u * 2 + 1)
                } else if self.side == 3 {
                    self.macroblock(x, u)
                } else {
                    self.macroblock(x, u * 2 + (self.side == 2) as usize)
                }
            }
        }
    }
    fn motion(&self, mb: usize, x: usize, y: usize) -> Cell {
        let m = self.motion;
        let kind = m.kind[mb];
        let lists = &m.lists[m.slice[mb] as usize - 1];
        let b = y / 2 * 2 + x / 2;
        let mut out = ([u32::MAX; 2], [[0; 2]; 2]);
        for l in 0..2 {
            let r = m.refs[l][mb][b];
            if r >= 0 {
                out.0[l] = if self.mbaff && kind & FIELD != 0 {
                    lists[l][r as usize / 2] & !3 | 1 << (r & 1)
                } else {
                    lists[l][r as usize]
                };
                out.1[l] = m.vectors[l][mb][y * 4 + x]
            }
        }
        out
    }
    fn differs(a: &Cell, b: &Cell, limit: i16) -> bool {
        let near = |a: Vector, b: Vector| {
            (a[0] as i32 - b[0] as i32).abs() < 4
                && (a[1] as i32 - b[1] as i32).abs() < limit as i32
        };
        let straight = || near(a.1[0], b.1[0]) && near(a.1[1], b.1[1]);
        let crossed = || near(a.1[0], b.1[1]) && near(a.1[1], b.1[0]);
        if a.0 == b.0 {
            !(straight() || a.0[0] == a.0[1] && crossed())
        } else if a.0[0] == b.0[1] && a.0[1] == b.0[0] {
            !crossed()
        } else {
            true
        }
    }
    /// Filtered with the largest strengths. Concealed macroblocks are too.
    fn solid(&self, mb: usize) -> bool {
        let m = self.motion;
        m.slice[mb] == 0
            || m.kind[mb] & INTRA != 0
            || self.grid.rules[m.slice[mb] as usize - 1].strong
    }
    fn coded(&self, mb: usize, x: usize, y: usize) -> bool {
        self.grid.coded[mb] >> (y * 4 + x) & 1 != 0
    }
    fn macroblock(&mut self, x: usize, y: usize) {
        let w = self.cols;
        let at = y * w + x;
        let m = self.motion;
        if m.slice[at] == 0 {
            return;
        }
        let rule = self.grid.rules[m.slice[at] as usize - 1];
        if rule.mode == 1 {
            return;
        }
        let kind = m.kind[at];
        let field = kind & FIELD != 0;
        let near = |i: usize| m.slice[i] != 0 && (rule.mode == 0 || m.slice[i] == m.slice[at]);
        let limit = if field { 2 } else { 4 };
        let large = kind & LARGE != 0;
        let intra = self.solid(at);
        // Skipped and similar macroblocks have no edges inside.
        let plain = !intra && kind & (SPLIT | FINE) == 0 && self.grid.coded[at] == 0;
        // Left edge.
        if x > 0 {
            if self.mbaff && {
                let pair = (y & !1) * w + x - 1;
                near(pair) && (m.kind[pair] & FIELD != 0) != field
            } {
                self.mixed_left(x, y, rule)
            } else if near(at - 1) {
                let p = at - 1;
                let bs = if intra || self.solid(p) {
                    [4; 4]
                } else {
                    self.outside(at, p, true, limit)
                };
                self.vertical(x, y, 0, bs, p, rule)
            }
        }
        for e in 1..4 {
            if plain || large && e % 2 == 1 {
                continue;
            }
            let bs = self.inside(at, e, true, intra, limit);
            self.vertical(x, y, e, bs, at, rule)
        }
        // Top edge.
        let up = if self.side != 3 || field { 2 * w } else { w };
        if self.mbaff {
            let pair = (y & !1) * w + x;
            if !field && y % 2 == 1 {
                self.top(x, y, at - w, rule, limit)
            } else if pair >= 2 * w && near(pair - 2 * w) {
                let above = pair - 2 * w;
                if m.kind[above] & FIELD != 0 && !field {
                    // The lines of both fields are filtered separately.
                    for k in 0..2 {
                        let p = above + k * w;
                        let bs = std::array::from_fn(|i| {
                            if intra || self.solid(p) {
                                3
                            } else {
                                1 + (self.coded(at, i, 0) || self.coded(p, i, 3)) as u8
                            }
                        });
                        self.horizontal((x, y), 0, bs, p, rule, Some(k))
                    }
                } else {
                    let p = if field && y % 2 == 0 && m.kind[above] & FIELD != 0 {
                        above
                    } else {
                        above + w
                    };
                    self.top(x, y, p, rule, limit)
                }
            }
        } else if at >= up && near(at - up) {
            self.top(x, y, at - up, rule, limit)
        }
        for e in 1..if plain { 1 } else { 4 } {
            if large && e % 2 == 1 {
                // 4:2:2 chroma still has transform edges here.
                if self.format != 2 {
                    continue;
                }
            }
            let bs = self.inside(at, e, false, intra, limit);
            self.horizontal((x, y), e, bs, at, rule, None)
        }
    }
    fn top(&mut self, x: usize, y: usize, p: usize, rule: super::slice::Rule, limit: i16) {
        let m = self.motion;
        let at = y * self.cols + x;
        let field = |i: usize| m.kind[i] & FIELD != 0;
        let mixed = field(at) != field(p);
        let bs = if self.solid(at) || self.solid(p) {
            [if field(at) || field(p) { 3 } else { 4 }; 4]
        } else if mixed {
            std::array::from_fn(|k| 1 + (self.coded(at, k, 0) || self.coded(p, k, 3)) as u8)
        } else {
            self.outside(at, p, false, limit)
        };
        self.horizontal((x, y), 0, bs, p, rule, None)
    }
    fn strength(
        &self,
        (a, ax, ay): (usize, usize, usize),
        (b, bx, by): (usize, usize, usize),
        limit: i16,
    ) -> u8 {
        if self.coded(a, ax, ay) || self.coded(b, bx, by) {
            2
        } else {
            Self::differs(&self.motion(a, ax, ay), &self.motion(b, bx, by), limit) as u8
        }
    }
    /// Strengths of an edge to a macroblock at the left or above.
    fn outside(&self, at: usize, p: usize, vertical: bool, limit: i16) -> Strengths {
        let kinds = self.motion.kind[at] | self.motion.kind[p];
        // Blocks with the same motion share one comparison.
        let step = match kinds & (SPLIT | FINE) {
            0 => 4,
            SPLIT => 2,
            _ => 1,
        };
        let mut moved = false;
        std::array::from_fn(|k| {
            let (a, b) = if vertical {
                ((at, 0, k), (p, 3, k))
            } else {
                ((at, k, 0), (p, k, 3))
            };
            if k % step == 0 {
                moved = Self::differs(
                    &self.motion(a.0, a.1, a.2),
                    &self.motion(b.0, b.1, b.2),
                    limit,
                )
            }
            if self.coded(a.0, a.1, a.2) || self.coded(b.0, b.1, b.2) {
                2
            } else {
                moved as u8
            }
        })
    }
    /// Strengths of an edge inside a macroblock.
    fn inside(&self, at: usize, e: usize, vertical: bool, intra: bool, limit: i16) -> Strengths {
        if intra {
            return [3; 4];
        }
        let kind = self.motion.kind[at];
        let moves = if e == 2 {
            kind & SPLIT != 0
        } else {
            kind & FINE != 0
        };
        std::array::from_fn(|k| {
            let (a, b) = if vertical {
                ((at, e, k), (at, e - 1, k))
            } else {
                ((at, k, e), (at, k, e - 1))
            };
            if moves {
                self.strength(a, b, limit)
            } else {
                2 * (self.coded(a.0, a.1, a.2) || self.coded(b.0, b.1, b.2)) as u8
            }
        })
    }
    /// First sample and line distance of a macroblock, as `Slice::place`.
    fn place(&self, x: usize, y: usize, w: usize, h: usize) -> (usize, usize) {
        let stride = self.cols * w;
        if self.motion.kind[y * self.cols + x] & FIELD != 0 {
            ((y & !1) * h * stride + y % 2 * stride + x * w, stride * 2)
        } else {
            (y * h * stride + x * w, stride)
        }
    }
    /// Averaged quantizers of luma, Cb and Cr without the depth offset.
    fn quantizers(&self, a: usize, b: usize, rule: super::slice::Rule) -> [i32; 3] {
        let q = [a, b].map(|i| self.grid.qp[i] as i32);
        let bias = self.depth.map(|d| 6 * (d as i32 - 8));
        std::array::from_fn(|p| {
            if p == 0 {
                return ((q[0] + q[1] + 1) >> 1) - bias[0];
            }
            let v = q.map(|q| chroma_qp(q, rule.chroma[p - 1], bias[0], bias[1]));
            ((v[0] + v[1] + 1) >> 1) - bias[1]
        })
    }
    fn vertical(
        &mut self,
        x: usize,
        y: usize,
        e: usize,
        bs: Strengths,
        other: usize,
        rule: super::slice::Rule,
    ) {
        if bs == [0; 4] {
            return;
        }
        let q = self.quantizers(y * self.cols + x, other, rule);
        let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
        let (base, step) = self.place(x, y, 16, 16);
        let (plane, start) = self.planes[self.luma].tail();
        edge(
            plane,
            base + e * 4 - start,
            1,
            step,
            4,
            bs,
            levels(0),
            false,
            self.depth[0],
        );
        for p in 1..if self.format == 0 { 1 } else { 3 } {
            if self.format == 3 {
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    base + e * 4 - start,
                    1,
                    step,
                    4,
                    bs,
                    levels(p),
                    false,
                    self.depth[1],
                );
            } else if e % 2 == 0 {
                let h = 8 * self.format;
                let (base, step) = self.place(x, y, 8, h);
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    base + e * 2 - start,
                    1,
                    step,
                    h / 4,
                    bs,
                    levels(p),
                    true,
                    self.depth[1],
                );
            }
        }
    }
    /// `lines` selects one field of the lines around a frame macroblock.
    fn horizontal(
        &mut self,
        (x, y): (usize, usize),
        e: usize,
        bs: Strengths,
        other: usize,
        rule: super::slice::Rule,
        lines: Option<usize>,
    ) {
        if bs == [0; 4] {
            return;
        }
        let at = y * self.cols + x;
        let large = self.motion.kind[at] & LARGE != 0;
        let q = self.quantizers(at, other, rule);
        let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
        let shift = |(base, step): (usize, usize)| match lines {
            Some(k) => (base + k * step, step * 2),
            None => (base, step),
        };
        let (base, step) = shift(self.place(x, y, 16, 16));
        if !(large && e % 2 == 1) {
            for p in 0..if self.format == 3 { 3 } else { 1 } {
                let (plane, start) = self.planes[self.luma + p].tail();
                let depth = self.depth[(p > 0) as usize];
                edge(
                    plane,
                    base + e * 4 * step - start,
                    step,
                    1,
                    4,
                    bs,
                    levels(p),
                    false,
                    depth,
                )
            }
        }
        if matches!(self.format, 1 | 2) && (self.format == 2 || e % 2 == 0) {
            let h = 8 * self.format;
            let (base, step) = shift(self.place(x, y, 8, h));
            let line = if self.format == 2 { e * 4 } else { e * 2 };
            for p in 1..3 {
                let (plane, start) = self.planes[p].tail();
                edge(
                    plane,
                    base + line * step - start,
                    step,
                    1,
                    2,
                    bs,
                    levels(p),
                    true,
                    self.depth[1],
                )
            }
        }
    }
    /// Left edge between a field and a frame macroblock pair. Every strength
    /// covers two lines of the current macroblock.
    fn mixed_left(&mut self, x: usize, y: usize, rule: super::slice::Rule) {
        let w = self.cols;
        let at = y * w + x;
        let pair = (y & !1) * w + x - 1;
        let field = self.motion.kind[at] & FIELD != 0;
        for i in 0..8 {
            // Lines 2i and 2i + 1 of a frame macroblock meet both fields, so
            // strengths alternate. Lines of a field macroblock meet the
            // upper, then the lower frame macroblock.
            let (p, row, lines) = if field {
                (pair + i / 4 * w, i % 4, [i * 2, i * 2 + 1])
            } else {
                let second = i % 2;
                let line = i / 2 * 4;
                (
                    pair + second * w,
                    (line + y % 2 * 16) / 8,
                    [line + second, line + second + 2],
                )
            };
            let own = lines[0] / 4;
            let s = if self.solid(at) || self.solid(p) {
                4
            } else if self.coded(at, 0, own) || self.coded(p, 3, row) {
                2
            } else {
                1
            };
            let q = self.quantizers(at, p, rule);
            let levels = |p: usize| (q[p] + rule.offsets[0], q[p] + rule.offsets[1]);
            let bs = [s, 0, 0, 0];
            let (base, step) = self.place(x, y, 16, 16);
            let gap = lines[1] - lines[0];
            for k in 0..if self.format == 3 { 3 } else { 1 } {
                let (plane, start) = self.planes[self.luma + k].tail();
                let depth = self.depth[(k > 0) as usize];
                let from = base + lines[0] * step - start;
                edge(plane, from, 1, gap * step, 2, bs, levels(k), false, depth)
            }
            if self.format == 1 || self.format == 2 {
                let h = 8 * self.format;
                let (base, step) = self.place(x, y, 8, h);
                for k in 1..3 {
                    let (plane, start) = self.planes[k].tail();
                    let depth = self.depth[1];
                    let (from, gap, run) = if self.format == 2 {
                        (lines[0], gap, 2)
                    } else if field {
                        (i, 1, 1)
                    } else {
                        (i / 2 * 2 + i % 2, 1, 1)
                    };
                    edge(
                        plane,
                        base + from * step - start,
                        1,
                        gap * step,
                        run,
                        bs,
                        levels(k),
                        true,
                        depth,
                    )
                }
            }
        }
    }
}

/// Filters a picture behind the macroblocks that are being decoded, and
/// publishes what is finished. Prediction needs the unfiltered row above.
#[derive(Default)]
pub struct Trail {
    /// Macroblocks that each unit still misses.
    left: Vec<usize>,
    /// Rows in a unit.
    unit: usize,
    /// Units with all their macroblocks, and filtered ones.
    ready: usize,
    done: usize,
    /// Nothing follows after this field or frame.
    last: bool,
}
impl Trail {
    pub fn start(&mut self, sps: &Sps, h: &Header, last: bool) {
        let mbaff = sps.mbaff && !h.field();
        self.unit = if h.field() || mbaff { 2 } else { 1 };
        self.left.clear();
        self.left
            .resize(sps.rows / self.unit, sps.cols << mbaff as usize);
        (self.ready, self.done, self.last) = (0, 0, last)
    }
    /// Count a macroblock in a row. Returns whether a unit became ready.
    pub fn step(&mut self, row: usize) -> bool {
        let unit = row / self.unit;
        self.left[unit] -= 1;
        self.left[unit] == 0 && unit == self.ready
    }
    pub fn complete(&self) -> bool {
        self.done == self.left.len()
    }
    /// Publish the motion of all ready units.
    pub fn publish(&mut self, motion: &mut Motion, cols: usize, pic: &Picture) {
        while self.left.get(self.ready) == Some(&0) {
            self.ready += 1
        }
        if self.last {
            let rows = self.ready * self.unit;
            motion.open(rows * cols);
            pic.rows.set(rows)
        }
    }
    /// Filter what no prediction needs any more, and publish it.
    pub fn advance<P: Sample>(&mut self, mut f: Filter<P>, pic: &Picture) {
        let whole = self.ready == self.left.len();
        let to = if whole { self.ready } else { self.ready - 1 };
        f.units(self.done..to);
        self.done = to;
        if !self.last {
            return;
        }
        // The next unit changes three lines above it, in each field.
        let lines = if whole {
            f.rows * 16
        } else {
            (to * self.unit * 16).saturating_sub(4 * self.unit)
        };
        for p in f.planes.iter_mut() {
            p.open(p.all().len() / (f.rows * 16) * lines)
        }
        pic.lines.set(lines)
    }
}

#[test]
fn lanes_equal_lines() {
    // Random edges of every strength in both directions and sample types.
    fn check<P: Sample + PartialEq + std::fmt::Debug>(depth: usize, seed: &mut u32) {
        let mut next = || {
            *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *seed >> 8
        };
        let max = (1 << depth) - 1;
        for round in 0..3000 {
            let (level, spread) = (next() as i32 & max, 1 + next() % (4 << (round % 6)));
            let data: Vec<P> = (0..32 * 32)
                .map(|_| P::clip(level + ((next() % spread) << (depth - 8)) as i32, max))
                .collect();
            let bs = std::array::from_fn(|_| (next() % 5) as u8);
            let a = 16 + next() as usize % 36;
            let up = depth - 8;
            let bounds = TC0[a].map(|v| v << up);
            let limits = (ALPHA[a] << up, BETA[a] << up, bounds, max);
            for place in [(8 * 32 + 8, 1, 32), (8 * 32 + 8, 32, 1)] {
                for chroma in [false, true] {
                    let mut a = [data.clone(), data.clone(), data.clone(), data.clone()];
                    line(&mut a[0], place, 4, bs, chroma, limits);
                    line(&mut a[2], place, 2, bs, chroma, limits);
                    if chroma {
                        lanes::<P, 16, true>(&mut a[1], place, bs, limits);
                        lanes_any::<P, 8, true>(&mut a[3], place, bs, limits)
                    } else {
                        lanes::<P, 16, false>(&mut a[1], place, bs, limits);
                        lanes_any::<P, 8, false>(&mut a[3], place, bs, limits)
                    }
                    assert_eq!(a[0], a[1]);
                    assert_eq!(a[2], a[3])
                }
            }
        }
    }
    let mut seed = 5;
    check::<u8>(8, &mut seed);
    check::<u16>(10, &mut seed);
    check::<u16>(14, &mut seed)
}
