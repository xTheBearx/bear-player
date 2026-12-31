//! Trace and rasterize the line segments of a glyph.
use super::coverage::cover;
use super::data::{short, signed};

const POINTS: usize = 20_000;
const SIDE: f32 = 1024.;

pub(super) type Point = [f32; 2];

/// The place and the size of a drawn letter.
#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    /// Left edge relative to the pen position, in pixels.
    pub xmin: i32,
    /// The lowest row, counted from the baseline upwards.
    pub ymin: i32,
    /// Width of the rasterised glyph in pixels.
    pub width: usize,
    /// Height of the rasterised glyph in pixels.
    pub height: usize,
    /// Horizontal distance in pixels to advance the pen for the next glyph.
    pub advance_width: f32,
}

/// Draws a TrueType glyph that has points of its own.
pub(super) fn simple(
    b: &[u8],
    contours: usize,
    place: impl Fn(Point) -> Point,
    pen: &mut Pen,
) -> Option<()> {
    if contours == 0 {
        return Some(());
    }
    let count = short(b, 10 + 2 * (contours - 1))? + 1;
    if count > POINTS {
        return None;
    }
    let mut at = 10 + 2 * contours;
    at += 2 + short(b, at)?;

    let (flags, at) = point_flags(b, count, at)?;
    let points = coordinates(b, &flags, at)?;
    let mut first = 0;
    for i in 0..contours {
        let end = short(b, 10 + 2 * i)? + 1;
        let ring = points.get(first..end)?;
        if ring.len() > 1 {
            let point = |k: usize| place(ring[k % ring.len()]);
            trace(&flags[first..end], &point, pen)?;
        }
        first = end
    }
    Some(())
}

fn point_flags(b: &[u8], count: usize, mut at: usize) -> Option<(Vec<u8>, usize)> {
    let mut flags = Vec::with_capacity(count);
    while flags.len() < count {
        let f = *b.get(at)?;
        at += 1;
        flags.push(f);
        if f & 8 != 0 {
            let more = *b.get(at)? as usize;
            at += 1;
            flags.resize((flags.len() + more).min(count), f)
        }
    }
    Some((flags, at))
}

