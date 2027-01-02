// Inter sample prediction, H.265 8.5.3.3. Predicted samples keep 14 bits
// until both directions are combined.
const LUMA: [[i16; 8]; 4] = [
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
];
const CHROMA: [[i16; 4]; 8] = [
    [0, 64, 0, 0],
    [-2, 58, 10, -2],
    [-4, 54, 16, -2],
    [-6, 46, 28, -4],
    [-4, 36, 36, -4],
    [-4, 28, 46, -6],
    [-2, 16, 54, -4],
    [-2, 10, 58, -2],
];
use crate::pool::Rows;
use crate::simd::{Round, signed, weigh, weigh8};
pub const ROW: usize = 64;
pub type Samples = [i16; ROW * ROW];
/// Working memory for predictions.
pub struct Room {
    /// The predictions from both lists.
    pub lists: [Samples; 2],
    /// Rows that are filtered across only.
    temp: [i16; ROW * (ROW + 7)],
    edge: [u16; (ROW + 7) * (ROW + 7)],
}
impl Default for Room {
    fn default() -> Self {
        Self {
            lists: [[0; ROW * ROW]; 2],
            temp: [0; ROW * (ROW + 7)],
            edge: [0; (ROW + 7) * (ROW + 7)],
        }
    }
}
/// A fixed width lets the compiler use full vectors on the common short
/// blocks. A picture window can end immediately after its final sample.
#[inline(always)]
fn shift_rows<const W: usize>(
    (src, stride): (&[u16], usize),
    out: &mut Samples,
    h: usize,
    shift: u32,
) {
    for (y, line) in out.as_chunks_mut::<ROW>().0.iter_mut().take(h).enumerate() {
        let input: &[u16; W] = src[y * stride..][..W].try_into().unwrap();
        for x in 0..W {
            line[x] = (input[x] << shift) as i16;
        }
    }
}

wide! {
    fn copy(src: &[u16], stride: usize, out: &mut Samples, w: usize, h: usize, shift: u32) {
        match w {
            8 => shift_rows::<8>((src, stride), out, h, shift),
            16 => shift_rows::<16>((src, stride), out, h, shift),
            32 => shift_rows::<32>((src, stride), out, h, shift),
            64 => shift_rows::<64>((src, stride), out, h, shift),
            _ => {
                for (o, s) in out.chunks_mut(ROW).zip(src.chunks(stride)).take(h) {
                    for (o, s) in o[..w].iter_mut().zip(&s[..w]) {
                        *o = (s << shift) as i16
                    }
                }
            }
        }
    }
}

