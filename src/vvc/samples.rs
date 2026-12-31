// Samples of reference pictures at fractional positions, H.266 8.5.6.3, and
// the ways to join two predictions, 8.5.6.6 and 8.5.7.2.
use super::{taps::*, *};
/// Predictions keep 14 bits until they are joined, less this offset, which
/// keeps overshoots of the filters within 16 bits.
pub const BIAS: i32 = 1 << 13;
pub const ROW: usize = 136;
/// The block starts at `ONE`, after a row and a column of samples around it.
pub type Samples = [i16; ROW * 130];
pub const ONE: usize = ROW + 1;
type Temp = [i16; ROW * (ROW - 1)];
/// Buffers for the prediction of one block.
pub struct Room {
    pad: Box<[u16; ROW * ROW]>,
    temp: Box<Temp>,
    long: Vec<i16>,
    pub mid: Box<[Samples; 2]>,
}
impl Default for Room {
    fn default() -> Self {
        Self {
            pad: Box::new([0; ROW * ROW]),
            temp: Box::new([0; ROW * (ROW - 1)]),
            long: vec![],
            mid: Box::new([[0; ROW * 130]; 2]),
        }
    }
}
/// What to read from a reference.
#[derive(Clone, Copy, Default)]
pub struct Request {
    pub half: bool,
    /// Affine blocks have shorter filters.
    pub affine: bool,
    /// Whole samples around the block are needed as well.
    pub ring: bool,
    /// The vector before refinement, which limits the samples to be read.
    pub before: Option<Vector>,
}
/// What reading depends on besides the reference.
#[derive(Clone, Copy, Default)]
pub struct Reader {
    pub depth: usize,
    pub sub: (usize, usize),
    /// Width after which a panorama repeats, or zero.
    pub wrap: i32,
    pub collocated: [bool; 2],
    /// Left and top of the scaling window.
    pub origin: [i32; 2],
}
trait Sample: Copy {
    fn get(self) -> i32;
}
impl Sample for u16 {
    #[inline(always)]
    fn get(self) -> i32 {
        // Samples have few bits, and signed products are faster.
        self as i16 as i32
    }
}
impl Sample for i16 {
    #[inline(always)]
    fn get(self) -> i32 {
        self as i32
    }
}
#[inline(always)]
fn rows<const T: usize, S: Sample>(run: Run<T, S>, out: &mut [i16], (w, h): (usize, usize)) {
    // Loops of known length are much faster for small blocks.
    match w {
        2 => columns::<T, 2, S>(run, out, w, h),
        4 => columns::<T, 4, S>(run, out, w, h),
        8 => columns::<T, 8, S>(run, out, w, h),
        _ => columns::<T, 16, S>(run, out, w, h),
    }
}
type Run<'a, const T: usize, S> = (&'a [S], usize, usize, &'a Filter<T>, u32, i32);
#[inline(always)]
fn columns<const T: usize, const N: usize, S: Sample>(
    (src, stride, step, taps, shift, bias): Run<T, S>,
    out: &mut [i16],
    w: usize,
    h: usize,
) {
    for (y, o) in out.chunks_mut(ROW).take(h).enumerate() {
        let from = &src[y * stride..];
        let lines: [&[S]; T] = std::array::from_fn(|t| &from[t * step..][..w]);
        for (x, o) in o[..w].as_chunks_mut::<N>().0.iter_mut().enumerate() {
            let sum = filtered::<T, N, S>(&lines, x, taps);
            for (o, s) in o.iter_mut().zip(sum) {
                *o = ((s >> shift) - bias) as i16
            }
        }
    }
}
#[inline(always)]
fn filtered<const T: usize, const N: usize, S: Sample>(
    lines: &[&[S]; T],
    x: usize,
    taps: &Filter<T>,
) -> [i32; N] {
    let mut sum = [0; N];
    for t in 0..T {
        for (s, v) in sum.iter_mut().zip(&lines[t][x * N..][..N]) {
            *s += taps[t] as i32 * v.get()
        }
    }
    sum
}
wide! {
    fn copy(src: &[u16], stride: usize, out: &mut [i16], w: usize, h: usize, shift: u32) {
        for (o, s) in out.chunks_mut(ROW).zip(src.chunks(stride)).take(h) {
            for (o, s) in o[..w].iter_mut().zip(&s[..w]) {
                *o = ((s << shift) as i32 - BIAS) as i16
            }
        }
    }
}
wide! {
    fn along<const T: usize>(
        src: &[u16],
        stride: usize,
        step: usize,
        out: &mut [i16],
        size: (usize, usize),
        taps: &Filter<T>,
        shift: u32,
    ) {
        let (w, h) = size;
        rows((src, stride, step, taps, shift, BIAS), out, (w, h))
    }
}
wide! {
    fn both<const T: usize>(
        src: &[u16],
        stride: usize,
        out: &mut [i16],
        size: (usize, usize),
        filters: (&Filter<T>, &Filter<T>),
        shift: u32,
        temp: &mut Temp,
    ) {
        let (across, down) = filters;
        let (w, h) = size;
        rows((src, stride, 1, across, shift, BIAS), &mut temp[..], (w, h + T - 1));
        rows((&temp[..], ROW, ROW, down, 6, 0), out, (w, h))
    }
}
mod window;
use window::Window;
impl Reader {
    fn limits(&self, t: &Target, c: usize) -> [i32; 4] {
        let [a, b, right, bottom] = t.limits;
        let (dx, dy) = if c == 0 { (0, 0) } else { self.sub };
        [a >> dx, b >> dy, right >> dx, bottom >> dy]
    }
    /// Read a block of one component at a vector in sixteenths of a luma
    /// sample.
    pub fn block(
        &self,
        (t, c): (&Target, usize),
        [x, y, w, h]: [usize; 4],
        (v, r): (Vector, Request),
        (room, list): (&mut Room, usize),
    ) {
        let out = &mut room.mid[list];
        if t.other {
            return self.scaled((t, c), [x, y, w, h], (v, r), (&mut room.long, out));
        }
        let (place, (fx, fy)) = self.position((t, c), [x, y, w, h], (v, r));
        if r.ring {
            place.ring((fx, fy), &mut room.pad, out, 14 - self.depth as u32);
        }
        let out = &mut out[ONE..];
        self.filtered_block(
            (c, r),
            (fx, fy),
            place,
            (&mut room.pad, &mut room.temp, out),
        );
    }

