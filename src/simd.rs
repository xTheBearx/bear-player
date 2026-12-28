//! Runtime selection of wider vector instructions.

/// Define a function compiled twice: once for the baseline of the target and
/// once with AVX2, chosen when the processor has it. Both give equal results.
macro_rules! vectorized {
    ($($(#[$meta:meta])* $vis:vis fn $name:ident $(<const $g:ident: usize>)? ($($arg:ident: $ty:ty),* $(,)?) $(-> $ret:ty)? $body:block)*) => {$(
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
}
