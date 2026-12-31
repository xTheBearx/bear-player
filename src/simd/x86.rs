//! AVX2 two-tap sums and scalar tail handling for arbitrary line widths.
use super::filter::{Input, Round, weigh_line};

use std::arch::x86_64::*;
struct Weights<const T: usize> {
    pairs: [__m256i; T],
    count: __m128i,
    add: __m256i,
    mask: __m256i,
    least: __m256i,
    most: __m256i,
}
impl<const T: usize> Weights<T> {
    #[target_feature(enable = "avx2")]
    fn new(taps: &[i16; T], to: Round) -> Self {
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
        Self {
            pairs,
            count,
            add,
            mask,
            least,
            most,
        }
    }
    /// # Safety
    /// Every source line and the destination have 16 samples from x.
    #[target_feature(enable = "avx2")]
    unsafe fn full(&self, r: &[&[i16]; T], o: &mut [i16], x: usize) {
        let (mut low, mut high) = (self.add, self.add);
        for k in 0..T / 2 {
            // SAFETY: all rows have `w` values, at least 16 from `x` on.
            let (a, b) = unsafe {
                (
                    _mm256_loadu_si256(r[2 * k].as_ptr().add(x).cast()),
                    _mm256_loadu_si256(r[2 * k + 1].as_ptr().add(x).cast()),
                )
            };
            let (l, h) = (_mm256_unpacklo_epi16(a, b), _mm256_unpackhi_epi16(a, b));
            low = _mm256_add_epi32(low, _mm256_madd_epi16(l, self.pairs[k]));
            high = _mm256_add_epi32(high, _mm256_madd_epi16(h, self.pairs[k]))
        }
        let low = _mm256_and_si256(_mm256_sra_epi32(low, self.count), self.mask);
        let high = _mm256_and_si256(_mm256_sra_epi32(high, self.count), self.mask);
        let v = _mm256_packus_epi32(low, high);
        let v = _mm256_min_epi16(_mm256_max_epi16(v, self.least), self.most);
        // SAFETY: as above.
        unsafe { _mm256_storeu_si256(o.as_mut_ptr().add(x).cast(), v) }
    }
    /// # Safety
    /// Each line has eight samples from x when whole, otherwise four.
    #[target_feature(enable = "avx2")]
    unsafe fn narrow(&self, r: &[&[i16]; T], x: usize, whole: bool) -> __m128i {
        let (mut low, mut high) = (
            _mm256_castsi256_si128(self.add),
            _mm256_castsi256_si128(self.add),
        );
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
            let pair = _mm256_castsi256_si128(self.pairs[k]);
            low = _mm_add_epi32(low, _mm_madd_epi16(_mm_unpacklo_epi16(a, b), pair));
            high = _mm_add_epi32(high, _mm_madd_epi16(_mm_unpackhi_epi16(a, b), pair))
        }
        let mask = _mm256_castsi256_si128(self.mask);
        let low = _mm_and_si128(_mm_sra_epi32(low, self.count), mask);
        let high = _mm_and_si128(_mm_sra_epi32(high, self.count), mask);
        let v = _mm_packus_epi32(low, high);
        let v = _mm_max_epi16(v, _mm256_castsi256_si128(self.least));
        _mm_min_epi16(v, _mm256_castsi256_si128(self.most))
    }
    #[target_feature(enable = "avx2")]
    fn row(&self, r: &[&[i16]; T], o: &mut [i16]) -> usize {
        let w = o.len();
        assert!(r.iter().all(|line| line.len() >= w));
        let mut x = 0;
        while x + 16 <= w {
            // SAFETY: all lines have at least w entries and x + 16 fits.
            unsafe { self.full(r, o, x) };
            x += 16;
        }
        // The same with vectors of half the size for the last 8 and 4 values.
        while x + 4 <= w {
            let whole = x + 8 <= w;

            // SAFETY: these rows have either eight or four samples remaining.
            let v = unsafe { self.narrow(r, x, whole) };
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

        x
    }
}
#[target_feature(enable = "avx2")]
pub(super) fn weigh_wide<const T: usize>(
    (src, (stride, step), taps): Input<'_, T>,
    (out, out_stride): (&mut [i16], usize),
    (w, h): (usize, usize),
    to: Round,
) {
    let weights = Weights::new(taps, to);
    for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
        let mut r: [&[i16]; T] = [&[]; T];
        for (t, r) in r.iter_mut().enumerate() {
            *r = &src[y * stride + t * step..][..w]
        }
        let o = &mut o[..w];
        let x = weights.row(&r, o);
        weigh_line(&r, taps, (o, x), to)
    }
}