    fn position<'a>(
        &self,
        (t, c): (&'a Target, usize),
        [x, y, w, h]: [usize; 4],
        (v, r): (Vector, Request),
    ) -> (Place<'a>, (usize, usize)) {
        let (dx, dy) = if c == 0 { (0, 0) } else { self.sub };
        let whole = |v: Vector| [x as i32 + (v.x >> (4 + dx)), y as i32 + (v.y >> (4 + dy))];
        let [ix, iy] = whole(v);
        let fx = (v.x & ((16 << dx) - 1)) as usize;
        let fy = (v.y & ((16 << dy) - 1)) as usize;
        let limits = self.limits(t, c);
        let wrap = self.wrap >> dx;
        let clip = r.before.map(|v| {
            let [x, y] = whole(v);
            let (a, b) = if c == 0 { (3, 4) } else { (1, 2) };
            [x - a, y - a, x + w as i32 + b, y + h as i32 + b]
        });
        let p = &t.pic.planes[c];
        let (w, h) = (w as i32, h as i32);
        let place = Place {
            p,
            limits,
            area: [ix, iy, w, h],
            clip,
            wrap,
            shift: self.depth as u32 - 8,
        };
        (place, (fx, fy))
    }
    fn filtered_block(
        &self,
        (c, r): (usize, Request),
        (fx, fy): (usize, usize),
        place: Place,
        (pad, temp, out): (&mut [u16; ROW * ROW], &mut Temp, &mut [i16]),
    ) {
        let (dx, dy) = self.sub;
        if c == 0 {
            let taps = [fx, fy].map(|f| {
                (f != 0).then(|| match f {
                    8 if r.half => &HALF,
                    _ if r.affine => &SMALL[0][f],
                    _ => &LUMA[0][f],
                })
            });
            place.filter(taps, pad, temp, out)
        } else {
            let taps = [fx << (1 - dx), fy << (1 - dy)].map(|f| (f != 0).then(|| &CHROMA[0][f]));
            place.filter(taps, pad, temp, out)
        }
    }
}
mod resample;
pub use resample::{Rough, SIDE};