fn delta(b: &[u8], at: &mut usize, f: u8, (small, same): (u8, u8)) -> Option<f32> {
    if f & small != 0 {
        let d = *b.get(*at)? as f32;
        *at += 1;
        Some(if f & same != 0 { d } else { -d })
    } else if f & same == 0 {
        let d = signed(b, *at)?;
        *at += 2;
        Some(d)
    } else {
        Some(0.)
    }
}
fn coordinates(b: &[u8], flags: &[u8], mut at: usize) -> Option<Vec<Point>> {
    let mut points = vec![[0.; 2]; flags.len()];
    for (axis, mask) in [(2, 16), (4, 32)].into_iter().enumerate() {
        let mut v = 0.;
        for (p, f) in points.iter_mut().zip(flags) {
            v += delta(b, &mut at, *f, mask)?;
            p[axis] = v
        }
    }

    Some(points)
}
fn trace(flags: &[u8], point: &impl Fn(usize) -> Point, pen: &mut Pen) -> Option<()> {
    let on = |k: usize| flags[k % flags.len()] & 1 != 0;
    let between = |a: Point, b: Point| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
    // Begin at a point of the line, or between two that bend it.
    let begin = (0..flags.len()).find(|&k| on(k));
    let start = begin.map_or_else(|| between(point(0), point(1)), point);
    let begin = begin.unwrap_or(0);
    pen.start(start)?;
    let mut bend = None;
    for k in begin + 1..=begin + flags.len() {
        let p = point(k);
        match (on(k), bend.take()) {
            (true, None) => pen.line(p)?,
            (true, Some(c)) => pen.quad(c, p)?,
            (false, None) => bend = Some(p),
            (false, Some(c)) => {
                pen.quad(c, between(c, p))?;
                bend = Some(p)
            }
        }
    }
    if let Some(c) = bend {
        pen.quad(c, start)?
    }
    pen.close();
    Some(())
}
/// Collects the lines of a letter in pixels.
pub(super) struct Pen {
    scale: f32,
    lines: Vec<[Point; 2]>,
    first: Point,
    last: Point,
}
impl Pen {
    pub(super) fn new(scale: f32) -> Self {
        Self {
            scale,
            lines: vec![],
            first: [0.; 2],
            last: [0.; 2],
        }
    }
    fn scaled(&self, p: Point) -> Point {
        p.map(|v| v * self.scale)
    }
    fn push(&mut self, p: Point) -> Option<()> {
        if self.lines.len() >= POINTS || !p[0].is_finite() || !p[1].is_finite() {
            return None;
        }
        self.lines.push([self.last, p]);
        self.last = p;
        Some(())
    }
    pub(super) fn start(&mut self, p: Point) -> Option<()> {
        let p = self.scaled(p);
        (self.first, self.last) = (p, p);
        (p[0].is_finite() && p[1].is_finite()).then_some(())
    }
    pub(super) fn close(&mut self) {
        if self.last != self.first {
            let _ = self.push(self.first);
        }
    }
    pub(super) fn line(&mut self, p: Point) -> Option<()> {
        self.push(self.scaled(p))
    }
    pub(super) fn quad(&mut self, c: Point, p: Point) -> Option<()> {
        // The same curve with two points that bend it.
        let [a, c, p] = [self.last, self.scaled(c), self.scaled(p)];
        let near = |v: Point| [0, 1].map(|i| v[i] + (c[i] - v[i]) * 2. / 3.);
        self.bend([a, near(a), near(p), p])
    }
    pub(super) fn cubic(&mut self, a: Point, b: Point, p: Point) -> Option<()> {
        self.bend([self.last, self.scaled(a), self.scaled(b), self.scaled(p)])
    }
    fn bend(&mut self, [a, b, c, d]: [Point; 4]) -> Option<()> {
        // Lines that stay within a thirtieth of a pixel.
        let away =
            |p: Point, q: Point, r: Point| (p[0] - 2. * q[0] + r[0]).hypot(p[1] - 2. * q[1] + r[1]);
        let most = away(a, b, c).max(away(b, c, d));
        let count = (most * 0.75 * 30.).sqrt().ceil().clamp(1., 48.) as usize;
        for k in 1..count {
            let t = k as f32 / count as f32;
            let u = 1. - t;
            self.push([0, 1].map(|i| {
                u * u * u * a[i] + 3. * u * u * t * b[i] + 3. * u * t * t * c[i] + t * t * t * d[i]
            }))?
        }
        self.push(d)
    }
    pub(super) fn fill(&self) -> Option<(Metrics, Vec<u8>)> {
        let points = || self.lines.iter().flatten();
        let [left, low] = [0, 1].map(|i| points().map(|p| p[i]).fold(f32::MAX, f32::min).floor());
        let [right, top] = [0, 1].map(|i| points().map(|p| p[i]).fold(f32::MIN, f32::max).ceil());
        let (w, h) = (right - left, top - low);
        if self.lines.is_empty() || !(1. ..=SIDE).contains(&w) || !(1. ..=SIDE).contains(&h) {
            return None;
        }
        let (width, height) = (w as usize, h as usize);
        let mask = self.raster([left, top], [width, height]);
        let m = Metrics {
            xmin: left as i32,
            ymin: low as i32,
            width,
            height,
            advance_width: 0.,
        };
        Some((m, mask))
    }

    fn raster(&self, [left, top]: Point, [width, height]: [usize; 2]) -> Vec<u8> {
        let (w, h) = (width as f32, height as f32);
        // Every row has room for what lies right of its last pixel.
        let row = width + 2;
        let mut sums = vec![0f32; row * height];
        for line in &self.lines {
            let [a, b] = line.map(|[x, y]| [(x - left).clamp(0., w), (top - y).clamp(0., h)]);
            if a[1] == b[1] {
                continue;
            }
            let (sign, a, b) = if a[1] < b[1] { (1., a, b) } else { (-1., b, a) };
            let slope = (b[0] - a[0]) / (b[1] - a[1]);
            let rows = sums.chunks_exact_mut(row).enumerate();
            for (y, cells) in rows.skip(a[1] as usize).take_while(|r| (r.0 as f32) < b[1]) {
                let (from, to) = (a[1].max(y as f32), b[1].min(y as f32 + 1.));
                let at = |v: f32| (a[0] + (v - a[1]) * slope).clamp(0., w);
                cover(cells, at(from), at(to), (to - from) * sign)
            }
        }
        let mut mask = Vec::with_capacity(width * height);
        for cells in sums.chunks_exact(row) {
            let mut sum = 0f32;
            mask.extend(cells[..width].iter().map(|v| {
                sum += v;
                (sum.abs() * 255.9).min(255.) as u8
            }))
        }
        mask
    }
}

#[test]
fn repeated_flags_keep_the_start_of_the_coordinate_stream() {
    let data = [0x3f, 1, 0x07, 2, 3, 4, 4, 6, 8];
    let (flags, at) = point_flags(&data, 3, 0).unwrap();
    assert_eq!(flags, [0x3f, 0x3f, 7]);
    assert_eq!(at, 3);
    let points = coordinates(&data, &flags, at).unwrap();
    assert_eq!(points, [[2., 4.], [5., 10.], [1., 2.]]);
    assert_eq!(coordinates(&data[..8], &flags, at), None);
    assert_eq!(point_flags(&data[..1], 3, 0), None);
}
