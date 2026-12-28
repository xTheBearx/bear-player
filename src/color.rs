// Planar 4:2:0, limited-range BT.601. Widen before multiplying so that
// over-range samples have the same rounding and clipping on every backend.
type Row = unsafe fn(&[u8], &[u8], &[u8], &mut [u8]);
fn scalar(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    for (i, p) in out.chunks_exact_mut(3).enumerate() {
        let a = (y[i] as i32 - 16) * 298 + 128;
        let b = u[i / 2] as i32 - 128;
        let c = v[i / 2] as i32 - 128;
        p.copy_from_slice(
            &[a + 409 * c, a - 100 * b - 208 * c, a + 516 * b]
                .map(|n| (n >> 8).clamp(0, 255) as u8),
        );
    }
}
#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use std::arch::x86_64::*;
    macro_rules! kernel {
        ($name:ident,$feature:literal,$n:literal,$wide:ident,$splat:ident,$mul:ident,$add:ident,$sub:ident,$shift:ident,$min:ident,$max:ident,$left:ident) => {
            #[target_feature(enable=$feature)]
            pub(super) unsafe fn $name(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
                let mut i = 0;
                while i + $n <= y.len() {
                    let expand = |a: [u8; $n]| {
                        let mut packed = [0u8; 8];
                        packed[..$n].copy_from_slice(&a);
                        $wide(_mm_cvtsi64_si128(i64::from_le_bytes(packed)))
                    };
                    let uv = |a: &[u8]| {
                        let mut bytes = [0u8; 4];
                        bytes[..$n / 2].copy_from_slice(&a[i / 2..i / 2 + $n / 2]);
                        let pairs = _mm_cvtsi32_si128(i32::from_le_bytes(bytes));
                        $sub($wide(_mm_unpacklo_epi8(pairs, pairs)), $splat(128))
                    };
                    let a = $add(
                        $mul(expand(y[i..i + $n].try_into().unwrap()), $splat(298)),
                        $splat(128 - 16 * 298),
                    );
                    let b = uv(u);
                    let c = uv(v);
                    let channels = [
                        $add(a, $mul(c, $splat(409))),
                        $sub($sub(a, $mul(b, $splat(100))), $mul(c, $splat(208))),
                        $add(a, $mul(b, $splat(516))),
                    ];
                    let [r, g, b] =
                        channels.map(|q| $min($max($shift::<8>(q), $splat(0)), $splat(255)));
                    // Pack four RGBX pixels per register half and discard X.
                    let rgba = $add(r, $add($left::<8>(g), $left::<16>(b)));
                    let halves: [__m128i; $n / 4] = unsafe { std::mem::transmute(rgba) };
                    let mask =
                        _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
                    for (j, half) in halves.into_iter().enumerate() {
                        let rgb: [u8; 16] =
                            unsafe { std::mem::transmute(_mm_shuffle_epi8(half, mask)) };
                        let base = i * 3 + j * 12;
                        out[base..base + 12].copy_from_slice(&rgb[..12]);
                    }
                    i += $n;
                }
                scalar(&y[i..], &u[i / 2..], &v[i / 2..], &mut out[3 * i..]);
            }
        };
    }
    kernel!(
        sse,
        "sse4.1",
        4,
        _mm_cvtepu8_epi32,
        _mm_set1_epi32,
        _mm_mullo_epi32,
        _mm_add_epi32,
        _mm_sub_epi32,
        _mm_srai_epi32,
        _mm_min_epi32,
        _mm_max_epi32,
        _mm_slli_epi32
    );
    kernel!(
        avx,
        "avx2",
        8,
        _mm256_cvtepu8_epi32,
        _mm256_set1_epi32,
        _mm256_mullo_epi32,
        _mm256_add_epi32,
        _mm256_sub_epi32,
        _mm256_srai_epi32,
        _mm256_min_epi32,
        _mm256_max_epi32,
        _mm256_slli_epi32
    );
}
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn neon(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    use std::arch::aarch64::*;
    let mut i = 0;
    while i + 4 <= y.len() {
        let plane = |a: &[u8], s: usize, offset: i32| {
            let lanes: [i32; 4] = std::array::from_fn(|k| a[(i + k) / s] as i32 - offset);
            // Load exactly four initialized i32s.
            unsafe { vld1q_s32(lanes.as_ptr()) }
        };
        let a = vmlaq_n_s32(vdupq_n_s32(128), plane(y, 1, 16), 298);
        let b = plane(u, 2, 128);
        let c = plane(v, 2, 128);
        for (j, q) in [
            vmlaq_n_s32(a, c, 409),
            vmlsq_n_s32(vmlsq_n_s32(a, b, 100), c, 208),
            vmlaq_n_s32(a, b, 516),
        ]
        .into_iter()
        .enumerate()
        {
            let clamped = vminq_s32(
                vmaxq_s32(vshrq_n_s32::<8>(q), vdupq_n_s32(0)),
                vdupq_n_s32(255),
            );
            let lanes: [i32; 4] = unsafe { std::mem::transmute(clamped) };
            for k in 0..4 {
                out[(i + k) * 3 + j] = lanes[k] as u8;
            }
        }
        i += 4;
    }
    scalar(&y[i..], &u[i / 2..], &v[i / 2..], &mut out[3 * i..]);
}
fn best() -> Row {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            return x86::avx;
        }
        if is_x86_feature_detected!("sse4.1") {
            return x86::sse;
        }
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return neon;
    }
    scalar
}
pub fn rgb420(data: &[u8], w: usize, h: usize) -> Vec<u8> {
    let stride = w.div_ceil(2);
    let (y, chroma) = data.split_at(w * h);
    let (u, v) = chroma.split_at(stride * h.div_ceil(2));
    let mut out = vec![0; w * h * 3];
    let row = best();
    for (i, pixels) in out.chunks_exact_mut(w * 3).enumerate() {
        let off = (i / 2) * stride;
        // best() checked ISA support; all memory accesses are slice bounded.
        unsafe {
            row(
                &y[i * w..][..w],
                &u[off..][..stride],
                &v[off..][..stride],
                pixels,
            )
        }
    }
    out
}
#[test]
fn compare_rows() {
    let mut implementations = vec![best()];
    #[cfg(target_arch = "aarch64")]
    {
        assert!(std::arch::is_aarch64_feature_detected!("neon"));
        implementations.push(neon);
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sse4.1") {
        implementations.push(x86::sse);
    }
    let mut seed = 3u32;
    for n in 1..258 {
        let mut plane = || {
            (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect::<Vec<_>>()
        };
        let (y, u, v) = (plane(), plane(), plane());
        let mut expected = vec![0; 3 * n];
        scalar(&y, &u, &v, &mut expected);
        for row in &implementations {
            let mut out = vec![0; 3 * n];
            unsafe { row(&y, &u, &v, &mut out) }
            assert_eq!(out, expected);
        }
    }
}
