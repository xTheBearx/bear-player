//! Scalar and vector kernels for filtering a single edge.
use super::super::sample::{Mid, Sample};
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

pub(super) type Strengths = [u8; 4];

/// Limits of one edge: alpha, beta, the clipping bound of every strength and
/// the largest sample.
type Limits = (i32, i32, [i32; 4], i32);

#[inline(always)]
fn read_taps<P: Sample, const N: usize, const CHROMA: bool>(
    p: &[P],
    (at, across, along): (usize, usize, usize),
) -> [[P::Mid; N]; 8] {
    let chroma = CHROMA;
    let zero = P::Mid::of(0);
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
    t
}

#[inline(always)]
fn gap<T: Mid>(a: T, b: T) -> T {
    (a - b).max(b - a)
}
#[inline(always)]
fn pick<T: Mid>(c: bool, a: T, b: T) -> T {
    if c { a } else { b }
}
#[inline(always)]
fn weak<T: Mid>(
    [_, p2, p1, p0, q0, q1, q2, _]: [T; 8],
    c: T,
    (ap, aq, chroma): (bool, bool, bool),
    top: T,
) -> [T; 6] {
    let v = T::of;
    let (zero, two, four) = (v(0), v(2), v(4));
    let bound = |x: T, l: T| x.max(zero - l).min(l);
    // Strengths one to three.
    let tc = c + pick(chroma | ap, v(1), zero) + pick(aq, v(1), zero);
    let d = bound(((q0 - p0) * four + p1 - q1 + four) >> 3, tc);
    let mid = (p0 + q0 + v(1)) >> 1;
    [
        p2,
        pick(ap, p1 + bound((p2 + mid - two * p1) >> 1, c), p1),
        (p0 + d).max(zero).min(top),
        (q0 - d).max(zero).min(top),
        pick(aq, q1 + bound((q2 + mid - two * q1) >> 1, c), q1),
        q2,
    ]
}
#[inline(always)]
fn strong<T: Mid>(
    [p3, p2, p1, p0, q0, q1, q2, q3]: [T; 8],
    (ap, aq): (bool, bool),
    small: T,
) -> [T; 6] {
    let v = T::of;
    let (two, three, four) = (v(2), v(3), v(4));
    // Strength four.
    let close = gap(p0, q0) < small;
    let (ap, aq) = (ap & close, aq & close);
    [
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
    ]
}
#[inline(always)]
fn enabled<T: Mid, const N: usize>(
    t: &[[T; N]; 8],
    s: &[u8; N],
    (al, be): (T, T),
) -> Option<[bool; N]> {
    let mut on = [false; N];
    let mut any = false;
    for i in 0..N {
        let (p1, p0, q0, q1) = (t[2][i], t[3][i], t[4][i], t[5][i]);
        on[i] = (s[i] != 0) & (gap(p0, q0) < al) & (gap(p1, p0) < be) & (gap(q1, q0) < be);
        any |= on[i]
    }
    any.then_some(on)
}
#[inline(always)]
fn filtered<T: Mid, const N: usize, const CHROMA: bool>(
    t: &[[T; N]; 8],
    (s, on): (&[u8; N], &[bool; N]),
    base: &[T; N],
    (alpha, beta, _, max): Limits,
) -> [[T; N]; 8] {
    let chroma = CHROMA;
    let (be, small, top) = (T::of(beta), T::of((alpha >> 2) + 2), T::of(max));
    let mut o = *t;
    for i in 0..N {
        let taps = std::array::from_fn(|j| t[j][i]);
        let [_, p2, _, p0, q0, _, q2, _] = taps;
        let ap = !chroma & (gap(p2, p0) < be);
        let aq = !chroma & (gap(q2, q0) < be);

        let weak = weak(taps, base[i], (ap, aq, chroma), top);
        let hard = strong(taps, (ap, aq), small);
        for j in if chroma { 2..4 } else { 0..6 } {
            o[j + 1][i] = pick(on[i], pick(s[i] == 4, hard[j], weak[j]), t[j + 1][i])
        }
    }
    o
}
/// Filter all `N` lines of an edge side by side. The results equal `line`.
#[inline(always)]
fn lanes_any<P: Sample, const N: usize, const CHROMA: bool>(
    p: &mut [P],
    (at, across, along): (usize, usize, usize),
    bs: Strengths,
    limits: Limits,
) {
    let (alpha, beta, bounds, max) = limits;
    let v = P::Mid::of;
    let t = read_taps::<P, N, CHROMA>(p, (at, across, along));
    let s: [u8; N] = std::array::from_fn(|i| bs[i * 4 / N]);
    let base: [P::Mid; N] = std::array::from_fn(|i| v(bounds[bs[i * 4 / N] as usize & 3]));
    let Some(on) = enabled(&t, &s, (v(alpha), v(beta))) else {
        return;
    };
    let o = filtered::<_, N, CHROMA>(&t, (&s, &on), &base, limits);
    write_taps::<P, N, CHROMA>(p, (at, across, along), (&o, &on), max)
}