#[test]
fn integer_predictions_preserve_padding_at_all_sample_depths() {
    for w in [2, 4, 6, 8, 12, 16, 24, 32, 48, 64] {
        let (stride, h) = (w + 7, 13);
        let src: Vec<u16> = (0..(h - 1) * stride + w)
            .map(|i| (i * 131) as u16)
            .collect();
        for shift in 2..=6 {
            let mut actual = [i16::MIN; ROW * ROW];
            let mut expected = actual;
            for y in 0..h {
                let samples = src[y * stride..][..w].iter().map(|v| (v << shift) as i16);
                expected[y * ROW..][..w].copy_from_slice(&samples.collect::<Vec<_>>());
            }
            copy(&src, stride, &mut actual, w, h, shift);
            assert_eq!(actual, expected, "width={w} shift={shift}");
        }
    }
}
/// A plane of a reference picture.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub data: &'a Rows<u16>,
    pub stride: usize,
    pub w: usize,
    pub h: usize,
    pub depth: usize,
}
impl Source<'_> {
    /// One unmodified integer prediction is already at the destination depth.
    /// Keep the same edge replication without shifting to 14 bits and back.
    pub fn direct(
        &self,
        pos: (i32, i32),
        (w, h): (usize, usize),
        room: &mut Room,
        (out, pitch): (&mut [u16], usize),
    ) {
        let src = self.window(pos, (w, h), &mut room.edge);
        let dest = (out, pitch);
        match w {
            8 => direct_rows(src, dest, 8, h),
            16 => direct_rows(src, dest, 16, h),
            32 => direct_rows(src, dest, 32, h),
            64 => direct_rows(src, dest, 64, h),
            _ => direct_rows(src, dest, w, h),
        }
    }

    fn filter<const T: usize>(
        &self,
        (x, y): (i32, i32),
        (w, h): (usize, usize),
        taps: [Option<&[i16; T]>; 2],
        (room, list): (&mut Room, usize),
    ) {
        let before = T as i32 / 2 - 1;
        let [left, up] = taps.map(|tap| if tap.is_some() { before } else { 0 });
        let (bw, bh) = (
            w + if taps[0].is_some() { T - 1 } else { 0 },
            h + if taps[1].is_some() { T - 1 } else { 0 },
        );
        let (x0, y0) = (x - left, y - up);
        // Blocks that reach outside the picture read repeated edge samples.
        let Room { lists, temp, edge } = room;
        let out = &mut lists[list];
        let (src, stride) = self.window((x0, y0), (bw, bh), edge);
        match taps {
            [None, None] => copy(src, stride, out, w, h, 14 - self.depth as u32),
            [Some(a), None] => self.first((src, stride, 1), a, out, (w, h)),
            [None, Some(b)] => self.first((src, stride, stride), b, out, (w, h)),
            [Some(a), Some(b)] => {
                self.first((src, stride, 1), a, temp, (w, h + T - 1));
                weigh((temp, (ROW, ROW), b), (out, ROW), (w, h), Round::by(0, 6))
            }
        }
    }

    fn window<'a>(
        &'a self,
        (x0, y0): (i32, i32),
        (bw, bh): (usize, usize),
        edge: &'a mut [u16],
    ) -> (&'a [u16], usize) {
        if x0 >= 0 && y0 >= 0 && x0 as usize + bw <= self.w && y0 as usize + bh <= self.h {
            let from = y0 as usize * self.stride + x0 as usize;
            let to = from + (bh - 1) * self.stride + bw;
            (self.data.read(from..to), self.stride)
        } else {
            for (j, row) in edge
                .as_chunks_mut::<{ ROW + 7 }>()
                .0
                .iter_mut()
                .take(bh)
                .enumerate()
            {
                let line = (y0 + j as i32).clamp(0, self.h as i32 - 1) as usize * self.stride;
                let line = self.data.read(line..line + self.w);
                for (i, v) in row[..bw].iter_mut().enumerate() {
                    *v = line[(x0 + i as i32).clamp(0, self.w as i32 - 1) as usize]
                }
            }
            (edge, ROW + 7)
        }
    }
    /// The first filter of a sample, which has at most 12 bits.
    fn first<const T: usize>(
        &self,
        (src, stride, step): (&[u16], usize, usize),
        taps: &[i16; T],
        out: &mut [i16],
        size: (usize, usize),
    ) {
        let steps = (stride, step);
        if self.depth == 8 {
            return weigh8(src, steps, taps, 64, (out, ROW), size, Round::by(0, 0));
        }
        let to = Round::by(0, (self.depth as u32 - 8).min(4));
        weigh((signed(src), steps, taps), (out, ROW), size, to)
    }
    /// Quarter sample position.
    pub fn luma(&self, x: i32, y: i32, size: (usize, usize), target: (&mut Room, usize)) {
        let taps = [x & 3, y & 3].map(|f| (f != 0).then(|| &LUMA[f as usize]));
        self.filter((x >> 2, y >> 2), size, taps, target)
    }
    /// Position as whole samples and eighths.
    pub fn chroma(
        &self,
        x: (i32, i32),
        y: (i32, i32),
        size: (usize, usize),
        target: (&mut Room, usize),
    ) {
        let taps = [x.1, y.1].map(|f| (f != 0).then(|| &CHROMA[f as usize]));
        self.filter((x.0, y.0), size, taps, target)
    }
}
#[inline(always)]
fn direct_rows(
    (src, stride): (&[u16], usize),
    (out, pitch): (&mut [u16], usize),
    w: usize,
    h: usize,
) {
    for (o, s) in out.chunks_mut(pitch).zip(src.chunks(stride)).take(h) {
        o[..w].copy_from_slice(&s[..w]);
    }
}
wide! {
    pub fn single(
        plane: &mut [u16], stride: usize, a: &Samples, w: usize, h: usize, depth: usize,
    ) {
        let shift = 14 - depth as i32;
        let (add, max) = ((1 << shift) >> 1, (1 << depth) - 1);
        for (o, a) in plane.chunks_mut(stride).zip(a.as_chunks::<ROW>().0.iter()).take(h) {
            for (o, &a) in o[..w].iter_mut().zip(&a[..w]) {
                *o = ((a as i32 + add) >> shift).clamp(0, max) as u16
            }
        }
    }
}
wide! {
    pub fn average(
        plane: &mut [u16], stride: usize, a: &Samples, b: &Samples, w: usize, h: usize,
        depth: usize,
    ) {
        let shift = 15 - depth as i32;
        let (add, max) = (1 << (shift - 1), (1 << depth) - 1);
        for ((o, a), b) in plane
            .chunks_mut(stride)
            .zip(a.as_chunks::<ROW>().0.iter())
            .zip(b.as_chunks::<ROW>().0.iter())
            .take(h)
        {
            for ((o, &a), &b) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                *o = ((a as i32 + b as i32 + add) >> shift).clamp(0, max) as u16
            }
        }
    }
}
wide! {
    pub fn weighted(
        plane: &mut [u16],
        stride: usize,
        a: &Samples,
        size: (usize, usize),
        depth: usize,
        denom: usize,
        weight: (i32, i32),
    ) {
        let (w, h) = size;
        let shift = (denom + 14 - depth) as i32;
        let (add, max) = ((1 << shift) >> 1, (1 << depth) - 1);
        for (o, a) in plane.chunks_mut(stride).zip(a.as_chunks::<ROW>().0.iter()).take(h) {
            for (o, &a) in o[..w].iter_mut().zip(&a[..w]) {
                *o = (((a as i32 * weight.0 + add) >> shift) + weight.1).clamp(0, max) as u16
            }
        }
    }
}
wide! {
    pub fn blended(
        plane: &mut [u16],
        stride: usize,
        samples: (&Samples, &Samples),
        size: (usize, usize),
        depth: usize,
        denom: usize,
        weights: [(i32, i32); 2],
    ) {
        let (a, b) = samples;
        let (w, h) = size;
        let shift = (denom + 14 - depth) as i32;
        let max = (1 << depth) - 1;
        let [(p, m), (q, n)] = weights;
        let add = (m + n + 1) << shift;
        for ((o, a), b) in plane
            .chunks_mut(stride)
            .zip(a.as_chunks::<ROW>().0.iter())
            .zip(b.as_chunks::<ROW>().0.iter())
            .take(h)
        {
            for ((o, &a), &b) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                *o = ((a as i32 * p + b as i32 * q + add) >> (shift + 1)).clamp(0, max) as u16
            }
        }
    }
}

#[test]
fn direct_prediction_matches_shift_then_round_through_picture_edges() {
    let mut room = Room::default();
    for depth in 8..=12 {
        let mut plane = crate::pool::Shelf::default().writer(72 * 15 + 64, 0u16);
        for (i, v) in plane.from(0).iter_mut().enumerate() {
            *v = (i * 131) as u16 & ((1 << depth) - 1);
        }
        plane.open(usize::MAX);
        let src = Source {
            data: plane.rows(),
            stride: 72,
            w: 64,
            h: 16,
            depth,
        };
        for (x, y) in [(0, 0), (2, 8), (-7, 12), (62, -3)] {
            for w in [2, 4, 6, 8, 12, 16, 24, 32, 48, 64] {
                let (pitch, h) = (w + 5, 8);
                let mut want = vec![u16::MAX; pitch * (h - 1) + w];
                let mut out = want.clone();
                src.luma(x * 4, y * 4, (w, h), (&mut room, 0));
                single(&mut want, pitch, &room.lists[0], w, h, depth);
                src.direct((x, y), (w, h), &mut room, (&mut out, pitch));
                assert_eq!(out, want, "depth={depth} width={w} at ({x},{y})");
            }
        }
    }
}
