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
fn tap<M: Mid>(a: M, b: M, c: M, d: M, e: M, f: M) -> M {
    a + f + (c + d) * M::of(20) - (b + e) * M::of(5)
}
/// Horizontal half samples.
#[inline(always)]
fn across<P: Sample, const W: usize>(
    s: &[P],
    stride: usize,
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
        for x in 0..W {
            let v = tap(
                s[x].mid(),
                s[x + 1].mid(),
                s[x + 2].mid(),
                s[x + 3].mid(),
                s[x + 4].mid(),
                s[x + 5].mid(),
            );
            o[x] = P::clip_mid((v + P::Mid::of(16)) >> 5, max)
        }
    }
}
/// Vertical half samples. `s` starts two lines above the block.
#[inline(always)]
fn down<P: Sample, const W: usize>(s: &[P], stride: usize, h: usize, out: &mut Block<P>, max: i32) {
    for (y, o) in out.as_chunks_mut::<16>().0.iter_mut().take(h).enumerate() {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        let line = |i: usize| -> &[P; W] { s[(y + i) * stride..][..W].try_into().unwrap() };
        let l = [line(0), line(1), line(2), line(3), line(4), line(5)];
        for x in 0..W {
            let v = tap(
                l[0][x].mid(),
                l[1][x].mid(),
                l[2][x].mid(),
                l[3][x].mid(),
                l[4][x].mid(),
                l[5][x].mid(),
            );
            o[x] = P::clip_mid((v + P::Mid::of(16)) >> 5, max)
        }
    }
}
/// Samples half way in both directions. `s` starts two lines above and two
/// samples before the block.
#[inline(always)]
fn centre<P: Sample, const W: usize>(
    s: &[P],
    stride: usize,
    h: usize,
    out: &mut Block<P>,
    max: i32,
) {
    let mut t = [[P::Mid::default(); W]; 21];
    for (t, s) in t.iter_mut().zip(s.chunks(stride)).take(h + 5) {
        let s = &s[..W + 5];
        for x in 0..W {
            t[x] = tap(
                s[x].mid(),
                s[x + 1].mid(),
                s[x + 2].mid(),
                s[x + 3].mid(),
                s[x + 4].mid(),
                s[x + 5].mid(),
            )
        }
    }
    for (o, l) in out
        .as_chunks_mut::<16>()
        .0
        .iter_mut()
        .zip(t.windows(6))
        .take(h)
    {
        let o: &mut [P; W] = (&mut o[..W]).try_into().unwrap();
        for x in 0..W {
            let v = tap(
                l[0][x].int(),
                l[1][x].int(),
                l[2][x].int(),
                l[3][x].int(),
                l[4][x].int(),
                l[5][x].int(),
            );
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
    s: &[P],
    stride: usize,
    h: usize,
    (fx, fy): (usize, usize),
    out: &mut Block<P>,
    max: i32,
) {
    // `s` starts two lines above and two samples before the block.
    let mut other = [P::default(); 256];
    let near = 2 * stride + 2;
    match (fx, fy) {
        (0, 0) => return whole::<P, W>(&s[near..], stride, h, out),
        (_, 0) => {
            across::<P, W>(&s[2 * stride..], stride, h, out, max);
            if fx == 2 {
                return;
            }
            whole::<P, W>(&s[near + fx / 2..], stride, h, &mut other)
        }
        (0, _) => {
            down::<P, W>(&s[2..], stride, h, out, max);
            if fy == 2 {
                return;
            }
            whole::<P, W>(&s[near + fy / 2 * stride..], stride, h, &mut other)
        }
        (2, _) => {
            centre::<P, W>(s, stride, h, out, max);
            if fy == 2 {
                return;
            }
            across::<P, W>(&s[(2 + fy / 2) * stride..], stride, h, &mut other, max)
        }
        (_, 2) => {
            centre::<P, W>(s, stride, h, out, max);
            down::<P, W>(&s[2 + fx / 2..], stride, h, &mut other, max)
        }
        _ => {
            across::<P, W>(&s[(2 + fy / 2) * stride..], stride, h, out, max);
            down::<P, W>(&s[2 + fx / 2..], stride, h, &mut other, max)
        }
    }
    average::<P, W>(out, &other, h)
}
/// Fetch a window whose clamped coordinates may lie outside the picture.
fn window<'a, P: Sample>(
    s: &Source<'a, P>,
    x: i32,
    y: i32,
    (w, h): (usize, usize),
    spare: &'a mut [P; 576],
) -> (&'a [P], usize) {
    if x >= 0 && y >= 0 && x as usize + w <= s.w && y as usize + h <= s.h {
        return (&s.data[y as usize * s.stride + x as usize..], s.stride);
    }
    for (i, line) in spare.as_chunks_mut::<24>().0.iter_mut().take(h).enumerate() {
        let row = (y as i64 + i as i64).clamp(0, s.h as i64 - 1) as usize * s.stride;
        let row = &s.data[row..row + s.w];
        for (j, v) in line[..w].iter_mut().enumerate() {
            *v = row[(x as i64 + j as i64).clamp(0, s.w as i64 - 1) as usize]
        }
    }
    (&spare[..], 24)
}
/// Luma prediction. `x` and `y` are in quarter samples.
#[inline(always)]
fn luma_any<P: Sample>(
    s: &Source<P>,
    x: i32,
    y: i32,
    (w, h): (usize, usize),
    out: &mut Block<P>,
    max: i32,
) {
    let mut spare = [P::default(); 576];
    let (data, stride) = window(s, (x >> 2) - 2, (y >> 2) - 2, (w + 5, h + 5), &mut spare);
    let part = ((x & 3) as usize, (y & 3) as usize);
    match w {
        16 => quarter::<P, 16>(data, stride, h, part, out, max),
        8 => quarter::<P, 8>(data, stride, h, part, out, max),
        _ => quarter::<P, 4>(data, stride, h, part, out, max),
    }
}
#[inline(always)]
fn bilinear<P: Sample, const W: usize>(
    s: &[P],
    stride: usize,
    h: usize,
    (fx, fy): (i32, i32),
    out: &mut Block<P>,
) {
    let k = [(8 - fx) * (8 - fy), fx * (8 - fy), (8 - fx) * fy, fx * fy].map(P::Mid::of);
    if fx | fy == 0 {
        return whole::<P, W>(s, stride, h, out);
    }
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
/// Chroma prediction. The position is in eighths of a sample.
#[inline(always)]
fn chroma_any<P: Sample>(
    s: &Source<P>,
    x: i32,
    y: i32,
    (w, h): (usize, usize),
    out: &mut Block<P>,
) {
    let mut spare = [P::default(); 576];
    let (data, stride) = window(s, x >> 3, y >> 3, (w + 1, h + 1), &mut spare);
    match w {
        8 => bilinear::<P, 8>(data, stride, h, (x & 7, y & 7), out),
        4 => bilinear::<P, 4>(data, stride, h, (x & 7, y & 7), out),
        _ => bilinear::<P, 2>(data, stride, h, (x & 7, y & 7), out),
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
    a: &mut Block<P>,
    b: &Block<P>,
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
    (s: &Source<P>, x: i32, y: i32,
    size: (usize, usize), out: &mut Block<P>, max: i32));
versions!(chroma, chroma_any, chroma_wide,
    (s: &Source<P>, x: i32, y: i32,
    size: (usize, usize), out: &mut Block<P>));
versions!(both, both_any, both_wide, (a: &mut Block<P>, b: &Block<P>, w: usize, h: usize));
versions!(single, single_any, single_wide,
    (a: &mut Block<P>,
    size: (usize, usize), by: (i32, u32, i32), max: i32));
versions!(double, double_any, double_wide,
    (a: &mut Block<P>, b: &Block<P>,
    size: (usize, usize), by: (i32, i32, u32, i32), max: i32));

#[test]
fn literal_interpolation() {
    // Compare with the formulas of the standard, inside and across borders.
    let data: Vec<u8> = (0..32usize * 32)
        .map(|i| (i * i * 37 % 251 + i % 5) as u8)
        .collect();
    let s = Source {
        data: &data,
        stride: 32,
        w: 32,
        h: 32,
    };
    let at = |x: i32, y: i32| data[(y.clamp(0, 31) * 32 + x.clamp(0, 31)) as usize] as i32;
    let row = |x: i32, y: i32| {
        at(x - 2, y) + at(x + 3, y) - 5 * (at(x - 1, y) + at(x + 2, y))
            + 20 * (at(x, y) + at(x + 1, y))
    };
    let col = |x: i32, y: i32| {
        at(x, y - 2) + at(x, y + 3) - 5 * (at(x, y - 1) + at(x, y + 2))
            + 20 * (at(x, y) + at(x, y + 1))
    };
    let c5 = |v: i32| ((v + 16) >> 5).clamp(0, 255);
    for (px, py) in [(10, 9), (-9, 27), (29, -3)] {
        for f in 0..16 {
            let (fx, fy) = (f % 4, f / 4);
            for size in [(16, 16), (8, 4), (4, 8)] {
                let mut out = [0; 256];
                luma(&s, px * 4 + fx, py * 4 + fy, size, &mut out, 255);
                for y in 0..size.1 as i32 {
                    for x in 0..size.0 as i32 {
                        let (i, j) = (px + x, py + y);
                        let (g, b, h) = (at(i, j), c5(row(i, j)), c5(col(i, j)));
                        let (m, s) = (c5(col(i + 1, j)), c5(row(i, j + 1)));
                        let c = row(i, j - 2) + row(i, j + 3) - 5 * (row(i, j - 1) + row(i, j + 2))
                            + 20 * (row(i, j) + row(i, j + 1));
                        let c = ((c + 512) >> 10).clamp(0, 255);
                        let two = |a: i32, b: i32| (a + b + 1) >> 1;
                        let want = match (fx, fy) {
                            (0, 0) => g,
                            (1, 0) => two(g, b),
                            (2, 0) => b,
                            (3, 0) => two(b, at(i + 1, j)),
                            (0, 1) => two(g, h),
                            (0, 2) => h,
                            (0, 3) => two(h, at(i, j + 1)),
                            (2, 1) => two(b, c),
                            (2, 2) => c,
                            (2, 3) => two(c, s),
                            (1, 2) => two(h, c),
                            (3, 2) => two(c, m),
                            (1, 1) => two(b, h),
                            (3, 1) => two(b, m),
                            (1, 3) => two(h, s),
                            _ => two(s, m),
                        };
                        let have = out[(y * 16 + x) as usize] as i32;
                        assert_eq!(have, want, "{fx} {fy} at {i} {j}");
                    }
                }
            }
        }
    }
}
