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
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct Signal {
    pub full: bool,
    pub primaries: usize,
    pub transfer: usize,
    pub matrix: usize,
}
/// Sample layout of a decoded picture. Planes are stored one after another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Chroma {
    Mono,
    #[default]
    C420,
    C422,
    C440,
    C411,
    C410,
    C444,
    /// Green, blue and red planes at full resolution.
    Rgb,
}
impl Chroma {
    /// Horizontal and vertical chroma divisors, or None without chroma.
    pub(crate) fn factors(self) -> Option<(usize, usize)> {
        match self {
            Self::Mono => None,
            Self::C420 => Some((2, 2)),
            Self::C422 => Some((2, 1)),
            Self::C440 => Some((1, 2)),
            Self::C411 => Some((4, 1)),
            Self::C410 => Some((4, 4)),
            Self::C444 | Self::Rgb => Some((1, 1)),
        }
    }
    pub(crate) fn samples(self, w: usize, h: usize) -> usize {
        w * h
            + self
                .factors()
                .map_or(0, |(x, y)| 2 * w.div_ceil(x) * h.div_ceil(y))
    }
}
/// What a graphics card can do with colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Card {
    #[default]
    Nothing,
    /// Ordinary video, see `Basic`.
    Fixed,
    /// Everything, with a program.
    Any,
}
/// Colours of 4:2:0 pictures with 8 bits that every card can convert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basic {
    /// BT.601 with limited range.
    Standard,
    /// BT.709 with limited range.
    High,
    /// BT.601 with full range.
    Full,
}
/// How a picture is stored that is not converted to RGB. A tag behind the
/// samples tells it apart from RGB and keeps this together with the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Planes {
    depth: usize,
    chroma: Chroma,
    signal: Signal,
    /// Width and height are even.
    even: bool,
}
/// Length of the tag.
const TAG: usize = 8;
/// What a program needs to know to show planes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Recipe {
    /// Red, green and blue, each as weights of the three planes and a
    /// constant. Samples and colours reach from 0 to 1.
    pub rows: [[f32; 4]; 3],
    /// 0 for standard range, 1 for PQ and 2 for HLG.
    pub transfer: f32,
    /// Primaries of BT.2020 become those of BT.709.
    pub wide: bool,
    /// Weights of the colours in the luma.
    pub luma: [f32; 3],
}
impl Planes {
    pub(crate) fn new(
        depth: usize,
        chroma: Chroma,
        signal: Signal,
        (w, h): (usize, usize),
    ) -> Self {
        Self {
            depth,
            chroma,
            signal,
            even: w % 2 == 0 && h % 2 == 0,
        }
    }
    /// Whether a card of this kind can show it.
    pub(crate) fn fits(self, card: Card) -> bool {
        match card {
            Card::Nothing => false,
            Card::Fixed => self.basic().is_some(),
            Card::Any => (8..=16).contains(&self.depth),
        }
    }
    /// The picture with its tag, unless that could be taken for RGB.
    pub(crate) fn pack(self, data: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let s = self.signal;
        let tag = [
            self.depth,
            self.chroma as usize,
            s.full as usize,
            s.primaries,
            s.transfer,
            s.matrix,
            0,
            0,
        ];
        let tag = tag.map(|v| u8::try_from(v).ok());
        let size = data.len() + TAG;
        if data.len() != self.bytes(w, h) || size == w * h * 3 || tag.contains(&None) {
            return None;
        }
        let mut out = Vec::with_capacity(size);
        out.extend_from_slice(data);
        out.extend(tag.iter().flatten());
        Some(out)
    }
    /// How a picture is stored, or None for RGB.
    pub fn read(picture: &[u8], w: usize, h: usize) -> Option<Self> {
        if picture.len() == w * h * 3 {
            return None;
        }
        let tag = picture.last_chunk::<TAG>()?.map(usize::from);
        use Chroma::*;
        let list = [Mono, C420, C422, C440, C411, C410, C444, Rgb];
        let own = Self {
            depth: tag[0],
            chroma: *list.get(tag[1])?,
            signal: Signal {
                full: tag[2] == 1,
                primaries: tag[3],
                transfer: tag[4],
                matrix: tag[5],
            },
            even: w % 2 == 0 && h % 2 == 0,
        };
        (picture.len() == own.bytes(w, h) + TAG).then_some(own)
    }
    fn bytes(self, w: usize, h: usize) -> usize {
        self.chroma.samples(w, h) * self.sample()
    }
    /// Bytes of a sample. Two are in little-endian order.
    pub fn sample(self) -> usize {
        if self.depth == 8 { 1 } else { 2 }
    }
    /// Place, width and height of each plane. There is only one without
    /// colours.
    pub fn list(self, w: usize, h: usize) -> Vec<(usize, usize, usize)> {
        let mut out = vec![(0, w, h)];
        if let Some((x, y)) = self.chroma.factors() {
            let (cw, ch) = (w.div_ceil(x), h.div_ceil(y));
            let n = self.sample();
            out.extend([w * h, w * h + cw * ch].map(|at| (at * n, cw, ch)))
        }
        out
    }
    /// Pixels a sample of the colours covers, across and down.
    pub fn factors(self) -> (usize, usize) {
        self.chroma.factors().unwrap_or((1, 1))
    }
    /// Convert a picture as if it had been decoded to RGB.
    pub fn rgb(self, picture: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
        let data = picture.get(..self.bytes(w, h))?;
        self.signal.convert(data, w, h, self.depth, self.chroma)
    }
    /// The colours, if every card can convert them. SDL has no odd sizes.
    pub fn basic(self) -> Option<Basic> {
        let s = self.signal;
        let plain = self.depth == 8 && self.chroma == Chroma::C420 && self.even;
        if !plain || matches!(s.transfer, 16 | 18) {
            return None;
        }
        match (s.matrix, s.full) {
            (4 | 7..=10, _) | (1, true) => None,
            (1, false) => Some(Basic::High),
            (_, false) => Some(Basic::Standard),
            (_, true) => Some(Basic::Full),
        }
    }
    pub fn recipe(self) -> Recipe {
        let s = self.signal;
        let m = s.mixing(self.depth);
        // Samples as the card sees them, and colours up to 1 in place of 255.
        let unit = if self.depth == 8 { 255. } else { 65535. } / 255.;
        let gain = m.gain * unit;
        let rows = if self.chroma == Chroma::Rgb {
            // The planes are green, blue and red.
            let low = -m.black * m.gain / 255.;
            [
                [0., 0., gain, low],
                [gain, 0., 0., low],
                [0., gain, 0., low],
            ]
        } else {
            let colours = self.chroma != Chroma::Mono;
            m.weights.map(|[u, v]| {
                let [u, v] = if colours { [u, v] } else { [0.; 2] };
                let low = -(m.black * m.gain + m.half * (u + v)) / 255.;
                [gain, u * unit, v * unit, low]
            })
        };
        Recipe {
            rows,
            transfer: match s.transfer {
                16 => 1.,
                18 => 2.,
                _ => 0.,
            },
            wide: s.wide(),
            luma: m.luma,
        }
    }
}
/// Numbers for the conversion of samples to colours up to 255.
struct Mixing {
    black: f32,
    half: f32,
    gain: f32,
    /// Weights of Cb and Cr in each output channel.
    weights: [[f32; 2]; 3],
    /// Shares of the colours in the luma.
    luma: [f32; 3],
}
impl Signal {
    fn wide(self) -> bool {
        self.primaries == 9 || self.matrix == 9
    }
    #[inline(always)]
    fn mixing(self, depth: usize) -> Mixing {
        let scale = (1u32 << (depth - 8)) as f32;
        let top = ((1u32 << depth) - 1) as f32;
        let (kr, kb) = match self.matrix {
            1 => (0.2126, 0.0722),
            4 => (0.30, 0.11),
            7 => (0.212, 0.087),
            9 | 10 => (0.2627, 0.0593),
            _ => (0.299, 0.114),
        };
        let kg = 1. - kr - kb;
        let (black, yr, cr) = if self.full {
            (0., top, top)
        } else {
            (16. * scale, 219. * scale, 224. * scale)
        };
        let (gain, tint) = (255. / yr, 255. / cr);
        let weights = if self.matrix == 8 {
            [[-1., 1.], [1., 0.], [-1., -1.]]
        } else {
            [
                [0., 2. * (1. - kr)],
                [-2. * kb * (1. - kb) / kg, -2. * kr * (1. - kr) / kg],
                [2. * (1. - kb), 0.],
            ]
        }
        .map(|v: [f32; 2]| v.map(|x| x * tint));
        Mixing {
            black,
            half: 128. * scale,
            gain,
            weights,
            luma: [kr, kg, kb],
        }
    }
    pub(crate) fn custom(self) -> bool {
        self.full
            || matches!(self.matrix, 1 | 4 | 7 | 8 | 9 | 10)
            || matches!(self.transfer, 16 | 18)
    }
    #[cfg(test)]
    pub(crate) fn rgb(self, data: &[u8], w: usize, h: usize, shift: usize) -> Option<Vec<u8>> {
        self.convert(data, w, h, 8 + shift, Chroma::C420)
    }
    /// Convert a planar picture to interleaved 8-bit RGB. Samples deeper than
    /// eight bits are little-endian 16-bit words.
    pub(crate) fn convert(
        self,
        data: &[u8],
        w: usize,
        h: usize,
        depth: usize,
        chroma: Chroma,
    ) -> Option<Vec<u8>> {
        let bytes = if depth == 8 { 1 } else { 2 };
        if !(8..=16).contains(&depth) || w == 0 || data.len() != chroma.samples(w, h) * bytes {
            return None;
        }
        if depth == 8 && !self.custom() && chroma == Chroma::C420 {
            return Some(rgb420(data, w, h));
        }
        let mut out = vec![0; w * h * 3];
        let threads = if w * h < 1 << 19 {
            1
        } else {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
        };
        let part = h.div_ceil(threads);
        std::thread::scope(|scope| {
            for (i, rows) in out.chunks_mut(part * w * 3).enumerate() {
                let mut work = move || self.rows(data, (w, h), depth, chroma, i * part, rows);
                if threads == 1 {
                    work()
                } else {
                    scope.spawn(work);
                }
            }
        });
        Some(out)
    }
    fn rows(
        self,
        data: &[u8],
        size: (usize, usize),
        depth: usize,
        chroma: Chroma,
        first: usize,
        out: &mut [u8],
    ) {
        #[cfg(target_arch = "x86_64")]
        {
            #[target_feature(enable = "avx2")]
            fn wide(
                s: Signal,
                data: &[u8],
                size: (usize, usize),
                depth: usize,
                chroma: Chroma,
                first: usize,
                out: &mut [u8],
            ) {
                s.lines(data, size, depth, chroma, first, out)
            }
            if is_x86_feature_detected!("avx2") {
                // SAFETY: the processor supports AVX2.
                return unsafe { wide(self, data, size, depth, chroma, first, out) };
            }
        }
        self.lines(data, size, depth, chroma, first, out)
    }
    // A clamp would keep what is no number.
    #[allow(clippy::too_many_arguments, clippy::manual_clamp)]
    #[inline(always)]
    fn lines(
        self,
        data: &[u8],
        (w, h): (usize, usize),
        depth: usize,
        chroma: Chroma,
        first: usize,
        out: &mut [u8],
    ) {
        let bytes = if depth == 8 { 1 } else { 2 };
        let factors = chroma.factors();
        let Mixing {
            black,
            half,
            gain,
            weights,
            luma,
        } = self.mixing(depth);
        let load = |at: usize, step: usize, line: &mut [f32], bias: f32| {
            let words = data[bytes * at..].as_chunks::<2>().0;
            let words = words.iter().map(|&b| u16::from_le_bytes(b) as f32 - bias);
            if bytes == 2 {
                spread(line, step, words)
            } else {
                spread(line, step, data[at..].iter().map(|&b| b as f32 - bias))
            }
        };
        let hdr = matches!(self.transfer, 16 | 18);
        let mut lines = [vec![0f32; w], vec![0f32; w], vec![0f32; w]];
        let mut levels = [vec![0u8; w], vec![0; w], vec![0; w]];
        for (i, pixels) in out.chunks_exact_mut(w * 3).enumerate() {
            let y = first + i;
            let [a, b, c] = &mut lines;
            if chroma == Chroma::Rgb {
                let levels = if self.full { 0. } else { black };
                load(w * (2 * h + y), 1, a, levels);
                load(w * y, 1, b, levels);
                load(w * (h + y), 1, c, levels);
                for v in [&mut *a, &mut *b, &mut *c] {
                    for v in v {
                        *v *= gain
                    }
                }
            } else {
                load(w * y, 1, a, black);
                if let Some((dx, dy)) = factors {
                    let step = w.div_ceil(dx);
                    let at = w * h + y / dy * step;
                    load(at, dx, b, half);
                    load(at + step * h.div_ceil(dy), dx, c, half);
                } else {
                    b.fill(0.);
                    c.fill(0.);
                }
                for ((a, b), c) in a.iter_mut().zip(b.iter_mut()).zip(c.iter_mut()) {
                    let y = *a * gain;
                    let (u, v) = (*b, *c);
                    *a = y + weights[0][0] * u + weights[0][1] * v;
                    *b = y + weights[1][0] * u + weights[1][1] * v;
                    *c = y + weights[2][0] * u + weights[2][1] * v;
                }
            }
            if hdr {
                self.tone(&mut lines, luma);
            }
            for (o, v) in levels.iter_mut().zip(&lines) {
                for (o, v) in o.iter_mut().zip(v) {
                    // SAFETY: the limits also replace what is no number.
                    *o = unsafe { (v + 0.5).max(0.).min(255.).to_int_unchecked::<i32>() } as u8
                }
            }
            let [a, b, c] = &levels;
            for (((p, a), b), c) in pixels
                .as_chunks_mut::<3>()
                .0
                .iter_mut()
                .zip(a)
                .zip(b)
                .zip(c)
            {
                *p = [*a, *b, *c]
            }
        }
    }
    fn tone(self, lines: &mut [Vec<f32>; 3], weights: [f32; 3]) {
        let lut = if self.transfer == 16 { &*PQ } else { &*HLG };
        let wide = self.wide();
        let [a, b, c] = lines;
        for ((a, b), c) in a.iter_mut().zip(b).zip(c) {
            let mut linear =
                [*a, *b, *c].map(|x| lut[(x.clamp(0., 255.) * (4095. / 255.) + 0.5) as usize]);
            if self.transfer == 18 {
                let y: f32 = linear.iter().zip(weights).map(|(v, k)| v * k).sum();
                let gain = GAIN[(y.clamp(0., 1.) * 4095. + 0.5) as usize];
                linear = linear.map(|x| x * gain);
            }
            let [r, g, bl] = linear;
            if wide {
                linear = [
                    1.66049 * r - 0.58764 * g - 0.07285 * bl,
                    -0.12455 * r + 1.13290 * g - 0.00835 * bl,
                    -0.01815 * r - 0.10058 * g + 1.11873 * bl,
                ]
            }
            // A shared highlight knee keeps channel ratios intact.
            // 203 cd/m² diffuse white maps to 80% linear SDR white.
            let peak = linear.into_iter().fold(0f32, f32::max);
            [*a, *b, *c] = linear
                .map(|v| SRGB[((v / (peak + 50.75)).clamp(0., 1.) * 4095. + 0.5) as usize] * 255.);
        }
    }
}
/// Fill a line with samples that each cover `step` pixels.
#[inline(always)]
fn spread(line: &mut [f32], step: usize, samples: impl Iterator<Item = f32>) {
    match step {
        1 => line.iter_mut().zip(samples).for_each(|(v, s)| *v = s),
        2 => {
            // The last sample of an odd width covers one pixel.
            let (pairs, last) = line.as_chunks_mut::<2>();
            let mut samples = samples;
            pairs
                .iter_mut()
                .zip(&mut samples)
                .for_each(|(v, s)| *v = [s; 2]);
            if let [v] = last {
                *v = samples.next().unwrap_or(0.)
            }
        }
        _ => line
            .chunks_mut(step)
            .zip(samples)
            .for_each(|(v, s)| v.fill(s)),
    }
}
/// Bilinear scaling of interleaved RGB, for streams that change their size.
pub(crate) fn resize(rgb: &[u8], (w, h): (usize, usize), (tw, th): (usize, usize)) -> Vec<u8> {
    let place = |i: usize, from: usize, to: usize| {
        let at = ((2 * i + 1) * from * 128 / to).saturating_sub(128);
        let a = (at >> 8).min(from - 1);
        (a, (a + 1).min(from - 1), at & 255)
    };
    let columns: Vec<_> = (0..tw).map(|x| place(x, w, tw)).collect();
    let mut out = Vec::with_capacity(tw * th * 3);
    for y in 0..th {
        let (a, b, v) = place(y, h, th);
        let (a, b) = (&rgb[a * w * 3..][..w * 3], &rgb[b * w * 3..][..w * 3]);
        for &(l, r, u) in &columns {
            for c in 0..3 {
                let mix =
                    |row: &[u8]| row[3 * l + c] as usize * (256 - u) + row[3 * r + c] as usize * u;
                out.push(((mix(a) * (256 - v) + mix(b) * v + (1 << 15)) >> 16) as u8)
            }
        }
    }
    out
}
#[test]
fn resizing_keeps_flat_areas_and_edges() {
    let rgb: Vec<u8> = (0..4 * 2)
        .flat_map(|i| [i as u8 % 4 * 80, 7, 255])
        .collect();
    assert_eq!(resize(&rgb, (4, 2), (4, 2)), rgb);
    let big = resize(&rgb, (4, 2), (9, 5));
    assert!(big.chunks(3).all(|p| p[1] == 7 && p[2] == 255));
    assert_eq!((big[0], big[8 * 3]), (0, 240));
}
use std::sync::LazyLock;
fn transfer(f: impl Fn(f64) -> f64) -> Vec<f32> {
    (0..4096).map(|v| f(v as f64 / 4095.) as f32).collect()
}
static PQ: LazyLock<Vec<f32>> = LazyLock::new(|| {
    transfer(|x| {
        let v = x.powf(32. / 2523.);
        10000.
            * ((v - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * v)).powf(16384. / 2610.)
    })
});
// The HLG reference display applies a system gamma of 1.2 at 1000 cd/m².
static GAIN: LazyLock<Vec<f32>> = LazyLock::new(|| transfer(|y| 1000. * y.powf(0.2)));
static HLG: LazyLock<Vec<f32>> = LazyLock::new(|| {
    transfer(|v| {
        if v <= 0.5 {
            v * v / 3.
        } else {
            (((v - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.
        }
    })
});
static SRGB: LazyLock<Vec<f32>> = LazyLock::new(|| {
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
