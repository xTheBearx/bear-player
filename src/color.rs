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

// Colour description indices use H.273. Unspecified streams keep the
// historical limited-range BT.601 path, including SIMD rounding.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Signal {
    pub full: bool,
    pub primaries: usize,
    pub transfer: usize,
    pub matrix: usize,
}
impl Signal {
    pub(crate) fn custom(self) -> bool {
        self.full || matches!(self.matrix, 1 | 9) || matches!(self.transfer, 16 | 18)
    }
    pub(crate) fn rgb(self, data: &[u8], w: usize, h: usize, shift: usize) -> Option<Vec<u8>> {
        self.rgb_sampled(data, w, h, shift, (2, 2))
    }
    pub(crate) fn rgb_sampled(
        self,
        data: &[u8],
        w: usize,
        h: usize,
        shift: usize,
        (dx, dy): (usize, usize),
    ) -> Option<Vec<u8>> {
        let bytes = if shift == 0 { 1 } else { 2 };
        let step = w.div_ceil(dx);
        let size = w * h;
        let chroma = step * h.div_ceil(dy);
        if data.len() != (size + 2 * chroma) * bytes || shift > 4 {
            return None;
        }
        let scale = (1 << shift) as f64;
        let read = |i: usize| {
            if bytes == 1 {
                data[i] as f64
            } else {
                u16::from_le_bytes([data[2 * i], data[2 * i + 1]]) as f64 / scale
            }
        };
        let (kr, kb) = match self.matrix {
            1 => (0.2126, 0.0722),
            9 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1. - kr - kb;
        let hdr = matches!(self.transfer, 16 | 18);
        let (black, yr, cr) = if self.full {
            (0., 256. - 1. / scale, 256. - 1. / scale)
        } else {
            (16., 219., 224.)
        };
        let mut out = Vec::with_capacity(size * 3);
        for i in 0..size {
            let j = size + (i / w / dy) * step + (i % w) / dx;
            let y = (read(i) - black) / yr;
            let u = (read(j) - 128.) / cr;
            let v = (read(j + chroma) - 128.) / cr;
            let r = y + 2. * (1. - kr) * v;
            let b = y + 2. * (1. - kb) * u;
            let g = (y - kr * r - kb * b) / kg;
            let mut rgb = [r, g, b];
            if hdr {
                let lut = if self.transfer == 16 { &*PQ } else { &*HLG };
                let mut linear = rgb.map(|x| lut[(x.clamp(0., 1.) * 4095.).round() as usize]);
                if self.transfer == 18 {
                    let y = linear[0] * kr + linear[1] * kg + linear[2] * kb;
                    let gain = 1000. * y.powf(0.2);
                    linear = linear.map(|x| x * gain);
                }
                let [r, g, b] = linear;
                if self.primaries == 9 || self.matrix == 9 {
                    linear = [
                        1.66049 * r - 0.58764 * g - 0.07285 * b,
                        -0.12455 * r + 1.13290 * g - 0.00835 * b,
                        -0.01815 * r - 0.10058 * g + 1.11873 * b,
                    ]
                }
                // A shared highlight knee keeps channel ratios intact.
                // 203 cd/m² diffuse white maps to 80% linear SDR white.
                let peak = linear.into_iter().fold(0f64, f64::max);
                rgb = linear
                    .map(|v| SRGB[((v / (peak + 50.75)).clamp(0., 1.) * 4095.).round() as usize]);
            }
            out.extend(rgb.map(|v| (v.clamp(0., 1.) * 255.).round() as u8));
        }
        Some(out)
    }
}
use std::sync::LazyLock;
fn transfer(f: impl Fn(f64) -> f64) -> Vec<f64> {
    (0..4096).map(|v| f(v as f64 / 4095.)).collect()
}
static PQ: LazyLock<Vec<f64>> = LazyLock::new(|| {
    transfer(|x| {
        let v = x.powf(32. / 2523.);
        10000.
            * ((v - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * v)).powf(16384. / 2610.)
    })
});
static HLG: LazyLock<Vec<f64>> = LazyLock::new(|| {
    transfer(|v| {
        if v <= 0.5 {
            v * v / 3.
        } else {
            (((v - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.
        }
    })
});
static SRGB: LazyLock<Vec<f64>> = LazyLock::new(|| {
    transfer(|v| {
        if v <= 0.0031308 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    })
});
#[test]
fn transfer_vectors() {
    assert!((PQ[(0.5080784f64 * 4095.).round() as usize] - 100.).abs() < 0.2);
    assert!((HLG[4095] - 1.).abs() < 0.00001);
    let p = Signal {
        matrix: 9,
        primaries: 9,
        transfer: 16,
        full: false,
    };
    let y = [64u16, 509, 723, 940, 512, 512];
    let rgb = p
        .rgb(
            &y.into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>(),
            2,
            2,
            2,
        )
        .unwrap();
    assert_eq!(rgb[0], 0);
    assert!((210..=214).contains(&rgb[3]));
    assert!(rgb[3] < rgb[6] && rgb[6] < rgb[9]);
    assert!(rgb.chunks(3).all(|v| v[0] == v[1] && v[1] == v[2]));
}
