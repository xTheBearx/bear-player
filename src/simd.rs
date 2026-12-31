//! Runtime selection of wider vector instructions.

/// Define a function compiled twice: once for the baseline of the target and
/// once with AVX2, chosen when the processor has it. Both give equal results.
macro_rules! vectorized {
    ($($(#[$meta:meta])* $vis:vis fn $name:ident $(<const $g:ident: usize>)?
        ($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        $(#[$meta])*
        $vis fn $name $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? {
            #[inline(always)]
            fn body $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn wide $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? {
                    body $(::<$g>)? ($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor supports AVX2.
                    #[allow(unsafe_code)]
                    return unsafe { wide $(::<$g>)? ($($arg),*) };
                }
            }
            body $(::<$g>)? ($($arg),*)
        }
    )*};
}
pub(crate) use vectorized;

/// Exchange rows and columns of samples by interleaving the two halves three
/// times.
#[inline(always)]
pub(crate) fn transpose(t: [[i16; 8]; 8]) -> [[i16; 8]; 8] {
    // The compiler takes vectors apart when this is written with arrays.
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{__m128i, _mm_unpackhi_epi16, _mm_unpacklo_epi16};
        // SAFETY: both types are 128 bytes of plain numbers, and SSE2 is part
        // of the architecture.
        unsafe {
            let mut t: [__m128i; 8] = std::mem::transmute(t);
            for _ in 0..3 {
                let old = t;
                for i in 0..4 {
                    t[2 * i] = _mm_unpacklo_epi16(old[i], old[i + 4]);
                    t[2 * i + 1] = _mm_unpackhi_epi16(old[i], old[i + 4]);
                }
            }
            std::mem::transmute(t)
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    transpose_arrays(t)
}
#[cfg(any(test, not(target_arch = "x86_64")))]
#[inline(always)]
fn transpose_arrays(mut t: [[i16; 8]; 8]) -> [[i16; 8]; 8] {
    for _ in 0..3 {
        let old = t;
        for i in 0..4 {
            let (a, b) = (old[i], old[i + 4]);
            t[2 * i] = [a[0], b[0], a[1], b[1], a[2], b[2], a[3], b[3]];
            t[2 * i + 1] = [a[4], b[4], a[5], b[5], a[6], b[6], a[7], b[7]];
        }
    }
    t
}
/// Load eight lines of eight samples.
#[inline(always)]
pub(crate) fn load(data: &[u16], stride: usize) -> [[i16; 8]; 8] {
    let mut t = [[0; 8]; 8];
    for (i, t) in t.iter_mut().enumerate() {
        let line: [u16; 8] = data[i * stride..][..8].try_into().unwrap();
        // SAFETY: numbers of the same size, of which every bit pattern is one.
        *t = unsafe { std::mem::transmute::<[u16; 8], [i16; 8]>(line) };
    }
    t
}
#[inline(always)]
pub(crate) fn store(data: &mut [u16], stride: usize, t: [[i16; 8]; 8]) {
    for (i, t) in t.into_iter().enumerate() {
        // SAFETY: as in `load`.
        let line = unsafe { std::mem::transmute::<[i16; 8], [u16; 8]>(t) };
        data[i * stride..][..8].copy_from_slice(&line);
    }
}
/// Repeat a block for pieces of 16, 8 and 4 out of some values and then for
/// single ones. Vectors then serve small blocks too, which loops over any
/// number of values do one by one.
macro_rules! pieces {
    ($w:expr, |$x:ident, $n:ident| $body:block) => {{
        let w: usize = $w;
        let mut $x = 0;
        while $x + 16 <= w {
            const $n: usize = 16;
            $body
            $x += 16
        }
        while $x + 8 <= w {
            const $n: usize = 8;
            $body
            $x += 8
        }
        while $x + 4 <= w {
            const $n: usize = 4;
            $body
            $x += 4
        }
        while $x < w {
            const $n: usize = 1;
            $body
            $x += 1
        }
    }};
}
pub(crate) use pieces;
/// Weighted sums of samples of 8 bits from `T` lines. Taking 128 off each
/// keeps the whole sum in 16 bits, as the magnitudes of the taps add up to
/// less than 256.
#[inline(always)]
pub(crate) fn sums8<const N: usize, const T: usize>(
    lines: &[&[u16]; T],
    taps: &[i16; T],
    x: usize,
    half: i16,
) -> [i16; N] {
    let mut sum = [half; N];
    for t in 0..T {
        let line: &[u16; N] = lines[t][x..][..N].try_into().unwrap();
        for i in 0..N {
            let v = (line[i].wrapping_sub(128) as i16).wrapping_mul(taps[t]);
            sum[i] = sum[i].wrapping_add(v)
        }
    }
    sum
}
/// How a weighted sum becomes a result: `(sum + half) >> shift`, kept in a
/// range.
#[derive(Clone, Copy)]
pub(crate) struct Round {
    pub half: i32,
    pub shift: u32,
    pub range: [i16; 2],
}
impl Round {
    /// Without a range.
    pub fn by(half: i32, shift: u32) -> Self {
        Self {
            half,
            shift,
            range: [i16::MIN, i16::MAX],
        }
    }
}
wide! {
    /// The same as `weigh` for samples of 8 bits, in sums of 16 bits. The
    /// taps add up to `gain`.
    pub(crate) fn weigh8<const T: usize>(
        src: &[u16],
        steps: (usize, usize),
        taps: &[i16; T],
        gain: i16,
        destination: (&mut [i16], usize),
        size: (usize, usize),
        to: Round,
    ) {
        let (out, out_stride) = destination;
        let (w, h) = size;
        let [low, high] = to.range;
        let half = to.half as i16;
        let base = ((gain as i32) << 7 >> to.shift) as i16;
        for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
            let mut lines: [&[u16]; T] = [&[]; T];
            for (t, line) in lines.iter_mut().enumerate() {
                *line = &src[y * steps.0 + t * steps.1..][..w]
            }
            let o = &mut o[..w];
            pieces!(w, |x, N| {
                let sum = sums8::<N, T>(&lines, taps, x, half);
                let o: &mut [i16; N] = (&mut o[x..][..N]).try_into().unwrap();
                for i in 0..N {
                    o[i] = ((sum[i] >> to.shift) + base).clamp(low, high)
                }
            })
        }
    }
}
/// A slice of samples as numbers with a sign.
pub(crate) fn signed(v: &[u16]) -> &[i16] {
    // SAFETY: numbers of the same size, of which every bit pattern is one.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), v.len()) }
}
pub(crate) fn signed_mut(v: &mut [u16]) -> &mut [i16] {
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), v.len()) }
}

