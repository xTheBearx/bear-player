//! Loop filter (RFC 6386 section 15).
use super::*;
use crate::simd::{load, store, transpose, vectorized};

/// Samples of N lines at one distance from an edge.
type L<const N: usize> = [i16; N];
#[derive(Clone, Copy)]
struct Limits {
    /// Of the difference across the edge.
    outer: i16,
    /// Of the differences between neighbours on either side.
    inner: i16,
    high: i16,
    simple: bool,
    /// Between macroblocks, and not inside one.
    whole: bool,
}

fn limits(level: i16, f: &Loop) -> impl Fn(bool) -> Limits {
    let mut inner = level;
    if f.sharp > 0 {
        inner = (level >> if f.sharp > 4 { 2 } else { 1 }).min(9 - f.sharp);
    }
    let inner = inner.max(1);
    let high = if f.key {
        (level >= 15) as i16 + (level >= 40) as i16
    } else {
        (level >= 15) as i16 + (level >= 20) as i16 + (level >= 40) as i16
    };
    move |whole| Limits {
        outer: inner + 2 * level + if whole { 4 } else { 0 },
        inner,
        high,
        simple: f.simple,
        whole,
    }
}
/// Filter the edges of a macroblock in every plane.
pub(super) fn apply(p: &mut Canvas, (x, y): (usize, usize), m: &Mb, f: &Loop) {
    let level = m.level as i16;
    if level == 0 {
        return;
    }

    let limits = limits(level, f);
    for (i, p) in p.iter_mut().enumerate() {
        if i > 0 && f.simple {
            break;
        }
        let n = if i == 0 { 16 } else { 8 };

        filter_plane(p, (x, y, n), m.inner, &limits)
    }
}
fn filter_plane(
    p: &mut Plane<&mut [u16]>,
    (x, y, n): (usize, usize, usize),
    inner: bool,
    limits: &impl Fn(bool) -> Limits,
) {
    let stride = p.stride;
    let at = y * n * stride + x * n;
    for (step, first) in [(1, x > 0), (stride, y > 0)] {
        for edge in (0..n).step_by(4) {
            let enabled = if edge == 0 { first } else { inner };
            if !enabled {
                continue;
            }
            let at = at + edge * step;
            let l = limits(edge == 0);
            match (step == 1, n == 16) {
                (true, true) => vertical::<16>(p.data, at, stride, l),
                (true, false) => vertical::<8>(p.data, at, stride, l),
                (false, true) => horizontal::<16>(p.data, at, stride, l),
                (false, false) => horizontal::<8>(p.data, at, stride, l),
            }
        }
    }
}
#[inline(always)]
fn mask<const N: usize>(s: &[L<N>; 8], l: Limits) -> L<N> {
    // Lines to filter have all bits set.
    let mut on = [0; N];
    for i in 0..N {
        let diff = |k: usize| (s[k][i] - s[k + 1][i]).abs();
        let sides = diff(0).max(diff(1)).max(diff(2));
        let sides = sides.max(diff(4)).max(diff(5)).max(diff(6));
        on[i] = -((2 * diff(3) + ((s[2][i] - s[5][i]).abs() >> 1) <= l.outer) as i16)
            & -((l.simple | (sides <= l.inner)) as i16);
    }

    on
}
/// Filter samples on both sides of an edge between v[3] and v[4]. Returns
/// whether any may have changed.
#[inline(always)]
fn smooth<const N: usize>(s: &mut [L<N>; 8], l: Limits) -> bool {
    let clip = |n: i16| n.clamp(-128, 127);
    let on = mask(s, l);
    if on.iter().fold(0, |a, b| a | b) == 0 {
        return false;
    }
    for i in 0..N {
        let v: [i16; 8] = std::array::from_fn(|k| s[k][i]);
        let diff = |k: usize| (v[k] - v[k + 1]).abs();
        let high = -((l.simple | (diff(2).max(diff(4)) > l.high)) as i16);
        let outer = clip(v[2] - v[5]) & (high | -(l.whole as i16));
        let delta = clip(outer + 3 * (v[4] - v[3])) & on[i];
        // A narrow filter, or a wide one between smooth macroblocks.
        let (a, b) = (clip(delta + 4) >> 3, clip(delta + 3) >> 3);
        let rest = ((a + 1) >> 1) & !high;
        let mut change = [0, rest, b, -a, -rest, 0];
        if l.whole {
            let [x, y, z] = [27, 18, 9].map(|f| (f * delta + 63) >> 7);
            let wide = [z, y, x, -x, -y, -z];
            let narrow = [0, 0, b, -a, 0, 0];
            for k in 0..6 {
                change[k] = (narrow[k] & high) | (wide[k] & !high);
            }
        }
        for k in 0..6 {
            s[k + 1][i] = (v[k + 1] + change[k]).clamp(0, 255);
        }
    }
    true
}
vectorized! {
    fn horizontal<const N: usize>(data: &mut [u16], at: usize, stride: usize, l: Limits) {
        let data = &mut data[at - 4 * stride..];
        let mut s = [[0; N]; 8];
        for (s, line) in s.iter_mut().zip(data.chunks(stride)) {
            for (s, v) in s.iter_mut().zip(&line[..N]) {
                *s = *v as i16;
            }
        }
        if !smooth(&mut s, l) {
            return;
        }
        for (s, line) in s.iter().zip(data.chunks_mut(stride)) {
            for (s, v) in s.iter().zip(&mut line[..N]) {
                *v = *s as u16;
            }
        }
    }
    fn vertical<const N: usize>(data: &mut [u16], at: usize, stride: usize, l: Limits) {
        let data = &mut data[at - 4..];
        let mut s = [[0; N]; 8];
        for part in 0..N / 8 {
            let t = transpose(load(&data[8 * part * stride..], stride));
            for (s, t) in s.iter_mut().zip(t) {
                s[8 * part..][..8].copy_from_slice(&t);
            }
        }
        if !smooth(&mut s, l) {
            return;
        }
        for part in 0..N / 8 {
            let t = s.map(|s| s[8 * part..][..8].try_into().unwrap());
            store(&mut data[8 * part * stride..], stride, transpose(t));
        }
    }
}
