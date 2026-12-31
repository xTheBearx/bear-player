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
fn rows<const T: usize, S: Sample>(
    src: &[S],
    stride: usize,
    step: usize,
    out: &mut [i16],
    (w, h): (usize, usize),
    taps: &Filter<T>,
    (shift, bias): (u32, i32),
) {
    // Loops of known length are much faster for small blocks.
    let run = (src, stride, step, taps, shift, bias);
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
            let mut sum = [0; N];
            for t in 0..T {
                for (s, v) in sum.iter_mut().zip(&lines[t][x * N..][..N]) {
                    *s += taps[t] as i32 * v.get()
                }
            }
            for (o, s) in o.iter_mut().zip(sum) {
                *o = ((s >> shift) - bias) as i16
            }
        }
    }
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
        src: &[u16], stride: usize, step: usize, out: &mut [i16], w: usize, h: usize,
        taps: &Filter<T>, shift: u32,
    ) {
        rows(src, stride, step, out, (w, h), taps, (shift, BIAS))
    }
}
wide! {
    fn both<const T: usize>(
        src: &[u16], stride: usize, out: &mut [i16], w: usize, h: usize,
        across: &Filter<T>, down: &Filter<T>, shift: u32, temp: &mut Temp,
    ) {
        rows(src, stride, 1, &mut temp[..], (w, h + T - 1), across, (shift, BIAS));
        rows(&temp[..], ROW, ROW, out, (w, h), down, (6, 0))
    }
}
/// The part of a plane that a block reads. Outside the limits it is made of
/// the nearest samples.
fn window<'a>(
    p: &'a Plane,
    limits: [i32; 4],
    [x, y, w, h]: [i32; 4],
    clip: Option<[i32; 4]>,
    wrap: i32,
    pad: &'a mut [u16; ROW * ROW],
) -> (&'a [u16], usize) {
    let inside = |[a, b, c, d]: [i32; 4]| x >= a && y >= b && x + w <= c && y + h <= d;
    if inside(limits) && clip.is_none_or(inside) {
        return (&p.data[y as usize * p.stride + x as usize..], p.stride);
    }
    let [x0, y0, x1, y1] = limits;
    let place = |mut at: i32| {
        if let Some([a, _, c, _]) = clip {
            at = at.clamp(a, c - 1)
        }
        if wrap > 0 {
            if at < 0 {
                at += wrap
            } else if at >= p.w as i32 {
                at -= wrap
            }
        }
        at.clamp(x0, x1 - 1) as usize
    };
    // Most columns lie side by side.
    let (mut from, mut to) = (x0.max(x), x1.min(x + w));
    if let Some([a, _, c, _]) = clip {
        from = from.max(a);
        to = to.min(c)
    }
    if from >= to {
        (from, to) = (x, x)
    }
    let (left, right) = ((from - x) as usize, (to - x) as usize);
    let w = w as usize;
    let mut columns = [0; ROW];
    for i in (0..left).chain(right..w) {
        columns[i] = place(x + i as i32)
    }
    for (i, row) in pad
        .as_chunks_mut::<ROW>()
        .0
        .iter_mut()
        .take(h as usize)
        .enumerate()
    {
        let mut at = y + i as i32;
        if let Some([_, b, _, d]) = clip {
            at = at.clamp(b, d - 1)
        }
        let line = &p.data[at.clamp(y0, y1 - 1) as usize * p.stride..][..p.w];
        for i in 0..left {
            row[i] = line[columns[i]]
        }
        if left < right {
            row[left..right].copy_from_slice(&line[from as usize..to as usize])
        }
        for i in right..w {
            row[i] = line[columns[i]]
        }
    }
    (&pad[..], ROW)
}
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
        t: &Target,
        c: usize,
        [x, y, w, h]: [usize; 4],
        v: Vector,
        r: Request,
        room: &mut Room,
        list: usize,
    ) {
        let out = &mut room.mid[list];
        if t.other {
            return self.scaled(t, c, [x, y, w, h], v, r, &mut room.long, out);
        }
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
        if r.ring {
            let near = [ix + (fx >> 3) as i32 - 1, iy + (fy >> 3) as i32 - 1];
            let area = [near[0], near[1], w + 2, h + 2];
            let (src, stride) = window(p, limits, area, None, wrap, &mut room.pad);
            let shift = 14 - self.depth as u32;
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
        let out = &mut out[ONE..];
        let place = Place {
            p,
            limits,
            area: [ix, iy, w, h],
            clip,
            wrap,
            shift: self.depth as u32 - 8,
        };
        if c == 0 {
            let taps = [fx, fy].map(|f| {
                (f != 0).then(|| match f {
                    8 if r.half => &HALF,
                    _ if r.affine => &SMALL[0][f],
                    _ => &LUMA[0][f],
                })
            });
            place.filter(taps, &mut room.pad, &mut room.temp, out)
        } else {
            let taps = [fx << (1 - dx), fy << (1 - dy)].map(|f| (f != 0).then(|| &CHROMA[0][f]));
            place.filter(taps, &mut room.pad, &mut room.temp, out)
        }
    }
    /// Read from a picture of another size.
    #[allow(clippy::too_many_arguments)]
    fn scaled(
        &self,
        t: &Target,
        c: usize,
        [x, y, w, h]: [usize; 4],
        v: Vector,
        r: Request,
        long: &mut Vec<i16>,
        out: &mut Samples,
    ) {
        let (dx, dy) = if c == 0 { (0, 0) } else { self.sub };
        let bits = if c == 0 { 4 } else { 5 };
        // Whole sample and phase of every column or row.
        let line = |at: usize, v: i32, i: usize, d: usize| {
            let scale = t.scale[i] as i64;
            let v = (v << (bits - 4 - if c == 0 { 0 } else { d })) as i64;
            let origin = (self.origin[i] >> d) as i64;
            let mut start = (((at as i64 - origin) << bits) + v) * scale;
            if c > 0 && !self.collocated[i] {
                start += 8 * (scale - (1 << 14))
            }
            let half = 8 << bits;
            let start = start.signum() * ((start.abs() + half) >> (bits + 4));
            let step = (scale + 8) >> 4;
            let frame = (t.pic.window[i] as i64) << 10 >> d;
            let down = 10 - bits;
            move |n: usize| {
                let v = (start + n as i64 * step + frame + (1 << (down - 1))) >> down;
                let v = v.clamp(-1 << 24, 1 << 24);
                ((v >> bits) as i32, (v & ((1 << bits) - 1)) as usize)
            }
        };
        let (column, row) = (line(x, v.x, 0, dx), line(y, v.y, 1, dy));
        let limits = self.limits(t, c);
        let kind = t.scale.map(|s| (s > 20480) as usize + (s > 28672) as usize);
        let shift = self.depth as u32 - 8;
        let p = &t.pic.planes[c];
        let taps = |i: usize, f: usize| -> &[i16] {
            if c > 0 {
                &CHROMA[kind[i]][f]
            } else if f == 8 && r.half && t.scale[i] == 1 << 14 {
                &HALF
            } else if r.affine {
                &SMALL[kind[i]][f]
            } else {
                &LUMA[kind[i]][f]
            }
        };
        let count = if c == 0 { 8 } else { 4 };
        let before = count as i32 / 2 - 1;
        let first = row(0).0 - before;
        let rows = (row(h - 1).0 - first) as usize + count - before as usize;
        long.clear();
        long.resize(rows * w, 0);
        for (j, o) in long.chunks_exact_mut(w).enumerate() {
            let at = (first + j as i32).clamp(limits[1], limits[3] - 1) as usize;
            let s = &p.data[at * p.stride..][..p.w];
            for (i, o) in o.iter_mut().enumerate() {
                let (at, f) = column(i);
                let mut sum = 0;
                for (k, &t) in taps(0, f).iter().enumerate() {
                    let at = (at + k as i32 - before).clamp(limits[0], limits[2] - 1);
                    sum += t as i32 * s[at as usize] as i32
                }
                *o = ((sum >> shift) - BIAS) as i16
            }
        }
        for (j, o) in out[ONE..].chunks_mut(ROW).take(h).enumerate() {
            let (at, f) = row(j);
            let top = (at - before - first) as usize * w;
            let t = taps(1, f);
            for (i, o) in o[..w].iter_mut().enumerate() {
                let sum = t.iter().enumerate();
                let sum: i32 = sum
                    .map(|(k, &t)| t as i32 * long[top + k * w + i] as i32)
                    .sum();
                *o = (sum >> 6) as i16
            }
        }
    }
    /// Read around a block with simple filters for a search, with ten bits.
    pub fn rough(
        &self,
        t: &Target,
        [x, y, w, h]: [usize; 4],
        v: Vector,
        room: &mut Room,
        out: &mut Rough,
    ) {
        let area = [
            x as i32 + (v.x >> 4) - 2,
            y as i32 + (v.y >> 4) - 2,
            w as i32 + 5,
            h as i32 + 5,
        ];
        let p = &t.pic.planes[0];
        let limits = self.limits(t, 0);
        let (src, stride) = window(p, limits, area, None, self.wrap, &mut room.pad);
        bilinear(src, stride, out, w + 4, h + 4, v, self.depth as u32 - 6)
    }
}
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
    fn filter<const T: usize>(
        &self,
        taps: [Option<&Filter<T>>; 2],
        pad: &mut [u16; ROW * ROW],
        temp: &mut Temp,
        out: &mut [i16],
    ) {
        let [mut x, mut y, mut w, mut h] = self.area;
        let size = (w as usize, h as usize);
        if taps[0].is_some() {
            x -= T as i32 / 2 - 1;
            w += T as i32 - 1
        }
        if taps[1].is_some() {
            y -= T as i32 / 2 - 1;
            h += T as i32 - 1
        }
        let (src, stride) = window(self.p, self.limits, [x, y, w, h], self.clip, self.wrap, pad);
        let (w, h) = size;
        let s = self.shift;
        match taps {
            [None, None] => copy(src, stride, out, w, h, 6 - s),
            [Some(a), None] => along(src, stride, 1, out, w, h, a, s),
            [None, Some(b)] => along(src, stride, stride, out, w, h, b, s),
            [Some(a), Some(b)] => both(src, stride, out, w, h, a, b, s, temp),
        }
    }
}
/// Samples around a block of 16x16 for the search of better vectors.
pub const SIDE: usize = 24;
pub type Rough = [i16; SIDE * 20];
wide! {
    fn bilinear(
        src: &[u16], stride: usize, out: &mut Rough, w: usize, h: usize, v: Vector, shift: u32,
    ) {
        if w == 12 {
            blend::<12>(src, stride, out, h, v, shift)
        } else {
            blend::<20>(src, stride, out, h, v, shift)
        }
    }
}
#[inline(always)]
fn blend<const N: usize>(
    src: &[u16],
    stride: usize,
    out: &mut Rough,
    h: usize,
    v: Vector,
    shift: u32,
) {
    let mut temp = [[0u16; N]; 21];
    let (a, b) = ((v.x & 15) as u16, (v.y & 15) as u16);
    for (o, s) in temp.iter_mut().zip(src.chunks(stride)).take(h + 1) {
        let (p, q) = (&s[..N], &s[1..N + 1]);
        for i in 0..N {
            // Half of the sum fits 16 bits, and its last bit has no effect.
            let v = ((16 - a) * p[i] + a * q[i]) >> 1;
            o[i] = (v + (1 << (shift - 2))) >> (shift - 1)
        }
    }
    for (y, o) in out.as_chunks_mut::<SIDE>().0.iter_mut().take(h).enumerate() {
        let (p, q) = (temp[y], temp[y + 1]);
        let mut line = [0i16; N];
        for i in 0..N {
            line[i] = (((16 - b) * p[i] + b * q[i] + 8) >> 4) as i16
        }
        o[..N].copy_from_slice(&line)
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
        plane: &mut [u16], stride: usize, a: &Samples, b: &Samples, w: usize, h: usize, e: Edge,
        depth: usize,
    ) {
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
fn flat(w: usize, h: usize, v: u16) -> Target {
    let pic = Canvas {
        planes: vec![Plane {
            data: vec![v; w * h],
            stride: w,
            w,
            h,
        }],
        window: [0, 0, w as i32, h as i32],
        ..Default::default()
    };
    Target {
        pic: Arc::new(pic),
        poc: 0,
        long: false,
        other: false,
        scale: [1 << 14; 2],
        limits: [0, 0, w as i32, h as i32],
    }
}
#[test]
fn flat_references_stay_flat() {
    let mut t = flat(64, 32, 700);
    let r = Reader {
        depth: 10,
        sub: (1, 1),
        collocated: [true; 2],
        ..Default::default()
    };
    let mut room = Room::default();
    for scale in [None, Some(1 << 14), Some(1 << 15)] {
        t.other = scale.is_some();
        t.scale = [scale.unwrap_or(1 << 14); 2];
        for v in [(0, 0), (-4000, 7), (8, -8), (5, 9000)] {
            let v = Vector { x: v.0, y: v.1 };
            r.block(&t, 0, [16, 8, 16, 8], v, Default::default(), &mut room, 0);
            for row in room.mid[0][ONE..].chunks(ROW).take(8) {
                assert!(row[..16].iter().all(|&v| v as i32 + BIAS == 700 << 4))
            }
        }
    }
}
