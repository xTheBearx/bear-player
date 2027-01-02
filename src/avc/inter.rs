// Fractional sample interpolation and weighting, ITU-T H.264 section 8.4.2.
use super::sample::{Mid, Sample};

/// Predicted samples of one partition, sixteen per line.
pub type Block<P> = [P; 256];

/// One plane of a reference picture. Fields use every second line.
#[derive(Clone, Copy)]
pub struct Source<'a, P> {
    pub data: &'a [P],
    pub stride: usize,
    pub w: usize,
    pub h: usize,
}
#[inline(always)]
fn tap<M: Mid>([a, b, c, d, e, f]: [M; 6]) -> M {
    a + f + (c + d) * M::of(20) - (b + e) * M::of(5)
}

#[inline(always)]
fn horizontal<P: Sample>(s: &[P], x: usize) -> P::Mid {
    tap([
        s[x].mid(),
        s[x + 1].mid(),
        s[x + 2].mid(),
        s[x + 3].mid(),
        s[x + 4].mid(),
        s[x + 5].mid(),
    ])
}
/// Horizontal half samples.
#[inline(always)]
fn across<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    out: &mut Block<P>,
    max: i32,
) {
    for (o, s) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(s.chunks(stride))
        .take(h)
    {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        let s = &s[..W + 5];
        for (x, v) in o.iter_mut().enumerate() {
            let sample = horizontal(s, x);
            *v = P::clip_mid((sample + P::Mid::of(16)) >> 5, max)
        }
    }
}
/// Vertical half samples. `s` starts two lines above the block.
#[inline(always)]
fn down<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    out: &mut Block<P>,
    max: i32,
) {
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        let line = |i: usize| -> &[P; W] { s[(y + i) * stride..][..W].try_into().unwrap() };
        let l = [line(0), line(1), line(2), line(3), line(4), line(5)];
        for x in 0..W {
            let v = tap([
                l[0][x].mid(),
                l[1][x].mid(),
                l[2][x].mid(),
                l[3][x].mid(),
                l[4][x].mid(),
                l[5][x].mid(),
            ]);
            o[x] = P::clip_mid((v + P::Mid::of(16)) >> 5, max)
        }
    }
}
/// Samples half way in both directions. `s` starts two lines above and two
/// samples before the block.
#[inline(always)]
fn centre<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    out: &mut Block<P>,
    max: i32,
) {
    let mut t = [[P::Mid::default(); W]; 21];
    for (t, s) in t.iter_mut().zip(s.chunks(stride)).take(h + 5) {
        let s = &s[..W + 5];
        for (x, v) in t.iter_mut().enumerate() {
            *v = horizontal(s, x)
        }
    }
    let rows = out.as_chunks_mut::<16>().0.iter_mut();
    for (o, l) in rows.zip(t.windows(6)).take(h) {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        for x in 0..W {
            let v = tap([
                l[0][x].int(),
                l[1][x].int(),
                l[2][x].int(),
                l[3][x].int(),
                l[4][x].int(),
                l[5][x].int(),
            ]);
            o[x] = P::clip((v + 512) >> 10, max)
        }
    }
}
#[inline(always)]
fn whole<P: Sample, const W: usize>(s: &[P], stride: usize, h: usize, out: &mut Block<P>) {
    for (o, s) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(s.chunks(stride))
        .take(h)
    {
        o[..W].copy_from_slice(&s[..W])
    }
}
#[inline(always)]
fn average<P: Sample, const W: usize>(out: &mut Block<P>, other: &Block<P>, h: usize) {
    for (o, s) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(other.as_chunks::<16>().0)
        .take(h)
    {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        for x in 0..W {
            o[x] = o[x].average(s[x])
        }
    }
}
#[inline(always)]
fn quarter<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    (fx, fy): (usize, usize),
    (out, max): (&mut Block<P>, i32),
) {
    // `s` starts two lines above and two samples before the block.
    let mut other = [P::default(); 256];
    let near = 2 * stride + 2;
    match (fx, fy) {
        (0, 0) => return whole::<P, W>(&s[near..], stride, h, out),
        (2, 0) => return across::<P, W>((&s[2 * stride..], stride), h, out, max),
        (0, 2) => return down::<P, W>((&s[2..], stride), h, out, max),
        (2, 2) => return centre::<P, W>((s, stride), h, out, max),
        (_, 0) => {
            across::<P, W>((&s[2 * stride..], stride), h, out, max);
            whole::<P, W>(&s[near + fx / 2..], stride, h, &mut other)
        }
        (0, _) => {
            down::<P, W>((&s[2..], stride), h, out, max);
            whole::<P, W>(&s[near + fy / 2 * stride..], stride, h, &mut other)
        }
        _ => diagonal::<P, W>((s, stride), h, (fx, fy), (out, &mut other, max)),
    }
    average::<P, W>(out, &other, h)
}
#[inline(always)]
fn diagonal<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    (fx, fy): (usize, usize),
    (out, other, max): (&mut Block<P>, &mut Block<P>, i32),
) {
    let row = (&s[(2 + fy / 2) * stride..], stride);
    let col = (&s[2 + fx / 2..], stride);
    if fx == 2 {
        centre::<P, W>((s, stride), h, out, max);
        across::<P, W>(row, h, other, max)
    } else {
        if fy == 2 {
            centre::<P, W>((s, stride), h, out, max)
        } else {
            across::<P, W>(row, h, out, max)
        }
        down::<P, W>(col, h, other, max)
    }
}
/// Fetch a window whose clamped coordinates may lie outside the picture.
fn window<'a, P: Sample>(
    s: &Source<'a, P>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    spare: &'a mut [P; 576],
) -> (&'a [P], usize) {
    if x >= 0 && y >= 0 && x as usize + w <= s.w && y as usize + h <= s.h {
        return (&s.data[y as usize * s.stride + x as usize..], s.stride);
    }
    extend_edges(s, (x, y), (w, h), spare.as_chunks_mut::<24>().0);
    (&spare[..], 24)
}

