//! Runtime selection of wider vector instructions.

/// Define a function compiled twice: once for the baseline of the target and
/// once with AVX2, chosen when the processor has it. Both give equal results.
macro_rules! vectorized {
    ($($(#[$meta:meta])* $vis:vis fn $name:ident $(<const $g:ident: usize>)?
        ($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
        $(#[$meta])*
        #[allow(clippy::too_many_arguments)]
        $vis fn $name $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn body $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                #[allow(clippy::too_many_arguments)]
                fn wide $(<const $g: usize>)? ($($arg: $ty),*) $(-> $ret)? {
                    body $(::<$g>)? ($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY: the processor supports AVX2.
                    #[allow(unsafe_code, clippy::let_unit_value)]
                    let done = unsafe { wide $(::<$g>)? ($($arg),*) };
                    return done;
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
        src: &[u16], steps: (usize, usize), taps: &[i16; T], gain: i16, out: &mut [i16],
        out_stride: usize, size: (usize, usize), to: Round,
    ) {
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
/// Weighted sums of `T` values, an even number, which lie `step` apart in
/// `src`, for a block of `w * h`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn weigh<const T: usize>(
    src: &[i16],
    (stride, step): (usize, usize),
    taps: &[i16; T],
    out: &mut [i16],
    out_stride: usize,
    (w, h): (usize, usize),
    to: Round,
) {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: the processor supports AVX2.
        return unsafe { weigh_wide(src, (stride, step), taps, out, out_stride, (w, h), to) };
    }
    for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
        let r: [&[i16]; T] = std::array::from_fn(|t| &src[y * stride + t * step..][..w]);
        weigh_line(&r, taps, &mut o[..w], to, 0)
    }
}
/// One line of the above from a column on.
#[inline(always)]
fn weigh_line<const T: usize>(
    r: &[&[i16]; T],
    taps: &[i16; T],
    out: &mut [i16],
    to: Round,
    start: usize,
) {
    for (x, o) in out.iter_mut().enumerate().skip(start) {
        let mut sum = to.half;
        for t in 0..T {
            sum += taps[t] as i32 * r[t][x] as i32
        }
        *o = ((sum >> to.shift) as i16).clamp(to.range[0], to.range[1])
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[allow(clippy::too_many_arguments)]
fn weigh_wide<const T: usize>(
    src: &[i16],
    (stride, step): (usize, usize),
    taps: &[i16; T],
    out: &mut [i16],
    out_stride: usize,
    (w, h): (usize, usize),
    to: Round,
) {
    use std::arch::x86_64::*;
    // Two weights in each number of 32 bits.
    let mut pairs = [_mm256_setzero_si256(); T];
    for (p, t) in pairs.iter_mut().zip(taps.as_chunks::<2>().0.iter()) {
        *p = _mm256_set1_epi32(t[0] as u16 as i32 | (t[1] as i32) << 16)
    }
    let count = _mm_cvtsi32_si128(to.shift as i32);
    let add = _mm256_set1_epi32(to.half);
    let mask = _mm256_set1_epi32(0xffff);
    let (least, most) = (
        _mm256_set1_epi16(to.range[0]),
        _mm256_set1_epi16(to.range[1]),
    );
    for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
        let mut r: [&[i16]; T] = [&[]; T];
        for (t, r) in r.iter_mut().enumerate() {
            *r = &src[y * stride + t * step..][..w]
        }
        let o = &mut o[..w];
        let mut x = 0;
        while x + 16 <= w {
            let (mut low, mut high) = (add, add);
            for k in 0..T / 2 {
                // SAFETY: all rows have `w` values, at least 16 from `x` on.
                let (a, b) = unsafe {
                    (
                        _mm256_loadu_si256(r[2 * k].as_ptr().add(x).cast()),
                        _mm256_loadu_si256(r[2 * k + 1].as_ptr().add(x).cast()),
                    )
                };
                let (l, h) = (_mm256_unpacklo_epi16(a, b), _mm256_unpackhi_epi16(a, b));
                low = _mm256_add_epi32(low, _mm256_madd_epi16(l, pairs[k]));
                high = _mm256_add_epi32(high, _mm256_madd_epi16(h, pairs[k]))
            }
            let low = _mm256_and_si256(_mm256_sra_epi32(low, count), mask);
            let high = _mm256_and_si256(_mm256_sra_epi32(high, count), mask);
            let v = _mm256_packus_epi32(low, high);
            let v = _mm256_min_epi16(_mm256_max_epi16(v, least), most);
            // SAFETY: as above.
            unsafe { _mm256_storeu_si256(o.as_mut_ptr().add(x).cast(), v) }
            x += 16
        }
        // The same with vectors of half the size for the last 8 and 4 values.
        while x + 4 <= w {
            let whole = x + 8 <= w;
            let (mut low, mut high) = (_mm256_castsi256_si128(add), _mm256_castsi256_si128(add));
            for k in 0..T / 2 {
                // SAFETY: all rows have `w` values, 8 or 4 from `x` on.
                let (a, b) = unsafe {
                    let (a, b) = (r[2 * k].as_ptr().add(x), r[2 * k + 1].as_ptr().add(x));
                    if whole {
                        (_mm_loadu_si128(a.cast()), _mm_loadu_si128(b.cast()))
                    } else {
                        (_mm_loadl_epi64(a.cast()), _mm_loadl_epi64(b.cast()))
                    }
                };
                let pair = _mm256_castsi256_si128(pairs[k]);
                low = _mm_add_epi32(low, _mm_madd_epi16(_mm_unpacklo_epi16(a, b), pair));
                high = _mm_add_epi32(high, _mm_madd_epi16(_mm_unpackhi_epi16(a, b), pair))
            }
            let mask = _mm256_castsi256_si128(mask);
            let low = _mm_and_si128(_mm_sra_epi32(low, count), mask);
            let high = _mm_and_si128(_mm_sra_epi32(high, count), mask);
            let v = _mm_packus_epi32(low, high);
            let v = _mm_max_epi16(v, _mm256_castsi256_si128(least));
            let v = _mm_min_epi16(v, _mm256_castsi256_si128(most));
            // SAFETY: as above.
            unsafe {
                let to = o.as_mut_ptr().add(x);
                if whole {
                    _mm_storeu_si128(to.cast(), v);
                    x += 8
                } else {
                    _mm_storel_epi64(to.cast(), v);
                    x += 4
                }
            }
        }
        weigh_line(&r, taps, o, to, x)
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
                let mut out = vec![0; 70 * 3];
                let to = super::Round {
                    half: 32,
                    shift: 6,
                    range: [-20000, 25000],
                };
                super::weigh(&src, (stride, step), &taps, &mut out, 70, (w, 3), to);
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
    }
}
