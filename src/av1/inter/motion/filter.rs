//! Fractional interpolation for direct and compound motion.
use super::super::workspace::{EDGE, ROW};
#[cfg(test)]
use crate::av1::tables::SUBPEL;
use crate::simd::{Round, signed, signed_mut, weigh, weigh8};
pub(super) type Filters<'a> = [Option<&'a [i16; 8]>; 2];
type Middle = [i16; EDGE * ROW];

pub(super) struct Kernel<'a> {
    pub depth: usize,
    pub src: &'a [u16],
    pub stride: usize,
    pub size: (usize, usize),
    pub filters: Filters<'a>,
}

enum Pass {
    Horizontal,
    Vertical,
    First,
}
type Target<'a> = (&'a mut [i16], usize);
impl Kernel<'_> {
    /// Filter samples of a depth of 8 bits, which fit in smaller sums, or more.
    /// Most filters have only six taps.
    fn sample_filter(&self, pass: Pass, f: &[i16; 8], (out, stride): Target<'_>, to: Round) {
        let depth = self.depth;
        let (w, h) = self.size;
        let (src, steps, size) = match pass {
            Pass::Horizontal => (&self.src[3 * self.stride..], (self.stride, 1), self.size),
            Pass::Vertical => (&self.src[3..], (self.stride, self.stride), self.size),
            Pass::First => (self.src, (self.stride, 1), (w, h + 7)),
        };
        let [first, six @ .., last] = f;
        let inner = &src[steps.1..];
        match (depth == 8, first | last == 0) {
            (true, true) => weigh8(inner, steps, six, 128, (out, stride), size, to),
            (true, false) => weigh8(src, steps, f, 128, (out, stride), size, to),
            (_, true) => weigh((signed(inner), steps, six), (out, stride), size, to),
            _ => weigh((signed(src), steps, f), (out, stride), size, to),
        }
    }
    /// The second of two passes, from the lines of the first.
    fn second_filter(&self, middle: &Middle, f: &[i16; 8], (out, stride): Target<'_>, to: Round) {
        let size = self.size;
        let [first, six @ .., last] = f;
        if first | last == 0 {
            weigh((&middle[ROW..], (ROW, ROW), six), (out, stride), size, to)
        } else {
            weigh((middle, (ROW, ROW), f), (out, stride), size, to)
        }
    }

    fn copy(&self, out: &mut [u16], out_stride: usize) {
        let (w, h) = self.size;
        let (src, stride) = (self.src, self.stride);
        let inner = &src[3 * stride + 3..];
        for (o, s) in out.chunks_mut(out_stride).zip(inner.chunks(stride)).take(h) {
            o[..w].copy_from_slice(&s[..w]);
        }
    }
    /// Interpolate to samples. `src` starts 3 samples before the block.
    pub(super) fn put(&self, (out, out_stride): (&mut [u16], usize), middle: &mut Middle) {
        let depth = self.depth;
        let first = if depth == 12 { 5 } else { 3 };
        let max = ((1 << depth) - 1) as i16;
        let to = |half: i32, shift: u32| Round {
            range: [0, max],
            ..Round::by(half, shift)
        };
        match self.filters {
            [None, None] => self.copy(out, out_stride),
            [Some(f), None] => {
                // Both roundings at once.
                let half = (1 << first >> 1) + 64;
                let out = (signed_mut(out), out_stride);
                self.sample_filter(Pass::Horizontal, f, out, to(half, 7))
            }
            [None, Some(f)] => {
                self.sample_filter(Pass::Vertical, f, (signed_mut(out), out_stride), to(64, 7))
            }
            [Some(fx), Some(fy)] => {
                let second = 14 - first;
                let out = (signed_mut(out), out_stride);
                self.both(middle, [fx, fy], out, to(1 << second >> 1, second))
            }
        }
    }
    fn both(&self, middle: &mut Middle, [fx, fy]: [&[i16; 8]; 2], out: Target<'_>, to: Round) {
        let first = if self.depth == 12 { 5 } else { 3 };
        let round = Round::by(1 << first >> 1, first);
        self.sample_filter(Pass::First, fx, (&mut middle[..], ROW), round);
        self.second_filter(middle, fy, out, to);
    }
    /// Interpolate for a compound prediction, keeping fractional bits.
    pub(super) fn prepare(&self, out: &mut [i16; ROW * ROW], middle: &mut Middle) {
        let depth = self.depth;
        let (w, h) = self.size;
        let (src, stride) = (self.src, self.stride);
        let first = if depth == 12 { 5 } else { 3 };
        let round = Round::by(1 << first >> 1, first);
        let inner = &src[3 * stride + 3..];
        match self.filters {
            [None, None] => {
                for (o, s) in out.chunks_mut(ROW).zip(inner.chunks(stride)).take(h) {
                    for (o, v) in o[..w].iter_mut().zip(&s[..w]) {
                        *o = (*v << (7 - first)) as i16;
                    }
                }
            }

            [Some(f), None] => self.sample_filter(Pass::Horizontal, f, (out, ROW), round),
            [None, Some(f)] => self.sample_filter(Pass::Vertical, f, (out, ROW), round),
            [Some(fx), Some(fy)] => self.both(middle, [fx, fy], (out, ROW), Round::by(64, 7)),
        }
    }
}

#[test]
fn identity_sampling_preserves_depth_fraction_and_padding() {
    let mut middle = [0; EDGE * ROW];
    let src = [768; 16 * 16];
    let mut out = [0; 6 * 4];
    let mut pred = [0; ROW * ROW];
    let identity = Some(&SUBPEL[0][0]);
    for (depth, v) in [(10, 12288), (12, 3072)] {
        for filters in [
            [None, None],
            [identity, None],
            [None, identity],
            [identity, identity],
        ] {
            let k = Kernel {
                depth,
                src: &src,
                stride: 16,
                size: (4, 4),
                filters,
            };
            k.put((&mut out, 6), &mut middle);
            k.prepare(&mut pred, &mut middle);
            for i in 0..4 {
                assert_eq!(&out[i * 6..][..6], &[768, 768, 768, 768, 0, 0]);

                assert_eq!(&pred[i * ROW..][..5], &[v, v, v, v, 0]);
            }
        }
    }
}