#[inline(always)]
fn write_taps<P: Sample, const N: usize, const CHROMA: bool>(
    p: &mut [P],
    (at, across, along): (usize, usize, usize),
    (o, on): (&[[P::Mid; N]; 8], &[bool; N]),
    max: i32,
) {
    let taps = if CHROMA { 3..5 } else { 1..7 };
    let line = |j: usize| at + j * across - 4 * across;
    if across == 1 {
        for i in 0..N {
            if !on[i] {
                continue;
            }
            let row: &mut [P; 8] = (&mut p[line(0) + i * along..][..8]).try_into().unwrap();
            for j in taps.clone() {
                row[j] = P::clip_mid(o[j][i], max)
            }
        }
    } else {
        for j in taps {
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
    if super::super::inter::wide() {
        // SAFETY: the processor supports AVX2.
        return unsafe { lanes_wide::<P, N, CHROMA>(p, place, bs, limits) };
    }
    lanes_any::<P, N, CHROMA>(p, place, bs, limits)
}

/// Filter the lines across one edge. `across` steps over the edge, `along`
/// follows it. Every strength covers `run` lines.
pub(super) fn edge<P: Sample>(
    p: &mut [P],
    place: (usize, usize, usize),
    (run, bs, chroma): (usize, Strengths, bool),
    ((a, b), depth): ((i32, i32), usize),
) {
    let (a, b) = (a.clamp(0, 51) as usize, b.clamp(0, 51) as usize);
    let up = depth as u32 - 8;
    let (alpha, beta) = (ALPHA[a] << up, BETA[b] << up);
    if alpha == 0 || beta == 0 {
        return;
    }
    let limits = (alpha, beta, TC0[a].map(|v| v << up), (1 << depth) - 1);
    match (run, chroma) {
        _ if bs[1..] == [0; 3] => line(p, place, (run, bs, chroma), limits),
        (4, false) => lanes::<P, 16, false>(p, place, bs, limits),
        (4, true) => lanes::<P, 16, true>(p, place, bs, limits),
        (2, true) => lanes::<P, 8, true>(p, place, bs, limits),
        _ => line(p, place, (run, bs, chroma), limits),
    }
}

/// Nearest luma samples and the smoothness of each side of an edge.
struct Luma {
    taps: [i32; 6],
    smooth: (bool, bool),
}
impl Luma {
    fn strong<P: Sample>(&self, p: &mut [P], (q, across): (usize, usize), alpha: i32, max: i32) {
        let [p2, p1, p0, q0, q1, q2] = self.taps;
        let (ap, aq) = self.smooth;
        let small = (p0 - q0).abs() < (alpha >> 2) + 2;
        if ap && small {
            let p3 = p[q - 4 * across].int();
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
    }
    fn weak<P: Sample>(&self, p: &mut [P], (q, across): (usize, usize), base: i32, max: i32) {
        let [p2, p1, p0, q0, q1, q2] = self.taps;
        let (ap, aq) = self.smooth;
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

#[inline(always)]
fn chroma_pair([p1, p0, q0, q1]: [i32; 4], s: u8, base: i32) -> (i32, i32) {
    if s == 4 {
        ((2 * p1 + p0 + q1 + 2) >> 2, (2 * q1 + q0 + p1 + 2) >> 2)
    } else {
        let tc = base + 1;
        let d = (((q0 - p0) * 4 + p1 - q1 + 4) >> 3).clamp(-tc, tc);
        (p0 + d, q0 - d)
    }
}
#[inline(always)]
fn line_sample<P: Sample>(
    p: &mut [P],
    (q, across): (usize, usize),
    (s, chroma): (u8, bool),
    (alpha, beta, bounds, max): Limits,
) {
    let base = bounds[s as usize & 3];
    let g = |i: usize| p[q + i * across - 4 * across].int();
    let (p1, p0, q0, q1) = (g(2), g(3), g(4), g(5));
    if (p0 - q0).abs() >= alpha || (p1 - p0).abs() >= beta || (q1 - q0).abs() >= beta {
        return;
    }
    if chroma {
        let (x, y) = chroma_pair([p1, p0, q0, q1], s, base);
        p[q - across] = P::clip(x, max);
        p[q] = P::clip(y, max);
        return;
    }
    let (p2, q2) = (g(1), g(6));
    let (ap, aq) = ((p2 - p0).abs() < beta, (q2 - q0).abs() < beta);
    let luma = Luma {
        taps: [p2, p1, p0, q0, q1, q2],
        smooth: (ap, aq),
    };
    if s == 4 {
        luma.strong(p, (q, across), alpha, max)
    } else {
        luma.weak(p, (q, across), base, max)
    }
}
/// Filter line by line, for short edges.
fn line<P: Sample>(
    p: &mut [P],
    (at, across, along): (usize, usize, usize),
    (run, bs, chroma): (usize, Strengths, bool),
    limits: Limits,
) {
    for (k, &s) in bs.iter().enumerate() {
        if s == 0 {
            continue;
        }
        for i in 0..run {
            let q = at + (k * run + i) * along;
            line_sample(p, (q, across), (s, chroma), limits);
        }
    }
}

#[cfg(test)]
fn compare<P: Sample + PartialEq + std::fmt::Debug>(
    data: &[P],
    place: (usize, usize, usize),
    bs: Strengths,
    limits: Limits,
) {
    for chroma in [false, true] {
        let mut a = [data.to_vec(), data.to_vec(), data.to_vec(), data.to_vec()];
        line(&mut a[0], place, (4, bs, chroma), limits);
        line(&mut a[2], place, (2, bs, chroma), limits);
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
#[cfg(test)]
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
            compare(&data, place, bs, limits);
        }
    }
}
#[test]
fn lanes_equal_lines() {
    // Random edges of every strength in both directions and sample types.
    let mut seed = 5;
    check::<u8>(8, &mut seed);
    check::<u16>(10, &mut seed);
    check::<u16>(14, &mut seed)
}