fn extend_edges<P: Sample, const W: usize>(
    s: &Source<P>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    out: &mut [[P; W]],
) {
    for (i, line) in out.iter_mut().take(h).enumerate() {
        let row = (y as i64 + i as i64).clamp(0, s.h as i64 - 1) as usize * s.stride;
        let row = &s.data[row..row + s.w];
        for (j, v) in line[..w].iter_mut().enumerate() {
            *v = row[(x as i64 + j as i64).clamp(0, s.w as i64 - 1) as usize]
        }
    }
}

/// Whole samples need neither the filter border nor an interpolation buffer.
#[inline(always)]
fn integer<P: Sample>(
    s: &Source<P>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    out: &mut Block<P>,
) {
    if x < 0 || y < 0 || x as usize + w > s.w || y as usize + h > s.h {
        return extend_edges(s, (x, y), (w, h), out.as_chunks_mut::<16>().0);
    }
    let src = &s.data[y as usize * s.stride + x as usize..];
    match w {
        16 => whole::<P, 16>(src, s.stride, h, out),
        8 => whole::<P, 8>(src, s.stride, h, out),
        4 => whole::<P, 4>(src, s.stride, h, out),
        _ => whole::<P, 2>(src, s.stride, h, out),
    }
}
/// Luma prediction. `x` and `y` are in quarter samples.
#[inline(always)]
fn luma_any<P: Sample>(
    s: &Source<P>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    (out, max): (&mut Block<P>, i32),
) {
    if (x | y) & 3 == 0 {
        return integer(s, (x >> 2, y >> 2), (w, h), out);
    }
    let mut spare = [P::default(); 576];
    let (data, stride) = window(s, ((x >> 2) - 2, (y >> 2) - 2), (w + 5, h + 5), &mut spare);
    let part = ((x & 3) as usize, (y & 3) as usize);
    match w {
        16 => quarter::<P, 16>((data, stride), h, part, (out, max)),
        8 => quarter::<P, 8>((data, stride), h, part, (out, max)),
        _ => quarter::<P, 4>((data, stride), h, part, (out, max)),
    }
}
#[inline(always)]
fn bilinear<P: Sample, const W: usize>(
    (s, stride): (&[P], usize),
    h: usize,
    (fx, fy): (i32, i32),
    out: &mut Block<P>,
) {
    let k = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy].map(P::Mid::of);
    let mut lines = s.chunks(stride);
    let mut a = &lines.next().unwrap()[..W + 1];
    let rows = out.as_chunks_mut::<16>().0.iter_mut().take(h);
    for (o, b) in rows.zip(lines) {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        let b = &b[..W + 1];
        for x in 0..W {
            let v = a[x].mid() * k[0]
                + a[x + 1].mid() * k[1]
                + b[x].mid() * k[2]
                + b[x + 1].mid() * k[3];
            o[x] = P::clip_mid((v + P::Mid::of(32)) >> 6, i32::MAX)
        }
        a = b
    }
}
/// Form eight adjacent pairs using only the nine samples in the window.
/// A field or the last row of a picture need not have any padding.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn pairs<P: Sample>(row: &[P]) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::{_mm_cvtsi64_si128, _mm_unpacklo_epi8};
    let row = &row[..9];
    let bytes = |x: usize| i64::from_le_bytes(std::array::from_fn(|i| row[x + i].int() as u8));
    // SAFETY: SSE2 is part of x86-64.
    unsafe { _mm_unpacklo_epi8(_mm_cvtsi64_si128(bytes(0)), _mm_cvtsi64_si128(bytes(1))) }
}

