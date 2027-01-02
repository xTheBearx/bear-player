//! Planar 4:2:0, limited-range BT.601. Widen before multiplying so that
//! over-range samples have the same rounding and clipping on every backend.
pub(super) type Row = unsafe fn(&[u8], &[u8], &[u8], &mut [u8]);
#[inline]
pub(super) fn pixel(y: u8, u: u8, v: u8) -> [u8; 3] {
    let a = (y as i32 - 16) * 298 + 128;
    let b = u as i32 - 128;
    let c = v as i32 - 128;
    [a + 409 * c, a - 100 * b - 208 * c, a + 516 * b].map(|n| (n >> 8).clamp(0, 255) as u8)
}
fn scalar(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    for (i, p) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        *p = pixel(y[i], u[i / 2], v[i / 2]);
    }
}
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
fn chroma(a: &[u8]) -> __m128i {
    let bytes = u16::from_le_bytes(a[..2].try_into().unwrap());
    let pairs = _mm_cvtsi32_si128(i32::from(bytes));
    let expanded = _mm_cvtepu8_epi32(_mm_unpacklo_epi8(pairs, pairs));
    _mm_sub_epi32(expanded, _mm_set1_epi32(128))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.1")]
unsafe fn sse(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    let mut i = 0;
    while i + 4 <= y.len() {
        let bytes = i32::from_le_bytes(y[i..][..4].try_into().unwrap());
        let luma = _mm_cvtepu8_epi32(_mm_cvtsi32_si128(bytes));
        let mul = |x, k| _mm_mullo_epi32(x, _mm_set1_epi32(k));
        let a = _mm_add_epi32(mul(luma, 298), _mm_set1_epi32(128 - 16 * 298));
        let (b, c) = (chroma(&u[i / 2..]), chroma(&v[i / 2..]));
        let channels = [
            _mm_add_epi32(a, mul(c, 409)),
            _mm_sub_epi32(_mm_sub_epi32(a, mul(b, 100)), mul(c, 208)),
            _mm_add_epi32(a, mul(b, 516)),
        ];
        let [r, g, b] = channels.map(|q| {
            let positive = _mm_max_epi32(_mm_srai_epi32::<8>(q), _mm_setzero_si128());
            _mm_min_epi32(positive, _mm_set1_epi32(255))
        });
        let gb = _mm_add_epi32(_mm_slli_epi32::<8>(g), _mm_slli_epi32::<16>(b));
        let mask = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
        let rgb = _mm_shuffle_epi8(_mm_add_epi32(r, gb), mask);
        // SAFETY: a 128-bit register contains exactly sixteen initialized bytes.
        let bytes: [u8; 16] = unsafe { std::mem::transmute(rgb) };
        out[3 * i..][..12].copy_from_slice(&bytes[..12]);
        i += 4;
    }
    scalar(&y[i..], &u[i / 2..], &v[i / 2..], &mut out[3 * i..]);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn channels(y: &[u8; 16], u: &[u8; 8], v: &[u8; 8]) -> [__m256i; 3] {
    let uv = |a: &[u8; 8]| {
        let pairs = _mm_cvtsi64_si128(i64::from_le_bytes(*a));
        let expanded = _mm256_cvtepu8_epi16(_mm_unpacklo_epi8(pairs, pairs));
        _mm256_sub_epi16(expanded, _mm256_set1_epi16(128))
    };
    // SAFETY: the array contains exactly sixteen initialized bytes.
    let y = _mm256_cvtepu8_epi16(unsafe { std::mem::transmute::<[u8; 16], __m128i>(*y) });
    let (u, v) = (uv(u), uv(v));
    let mul = |x, k| _mm256_mullo_epi16(x, _mm256_set1_epi16(k));

    // Halve the numerator and center it on gray. The biased luma fits in
    // [-18704, 19291]. Only 409 is odd, so keep floor(v/2) in the red sum.
    let bias = _mm256_set1_epi16(64 - 16 * 149 - 128 * 128);
    let a = _mm256_add_epi16(mul(y, 149), bias);
    let red = _mm256_add_epi16(mul(v, 204), _mm256_srai_epi16::<1>(v));
    let green = _mm256_add_epi16(mul(u, 50), mul(v, 104));
    // 258 * -128 would overflow. Both parts have the same sign, so any
    // saturation is already outside the final signed byte range.
    let blue = _mm256_adds_epi16(a, _mm256_slli_epi16::<8>(u));
    [
        _mm256_adds_epi16(a, red),
        _mm256_subs_epi16(a, green),
        _mm256_adds_epi16(blue, _mm256_slli_epi16::<1>(u)),
    ]
    .map(|q| _mm256_srai_epi16::<7>(q))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn store_rgb([r, g, b]: [__m256i; 3], out: &mut [u8; 48]) {
    // Clip to signed bytes, then flip the sign bit to restore the bias.
    let pack = |a, b| _mm256_xor_si256(_mm256_packs_epi16(a, b), _mm256_set1_epi8(-128));
    let order = _mm_setr_epi8(0, 8, 1, 9, 2, 10, 3, 11, 4, 12, 5, 13, 6, 14, 7, 15);
    let rg = _mm256_shuffle_epi8(pack(r, g), _mm256_broadcastsi128_si256(order));
    let b = pack(b, b);
    let bb = _mm256_unpacklo_epi8(b, b);
    let mask = _mm_setr_epi8(0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14, -1, -1, -1, -1);
    let compact = |x| _mm256_shuffle_epi8(x, _mm256_broadcastsi128_si256(mask));
    let lo = compact(_mm256_unpacklo_epi16(rg, bb));
    let hi = compact(_mm256_unpackhi_epi16(rg, bb));
    // Each lane has two 12-byte runs. Stitch them into 16 + 8 bytes.
    let first = _mm256_or_si256(lo, _mm256_slli_si256::<12>(hi));
    // SAFETY: both registers are exactly two initialized 16-byte lanes.
    let first: [[u8; 16]; 2] = unsafe { std::mem::transmute(first) };
    let last: [[u8; 16]; 2] = unsafe { std::mem::transmute(hi) };
    for (i, pixels) in out.as_chunks_mut::<24>().0.iter_mut().enumerate() {
        pixels[..16].copy_from_slice(&first[i]);
        pixels[16..].copy_from_slice(&last[i][4..12]);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx(y: &[u8], u: &[u8], v: &[u8], out: &mut [u8]) {
    let mut i = 0;
    for y in y.as_chunks::<16>().0 {
        let u = u[i / 2..][..8].try_into().unwrap();
        let v = v[i / 2..][..8].try_into().unwrap();
        let pixels = (&mut out[i * 3..][..48]).try_into().unwrap();
        store_rgb(channels(y, u, v), pixels);
        i += 16;
    }
    scalar(&y[i..], &u[i / 2..], &v[i / 2..], &mut out[3 * i..]);
}
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
fn store_neon(q: std::arch::aarch64::int32x4_t, out: &mut [u8], i: usize, j: usize) {
    use std::arch::aarch64::*;
    let clamped = vminq_s32(
        vmaxq_s32(vshrq_n_s32::<8>(q), vdupq_n_s32(0)),
        vdupq_n_s32(255),
    );
    // SAFETY: one 128-bit vector is exactly four initialized i32 lanes.
    let lanes: [i32; 4] = unsafe { std::mem::transmute(clamped) };
    for k in 0..4 {
        out[(i + k) * 3 + j] = lanes[k] as u8;
    }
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
            store_neon(q, out, i, j)
        }
        i += 4;
    }
    scalar(&y[i..], &u[i / 2..], &v[i / 2..], &mut out[3 * i..]);
}
pub(super) fn best() -> Row {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            return avx;
        }
        if is_x86_feature_detected!("sse4.1") {
            return sse;
        }
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return neon;
    }
    scalar
}
#[cfg(test)]
fn implementations() -> Vec<Row> {
    let mut implementations = vec![best()];
    #[cfg(target_arch = "aarch64")]
    {
        assert!(std::arch::is_aarch64_feature_detected!("neon"));
        implementations.push(neon);
    }
    #[cfg(target_arch = "x86_64")]
    if is_x86_feature_detected!("sse4.1") {
        implementations.push(sse);
    }
    implementations
}
#[test]
fn compare_rows() {
    let implementations = implementations();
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

#[test]
fn saturated_chroma_matches_scalar_at_every_luma_and_odd_tail() {
    let y: Vec<u8> = (0..=255).chain([255]).collect();
    for row in implementations() {
        for cb in [0, 1, 16, 127, 128, 129, 240, 254, 255] {
            for cr in [0, 1, 16, 127, 128, 129, 240, 254, 255] {
                let (u, v) = ([cb; 129], [cr; 129]);
                let mut expected = [0; 771];
                let mut actual = [0; 771];
                scalar(&y, &u, &v, &mut expected);
                // SAFETY: implementations() only includes supported vector instructions.
                unsafe { row(&y, &u, &v, &mut actual) }
                assert_eq!(actual, expected, "Cb={cb} Cr={cr}");
            }
        }
    }
}
