//! Motion compensation with filters of 8 taps, shared by VP8 and VP9.
use crate::planar::Plane;
use crate::simd::vectorized;

/// Length of lines of intermediate samples.
pub const ROW: usize = 64;
/// Size of the largest block with the samples around it used by filters.
const EDGE: usize = 64 + 8;

pub struct Buffers {
    middle: [u16; EDGE * ROW],
    edge: [u16; EDGE * EDGE],
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            middle: [0; EDGE * ROW],
            edge: [0; EDGE * EDGE],
        }
    }
}
/// Samples to predict, and whether to average with the first prediction.
#[derive(Clone, Copy)]
pub struct Place {
    pub at: [usize; 2],
    pub size: [usize; 2],
    pub second: bool,
    pub max: i32,
}
/// Predict a block displaced by whole samples and interpolated by `filters`
/// (across the width and height). The reference has a size of `limits`, and
/// `out` starts at the block.
pub fn put<D: AsRef<[u16]>>(
    source: &Plane<D>,
    limits: [usize; 2],
    (out, stride_out): (&mut [u16], usize),
    p: Place,
    mv: [i32; 2],
    filters: [Option<&[i16; 8]>; 2],
    b: &mut Buffers,
) {
    let [w, h] = p.size;
    let x = p.at[0] as isize + mv[0] as isize - 3;
    let y = p.at[1] as isize + mv[1] as isize - 3;
    let inside =
        x >= 0 && y >= 0 && x as usize + w + 7 <= limits[0] && y as usize + h + 7 <= limits[1];
    let (src, stride) = if inside {
        (
            &source.data.as_ref()[y as usize * source.stride + x as usize..],
            source.stride,
        )
    } else {
        copy_window(source, limits, [x, y], [w + 7, h + 7], &mut b.edge);
        (&b.edge[..], EDGE)
    };
    let middle = &mut b.middle;
    let go = match (p.max == 255, p.second) {
        (false, false) => filter_block::<0>,
        (false, true) => filter_block::<1>,
        (true, false) => filter_block::<2>,
        (true, true) => filter_block::<3>,
    };
    go(src, stride, out, stride_out, w, h, filters, middle, p.max);
}
/// Copy samples, repeating the outermost ones around the picture.
fn copy_window<D: AsRef<[u16]>>(
    p: &Plane<D>,
    limits: [usize; 2],
    [x, y]: [isize; 2],
    [w, h]: [usize; 2],
    out: &mut [u16],
) {
    let last = limits[0] as isize - 1;
    for (i, o) in out.chunks_mut(EDGE).take(h).enumerate() {
        let line = &p.row((y + i as isize).clamp(0, limits[1] as isize - 1) as usize)[..limits[0]];
        let before = (-x).clamp(0, w as isize) as usize;
        let after = (x + w as isize - 1 - last).clamp(0, w as isize) as usize;
        o[..before].fill(line[0]);
        o[w - after..w].fill(line[last as usize]);
        if before + after < w {
            let from = (x + before as isize) as usize;
            let n = w - before - after;
            o[before..][..n].copy_from_slice(&line[from..][..n]);
        }
    }
}
/// One term of the weighted sum of samples of 8 bits. Taking 128 off each
/// keeps the whole sum in 16 bits, as the magnitudes of the taps add up to
/// less than 256.
#[inline(always)]
pub fn term8(s: u16, f: i16) -> i16 {
    (s.wrapping_sub(128) as i16).wrapping_mul(f)
}
#[inline(always)]
fn finish8<const MODE: usize>(o: &mut u16, sum: i16) {
    // The taps add up to 128, so 128 has to be put back.
    let v = (sum.wrapping_add(64) >> 7) + 128;
    let v = v.clamp(0, 255) as u16;
    *o = if MODE & 1 == 1 { (*o + v + 1) >> 1 } else { v };
}
#[inline(always)]
pub fn finish<const MODE: usize>(o: &mut u16, sum: i32, max: i32) {
    let v = ((sum + 64) >> 7).clamp(0, max);
    *o = if MODE & 1 == 1 {
        (*o as i32 + v + 1) >> 1
    } else {
        v
    } as u16;
}
/// Filter along a line of `out.len()` samples.
#[inline(always)]
fn along<const MODE: usize>(src: &[u16], f: &[i16; 8], out: &mut [u16], max: i32) {
    let src = &src[..out.len() + 7];
    for (o, s) in out.iter_mut().zip(src.windows(8)) {
        let s: &[u16; 8] = s.try_into().unwrap();
        if MODE & 2 == 2 {
            let mut sum = 0i16;
            for k in 0..8 {
                sum = sum.wrapping_add(term8(s[k], f[k]));
            }
            finish8::<MODE>(o, sum);
            continue;
        }
        let mut sum = 0;
        for k in 0..8 {
            sum += s[k] as i16 as i32 * f[k] as i32;
        }
        finish::<MODE>(o, sum, max);
    }
}
/// The first of two passes, which never averages.
#[inline(always)]
fn along_first<const MODE: usize>(src: &[u16], f: &[i16; 8], out: &mut [u16], max: i32) {
    if MODE & 2 == 2 {
        along::<2>(src, f, out, max);
    } else {
        along::<0>(src, f, out, max);
    }
}
/// Filter across 8 lines.
#[inline(always)]
pub fn across<const MODE: usize>(
    src: &[u16],
    stride: usize,
    f: &[i16; 8],
    out: &mut [u16],
    max: i32,
) {
    let w = out.len();
    let s: [&[u16]; 8] = std::array::from_fn(|k| &src[k * stride..][..w]);
    for (x, o) in out.iter_mut().enumerate() {
        if MODE & 2 == 2 {
            let mut sum = 0i16;
            for k in 0..8 {
                sum = sum.wrapping_add(term8(s[k][x], f[k]));
            }
            finish8::<MODE>(o, sum);
            continue;
        }
        let mut sum = 0;
        for k in 0..8 {
            sum += s[k][x] as i16 as i32 * f[k] as i32;
        }
        finish::<MODE>(o, sum, max);
    }
}
vectorized! {
    /// Interpolate a block. Bit 0 of the mode averages with the samples
    /// already there, and bit 1 selects 8 bit samples. `src` starts 3 samples before it both ways.
    fn filter_block<const MODE: usize>(
        src: &[u16], stride: usize, out: &mut [u16], out_stride: usize, w: usize, h: usize,
        filters: [Option<&[i16; 8]>; 2], middle: &mut [u16; EDGE * ROW], max: i32,
    ) {
        match filters {
            [None, None] => {
                let src = &src[3 * stride + 3..];
                for (o, s) in out.chunks_mut(out_stride).zip(src.chunks(stride)).take(h) {
                    if MODE & 1 == 1 {
                        for (o, s) in o[..w].iter_mut().zip(&s[..w]) {
                            *o = (*o + *s + 1) >> 1;
                        }
                    } else {
                        o[..w].copy_from_slice(&s[..w]);
                    }
                }
            }
            [Some(f), None] => {
                let src = src[3 * stride..].chunks(stride);
                for (o, s) in out.chunks_mut(out_stride).zip(src).take(h) {
                    along::<MODE>(s, f, &mut o[..w], max);
                }
            }
            [None, Some(f)] => {
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    across::<MODE>(&src[y * stride + 3..], stride, f, &mut o[..w], max);
                }
            }
            [Some(fx), Some(fy)] => {
                for (o, s) in middle.chunks_mut(ROW).zip(src.chunks(stride)).take(h + 7) {
                    along_first::<MODE>(s, fx, &mut o[..w], max);
                }
                for (y, o) in out.chunks_mut(out_stride).take(h).enumerate() {
                    across::<MODE>(&middle[y * ROW..], ROW, fy, &mut o[..w], max);
                }
            }
        }
    }
}