/// Each pair of bytes contributes to one signed 16-bit sum. All four
/// coefficients are nonnegative and sum to 64, so even 255 * 64 + 32 fits.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
fn bilinear_bytes<P: Sample>(
    (src, stride): (&[P], usize),
    h: usize,
    (fx, fy): (i32, i32),
    out: &mut Block<P>,
) {
    use std::arch::x86_64::*;
    let weights = |y: i32| _mm_set1_epi16((((8 - fx) * y) | ((fx * y) << 8)) as i16);
    let (top, bottom) = (weights(8 - fy), weights(fy));
    let mut rows = src.chunks(stride);
    let mut a = pairs(rows.next().unwrap());
    for (dest, row) in out.as_chunks_mut::<16>().0.iter_mut().take(h).zip(rows) {
        let b = pairs(row);
        let sum = _mm_add_epi16(_mm_maddubs_epi16(a, top), _mm_maddubs_epi16(b, bottom));
        let v = _mm_srli_epi16::<6>(_mm_add_epi16(sum, _mm_set1_epi16(32)));
        let bytes = _mm_cvtsi128_si64(_mm_packus_epi16(v, v)).to_le_bytes();
        dest[..8].copy_from_slice(&bytes.map(|x| P::clip(x as i32, 255)));
        a = b;
    }
}

/// Chroma prediction. The position is in eighths of a sample.
#[inline(always)]
fn chroma_any<P: Sample>(
    s: &Source<P>,
    (x, y): (i32, i32),
    (w, h): (usize, usize),
    out: &mut Block<P>,
) {
    if (x | y) & 7 == 0 {
        return integer(s, (x >> 3, y >> 3), (w, h), out);
    }
    let mut spare = [P::default(); 576];
    let (data, stride) = window(s, (x >> 3, y >> 3), (w + 1, h + 1), &mut spare);
    #[cfg(target_arch = "x86_64")]
    if w == 8
        && std::any::TypeId::of::<P>() == std::any::TypeId::of::<u8>()
        && std::arch::is_x86_feature_detected!("ssse3")
    {
        // SAFETY: SSSE3 was detected. Wider samples keep their original precision below.
        return unsafe { bilinear_bytes((data, stride), h, (x & 7, y & 7), out) };
    }
    match w {
        8 => bilinear::<P, 8>((data, stride), h, (x & 7, y & 7), out),
        4 => bilinear::<P, 4>((data, stride), h, (x & 7, y & 7), out),
        _ => bilinear::<P, 2>((data, stride), h, (x & 7, y & 7), out),
    }
}
/// Rounding average of two predictions.
#[inline(always)]
fn both_any<P: Sample>(a: &mut Block<P>, b: &Block<P>, w: usize, h: usize) {
    match w {
        16 => average::<P, 16>(a, b, h),
        8 => average::<P, 8>(a, b, h),
        4 => average::<P, 4>(a, b, h),
        _ => average::<P, 2>(a, b, h),
    }
}
/// Weighting of one prediction: factor, shift and offset.
#[inline(always)]
fn single_any<P: Sample>(
    a: &mut Block<P>,
    (w, h): (usize, usize),
    (gain, shift, offset): (i32, u32, i32),
    max: i32,
) {
    let round = (1 << shift) >> 1;
    for line in a.as_chunks_mut::<16>().0.iter_mut().take(h) {
        for p in &mut line[..w] {
            *p = P::clip(((p.int() * gain + round) >> shift) + offset, max)
        }
    }
}
/// Weighting of two predictions with a common shift and offset.
#[inline(always)]
fn double_any<P: Sample>(
    (a, b): (&mut Block<P>, &Block<P>),
    (w, h): (usize, usize),
    (first, second, shift, offset): (i32, i32, u32, i32),
    max: i32,
) {
    for (line, other) in a
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(b.as_chunks::<16>().0)
        .take(h)
    {
        for (p, q) in line[..w].iter_mut().zip(other) {
            let v = p.int() * first + q.int() * second + (1 << shift);
            *p = P::clip((v >> (shift + 1)) + offset, max)
        }
    }
}

/// Whether the wider vector code can run. It computes the same values.
#[cfg(target_arch = "x86_64")]
pub fn wide() -> bool {
    std::arch::is_x86_feature_detected!("avx2")
}
// Compile a function for AVX2 as well and choose at run time.
macro_rules! versions {
    ($(#[$doc:meta])* $name:ident, $body:ident, $fast:ident, ($($arg:ident: $kind:ty),*)) => {
        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx2")]
        fn $fast<P: Sample>($($arg: $kind),*) {
            $body($($arg),*)
        }
        $(#[$doc])*
        pub fn $name<P: Sample>($($arg: $kind),*) {
            #[cfg(target_arch = "x86_64")]
            if wide() {
                // SAFETY: the processor supports AVX2.
                return unsafe { $fast($($arg),*) };
            }
            $body($($arg),*)
        }
    };
}
versions!(luma, luma_any, luma_wide,

(s:&Source<P>,pos:(i32,i32),size:(usize,usize),target:(&mut Block<P>,i32)));
versions!(chroma, chroma_any, chroma_wide,
(s:&Source<P>,pos:(i32,i32),size:(usize,usize),out:&mut Block<P>));
versions!(both, both_any, both_wide, (a: &mut Block<P>, b: &Block<P>, w: usize, h: usize));
versions!(single, single_any, single_wide,
    (a: &mut Block<P>,
    size: (usize, usize), by: (i32, u32, i32), max: i32));
versions!(double, double_any, double_wide,
(pair:(&mut Block<P>,&Block<P>),    size: (usize, usize), by: (i32, i32, u32, i32), max: i32));

#[cfg(test)]
mod tests;
