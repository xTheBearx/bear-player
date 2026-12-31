// Display-only filter. Never replace decoded samples in the reference buffer.
#[derive(Default)]
pub(crate) struct Adaptive {
    mode: usize,
    previous: Vec<u8>,
    output: Vec<u8>,
    last: Option<usize>,
}

impl Adaptive {
    const MODES: [&str; 4] = ["Adaptive", "Weave", "Bob", "Blend"];

    pub(super) fn options(&self) -> super::choices::List {
        super::choices::List::new(
            super::choices::Kind::Deinterlace,
            "Deinterlace",
            self.mode,
            Self::MODES,
        )
    }

    pub fn name(&self) -> &'static str {
        Self::MODES[self.mode]
    }
    pub fn cycle(&mut self) {
        self.select((self.mode + 1) % Self::MODES.len());
    }
    pub(super) fn select(&mut self, mode: usize) {
        self.mode = mode;
        self.reset();
    }
    /// Whether a picture is changed, by the field that comes first.
    pub fn wanted(&self, order: Option<usize>) -> bool {
        order.is_some() && self.mode != 1
    }
    pub fn reset(&mut self) {
        self.last = None;
    }
    pub fn pixels<'a>(&'a self, raw: &'a [u8]) -> &'a [u8] {
        if self.last.is_some() && self.output.len() == raw.len() {
            &self.output
        } else {
            raw
        }
    }

    fn blend_fields(&mut self, keep: usize, h: usize, stride: usize, src: &[u8]) {
        for y in 0..h {
            if self.mode == 2 && y % 2 == keep {
                continue;
            }
            let a = if y == 0 { 1.min(h - 1) } else { y - 1 };
            let b = if y + 1 == h { a } else { y + 1 };
            for x in 0..stride {
                let sum = src[a * stride + x] as u16 + src[b * stride + x] as u16;
                self.output[y * stride + x] = if self.mode == 2 {
                    sum.div_ceil(2) as u8
                } else {
                    ((sum + 2 * src[y * stride + x] as u16 + 2) / 4) as u8
                };
            }
        }
    }
    pub fn update(
        &mut self,
        index: usize,
        order: Option<usize>,
        (w, h): (usize, usize),
        src: &[u8],
    ) {
        let Some(keep) = order.filter(|_| self.mode != 1) else {
            self.reset();
            return;
        };
        if self.last == Some(index) {
            return;
        }
        let temporal = self.last.and_then(|n| n.checked_add(1)) == Some(index)
            && self.previous.len() == src.len();
        self.output.clear();
        self.output.extend_from_slice(src);
        let stride = 3 * w;
        if self.mode >= 2 {
            self.blend_fields(keep, h, stride, src);
            self.last = Some(index);
            return;
        }

        self.refine(src, (w, h), keep, temporal);
        self.previous.clear();
        self.previous.extend_from_slice(src);
        self.last = Some(index);
    }

    fn refine(&mut self, src: &[u8], (w, h): (usize, usize), keep: usize, temporal: bool) {
        let stride = 3 * w;
        for y in (1 + keep..h.saturating_sub(1)).step_by(2) {
            for x in 0..w {
                let i = y * stride + x * 3;
                let (a, b) = (i - stride, i + stride);
                let v = luma(src, i);
                let (up, down) = (luma(src, a), luma(src, b));
                // A one-line extremum indicates combing. Preserve stable fine
                // detail and ordinary edges, even during motion elsewhere.
                if (v - up) * (v - down) < 100 {
                    continue;
                }
                if temporal
                    && [a, i, b]
                        .into_iter()
                        .all(|k| (luma(src, k) - luma(&self.previous, k)).abs() < 6)
                {
                    continue;
                }
                let pair = best_pair(src, (a, b), (up - down).abs(), x > 0 && x + 1 < w);
                for j in 0..3 {
                    self.output[i + j] =
                        (src[pair.0 + j] as u16 + src[pair.1 + j] as u16).div_ceil(2) as u8;
                }
            }
        }
    }
}
fn luma(data: &[u8], i: usize) -> i32 {
    (77 * data[i] as i32 + 150 * data[i + 1] as i32 + 29 * data[i + 2] as i32) >> 8
}
fn best_pair(src: &[u8], (a, b): (usize, usize), mut score: i32, diagonal: bool) -> (usize, usize) {
    let mut pair = (a, b);
    if diagonal {
        for (u, d) in [(a - 3, b + 3), (a + 3, b - 3)] {
            let cost = (luma(src, u) - luma(src, d)).abs() + 4;
            if cost < score {
                score = cost;
                pair = (u, d)
            }
        }
    }
    pair
}

#[test]
fn motion_and_static_detail() {
    let mut d = Adaptive::default();
    for keep in 0..2 {
        let raw: Vec<u8> = (0..8)
            .flat_map(|row| [if row % 2 == keep { 20 } else { 200 }; 12])
            .collect();
        d.reset();
        d.update(0, Some(keep), (4, 8), &[20; 96]);
        d.update(1, Some(keep), (4, 8), &raw);
        assert!(d.pixels(&raw)[12..84].iter().all(|&v| v == 20));
        d.update(2, Some(keep), (4, 8), &raw);
        assert_eq!(d.pixels(&raw), raw);
        d.update(3, None, (4, 8), &raw);
        assert_eq!(d.pixels(&raw), raw);
    }
}

#[test]
fn bob_and_blend() {
    let mut d = Adaptive::default();
    let raw = [0, 0, 0, 200, 200, 200, 0, 0, 0];
    d.cycle();
    d.cycle();
    d.update(0, Some(0), (1, 3), &raw);
    assert_eq!(d.output, [0; 9]);
    d.cycle();
    d.update(0, Some(0), (1, 3), &raw);
    assert_eq!(d.output, [100; 9]);
}

#[test]
fn combing_uses_the_closest_diagonal_without_crossing_image_edges() {
    let raw: Vec<_> = [15, 90, 90, 220, 220, 220, 90, 120, 15]
        .into_iter()
        .flat_map(|v| [v; 3])
        .collect();
    let mut d = Adaptive::default();
    d.update(0, Some(0), (3, 3), &raw);
    assert_eq!(&d.output[9..18], &[53, 53, 53, 15, 15, 15, 53, 53, 53]);
}