/// Where a block is read and how far samples exist.
struct Place<'a> {
    p: &'a Plane,
    limits: [i32; 4],
    area: [i32; 4],
    clip: Option<[i32; 4]>,
    wrap: i32,
    shift: u32,
}
impl Place<'_> {
    fn ring(
        &self,
        (fx, fy): (usize, usize),
        pad: &mut [u16; ROW * ROW],
        out: &mut Samples,
        shift: u32,
    ) {
        let [ix, iy, w, h] = self.area;
        let near = [ix + (fx >> 3) as i32 - 1, iy + (fy >> 3) as i32 - 1];
        let area = [near[0], near[1], w + 2, h + 2];
        let window = Window {
            p: self.p,
            limits: self.limits,
            clip: None,
            wrap: self.wrap,
        };
        let (src, stride) = window.read(area, pad);
        let value = |s: u16| ((s << shift) as i32 - BIAS) as i16;
        let (w, h) = (w as usize, h as usize);
        for y in [0, h + 1] {
            for (o, s) in out[y * ROW..][..w + 2].iter_mut().zip(&src[y * stride..]) {
                *o = value(*s)
            }
        }
        for y in 1..=h {
            out[y * ROW] = value(src[y * stride]);
            out[y * ROW + w + 1] = value(src[y * stride + w + 1])
        }
    }
    fn expanded<const T: usize>(&self, taps: [Option<&Filter<T>>; 2]) -> [i32; 4] {
        let [mut x, mut y, mut w, mut h] = self.area;
        if taps[0].is_some() {
            x -= T as i32 / 2 - 1;
            w += T as i32 - 1
        }
        if taps[1].is_some() {
            y -= T as i32 / 2 - 1;
            h += T as i32 - 1
        }
        [x, y, w, h]
    }
    fn filter<const T: usize>(
        &self,
        taps: [Option<&Filter<T>>; 2],
        pad: &mut [u16; ROW * ROW],
        temp: &mut Temp,
        out: &mut [i16],
    ) {
        let window = Window {
            p: self.p,
            limits: self.limits,
            clip: self.clip,
            wrap: self.wrap,
        };
        let (src, stride) = window.read(self.expanded(taps), pad);
        let [_, _, w, h] = self.area;
        let (w, h) = (w as usize, h as usize);
        let s = self.shift;
        match taps {
            [None, None] => copy(src, stride, out, w, h, 6 - s),
            [Some(a), None] => along(src, stride, 1, out, (w, h), a, s),
            [None, Some(b)] => along(src, stride, stride, out, (w, h), b, s),
            [Some(a), Some(b)] => both(src, stride, out, (w, h), (a, b), s, temp),
        }
    }
}
/// How to turn predictions into samples: weights, rounding, shift and offset.
#[derive(Clone, Copy)]
pub struct Mix {
    pub weights: [i32; 2],
    pub add: i32,
    pub shift: u32,
    pub offset: i32,
    pub most: i32,
}
wide! {
    pub fn single(
        plane: &mut [u16], stride: usize, a: &Samples, w: usize, h: usize, m: Mix,
    ) {
        let (p, add) = (m.weights[0], m.add + m.weights[0] * BIAS);
        for (o, a) in plane.chunks_mut(stride).zip(a[ONE..].chunks(ROW)).take(h) {
            for (o, &a) in o[..w].iter_mut().zip(&a[..w]) {
                let v = (a as i32 * p + add) >> m.shift;
                *o = (v + m.offset).clamp(0, m.most) as u16
            }
        }
    }
}
wide! {
    pub fn average(
        plane: &mut [u16], stride: usize, a: &Samples, b: &Samples, w: usize, h: usize, m: Mix,
    ) {
        let add = m.add + 2 * BIAS;
        for ((o, a), b) in plane
            .chunks_mut(stride)
            .zip(a[ONE..].chunks(ROW))
            .zip(b[ONE..].chunks(ROW))
            .take(h)
        {
            for ((o, &a), &b) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                *o = ((a as i32 + b as i32 + add) >> m.shift).clamp(0, m.most) as u16
            }
        }
    }
}
wide! {
    pub fn weighted(
        plane: &mut [u16], stride: usize, a: &Samples, b: &Samples, w: usize, h: usize, m: Mix,
    ) {
        let [p, q] = m.weights;
        let add = m.add + (p + q) * BIAS;
        for ((o, a), b) in plane
            .chunks_mut(stride)
            .zip(a[ONE..].chunks(ROW))
            .zip(b[ONE..].chunks(ROW))
            .take(h)
        {
            for ((o, &a), &b) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]) {
                *o = ((a as i32 * p + b as i32 * q + add) >> m.shift).clamp(0, m.most) as u16
            }
        }
    }
}
/// A soft edge between two predictions: distance of the first sample from it
/// and the steps across and down.
#[derive(Clone, Copy)]
pub struct Edge {
    pub start: i32,
    pub across: i32,
    pub down: i32,
}
wide! {
    pub fn wedge(
        plane: &mut [u16],
        stride: usize,
        a: &Samples,
        b: &Samples,
        size: (usize, usize),
        e: Edge,
        depth: usize,
    ) {
        let (w, h) = size;
        let shift = 17 - depth as i32;
        let add = (1 << (shift - 1)) + 8 * BIAS;
        let most = (1 << depth) - 1;
        for (y, ((o, a), b)) in plane
            .chunks_mut(stride)
            .zip(a[ONE..].chunks(ROW))
            .zip(b[ONE..].chunks(ROW))
            .take(h)
            .enumerate()
        {
            let start = e.start + y as i32 * e.down;
            for (x, ((o, &a), &b)) in o[..w].iter_mut().zip(&a[..w]).zip(&b[..w]).enumerate() {
                let k = ((start + x as i32 * e.across + 4) >> 3).clamp(0, 8);
                let v = a as i32 * k + b as i32 * (8 - k);
                *o = ((v + add) >> shift).clamp(0, most) as u16
            }
        }
    }
}

#[cfg(test)]
mod tests;