type Input<'a, const T: usize> = (&'a [i16], (usize, usize), &'a [i16; T]);
#[cfg(target_arch = "x86_64")]
mod x86;
/// Weighted sums of `T` values, an even number, which lie `step` apart in
/// `src`, for a block of `w * h`.
pub(crate) fn weigh<const T: usize>(
    (src, (stride, step), taps): Input<'_, T>,
    (out, out_stride): (&mut [i16], usize),
    (w, h): (usize, usize),
    to: Round,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor supports AVX2.

        return unsafe {
            x86::weigh_wide((src, (stride, step), taps), (out, out_stride), (w, h), to)
        };
    }
    for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
        let r: [&[i16]; T] = std::array::from_fn(|t| &src[y * stride + t * step..][..w]);
        weigh_line(&r, taps, (&mut o[..w], 0), to)
    }
}
/// One line of the above from a column on.
#[inline(always)]
fn weigh_line<const T: usize>(
    r: &[&[i16]; T],
    taps: &[i16; T],
    (out, start): (&mut [i16], usize),
    to: Round,
) {
    for (x, o) in out.iter_mut().enumerate().skip(start) {
        let mut sum = to.half;
        for t in 0..T {
            sum += taps[t] as i32 * r[t][x] as i32
        }
        *o = ((sum >> to.shift) as i16).clamp(to.range[0], to.range[1])
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn transpose_swaps_rows_and_columns() {
        let t: [[i16; 8]; 8] =
            std::array::from_fn(|i| std::array::from_fn(|j| (10 * i + j) as i16));
        let u = super::transpose(t);
        assert_eq!(u, super::transpose_arrays(t));
        for i in 0..8 {
            for j in 0..8 {
                assert_eq!(u[j][i], t[i][j]);
            }
        }
    }
    #[test]
    fn weighted_sums_of_any_size() {
        let mut seed = 1u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as i16
        };
        let src: Vec<i16> = (0..80 * 80).map(|_| next()).collect();
        for w in 1..=64 {
            let taps: [i16; 8] = std::array::from_fn(|_| next() >> 6);
            for (stride, step) in [(80, 1), (80, 80)] {
                compare(&src, &taps, w, (stride, step));
            }
        }
    }
    fn compare(src: &[i16], taps: &[i16; 8], w: usize, (stride, step): (usize, usize)) {
        let mut out = vec![0; 70 * 3];
        let to = super::Round {
            half: 32,
            shift: 6,
            range: [-20000, 25000],
        };
        super::weigh((src, (stride, step), taps), (&mut out, 70), (w, 3), to);
        for y in 0..3 {
            for x in 0..70 {
                let sum: i32 = (0..8)
                    .map(|t| taps[t] as i32 * src[y * stride + x + t * step] as i32)
                    .sum();
                let v = if x < w { (sum + 32) >> 6 } else { 0 };
                let v = (v as i16).clamp(-20000, 25000);
                assert_eq!(out[y * 70 + x], v);
            }
        }
    }
}

#[test]
fn six_taps_keep_padding_after_a_mixed_width_line() {
    let src: [i16; 34] = std::array::from_fn(|i| i as i16 - 17);
    let mut out = [-123; 32];
    let taps = [1, 2, 3, 4, 5, 6];
    weigh(
        (&src, (34, 1), &taps),
        (&mut out, 32),
        (29, 1),
        Round::by(0, 0),
    );
    for (i, &v) in out[..29].iter().enumerate() {
        assert_eq!(v, 21 * (i as i16 - 17) + 70);
    }
    assert_eq!(out[29..], [-123; 3]);
}
