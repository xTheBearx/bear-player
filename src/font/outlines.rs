//! Trace and rasterize the line segments of a glyph.

use super::*;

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
    let mut points = vec![[0.; 2]; count];
    for (axis, (small, same)) in [(2, 16), (4, 32)].into_iter().enumerate() {
        let mut v = 0.;
        for (p, f) in points.iter_mut().zip(&flags) {
            if f & small != 0 {
                let d = *b.get(at)? as f32;
                at += 1;
                v += if f & same != 0 { d } else { -d }
            } else if f & same == 0 {
                v += signed(b, at)?;
                at += 2
            }
            p[axis] = v
        }
    }
    let mut first = 0;
    for i in 0..contours {
        let end = short(b, 10 + 2 * i)? + 1;
        let ring = points.get(first..end)?;
        let on = |k: usize| flags[first + k % ring.len()] & 1 != 0;
        let point = |k: usize| place(ring[k % ring.len()]);
        let between = |a: Point, b: Point| [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.];
        if ring.len() > 1 {
            // Begin at a point of the line, or between two that bend it.
            let begin = (0..ring.len()).find(|&k| on(k));
            let start = begin.map_or_else(|| between(point(0), point(1)), point);
            let begin = begin.unwrap_or(0);
            pen.start(start)?;
            let mut bend = None;
            for k in begin + 1..=begin + ring.len() {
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
            pen.close()
        }
        first = end
    }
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
        let m = Metrics {
            xmin: left as i32,
            ymin: low as i32,
            width,
            height,
            advance_width: 0.,
        };
        Some((m, mask))
    }
}
