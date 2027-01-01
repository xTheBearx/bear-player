//! Film grain synthesis (section 7.18.3 of the specification).
use super::header::{Grain, Sequence};
use super::tables::GAUSSIAN;
use crate::planar::Plane;
use crate::simd::vectorized;

const ROWS: usize = 73;
const COLS: usize = 82;
type Template = [[i16; COLS]; ROWS];

struct Random(u32);
impl Random {
    fn get(&mut self, bits: u32) -> usize {
        let r = self.0;
        let bit = (r ^ (r >> 1) ^ (r >> 3) ^ (r >> 12)) & 1;
        self.0 = (r >> 1) | (bit << 15);
        ((self.0 >> (16 - bits)) & ((1 << bits) - 1)) as usize
    }
}
fn round(v: i32, n: u32) -> i32 {
    (v + (1 << n >> 1)) >> n
}

struct Synthesis<'a> {
    g: &'a Grain,
    s: &'a Sequence,
    used: [bool; 3],
}
impl Synthesis<'_> {
    fn limit(&self, v: i32) -> i16 {
        let low = -(128 << (self.s.depth - 8));
        v.clamp(low, -low - 1) as i16
    }
    fn sub(&self, p: usize) -> (usize, usize) {
        if p > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        }
    }
    /// White noise of the size of a template.
    fn noise(&self, seed: u32, used: bool, [w, h]: [usize; 2]) -> Box<Template> {
        let mut out = Box::new([[0; COLS]; ROWS]);
        let mut random = Random(seed);
        let shift = 12 - self.s.depth as u32 + self.g.scale_shift;
        if used {
            for line in &mut out[..h] {
                for v in &mut line[..w] {
                    *v = round(GAUSSIAN[random.get(11)] as i32, shift) as i16;
                }
            }
        }
        out
    }
}
/// Table from sample values, a value per step of 1/256, to noise scale.
fn scaling(points: &[[u8; 2]], depth: usize) -> Vec<u8> {
    let mut coarse = [0i32; 257];
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        coarse[..first[0] as usize].fill(first[1] as i32);
        for pair in points.windows(2) {
            let [x0, y0] = pair[0].map(|v| v as i32);
            let [x1, y1] = pair[1].map(|v| v as i32);
            let dx = (x1 - x0).max(1);
            let delta = (y1 - y0) * ((65536 + (dx >> 1)) / dx);
            for x in 0..dx {
                coarse[(x0 + x) as usize & 255] = y0 + ((x * delta + 32768) >> 16);
            }
        }
        coarse[last[0] as usize..].fill(last[1] as i32);
    }
    let up = depth as u32 - 8;
    (0..256usize << up)
        .map(|v| {
            let (x, rest) = (v >> up, (v & ((1 << up) - 1)) as i32);
            let next = coarse[(x + 1).min(255)];
            (coarse[x] + round((next - coarse[x]) * rest, up)) as u8
        })
        .collect()
}

impl Synthesis<'_> {
    fn templates(&self) -> [Box<Template>; 3] {
        let g = self.g;
        let mut luma = self.noise(g.seed, !g.points[0].is_empty(), [COLS, ROWS]);
        if !g.points[0].is_empty() {
            for y in 3..ROWS {
                for x in 3..COLS - 3 {
                    let v = luma[y][x] as i32 + round(self.regress(&luma, 0, y, x), g.coeff_shift);
                    luma[y][x] = self.limit(v);
                }
            }
        }

        let [cb, cr] = [1, 2].map(|p| self.chroma_template(p, &luma));
        [luma, cb, cr]
    }
    // Coefficients of the rows above and of the samples to the left.
    fn regress(&self, t: &Template, p: usize, y: usize, x: usize) -> i32 {
        let c = &self.g.coeffs[p];
        let lag = self.g.lag;
        let mut sum = 0;
        let mut c = c.iter();
        for (dy, line) in t[y - lag..=y].iter().enumerate() {
            let n = if dy == lag { lag } else { 2 * lag + 1 };
            for (v, c) in line[x - lag..][..n].iter().zip(&mut c) {
                sum += *v as i32 * *c as i32;
            }
        }
        sum
    }
    fn luma_term(&self, luma: &Template, p: usize, x: usize, y: usize) -> i32 {
        let g = self.g;
        if g.points[0].is_empty() {
            return 0;
        }
        let (sx, sy) = self.sub(p);
        let lag = g.lag;
        let (lx, ly) = (((x - 3) << sx) + 3, ((y - 3) << sy) + 3);
        let mut v = 0;
        for line in &luma[ly..=ly + sy] {
            v += line[lx..=lx + sx].iter().map(|&v| v as i32).sum::<i32>();
        }
        let v = round(v, (sx + sy) as u32);

        v * g.coeffs[p][2 * lag * (lag + 1)] as i32
    }
    fn chroma_template(&self, p: usize, luma: &Template) -> Box<Template> {
        let g = self.g;
        let (sx, sy) = self.sub(p);
        let size = [
            if sx == 1 { 44 } else { COLS },
            if sy == 1 { 38 } else { ROWS },
        ];
        let seed = g.seed ^ [0xb524, 0x49d8][p - 1];
        let mut t = self.noise(seed, self.used[p], size);

        if !self.used[p] {
            return t;
        }
        for y in 3..size[1] {
            for x in 3..size[0] - 3 {
                let sum = self.regress(&t, p, y, x) + self.luma_term(luma, p, x, y);
                t[y][x] = self.limit(t[y][x] as i32 + round(sum, g.coeff_shift));
            }
        }
        t
    }
}
type Stripes = [[Vec<i16>; 2]; 3];

struct Picture<'a> {
    model: Synthesis<'a>,
    templates: [Box<Template>; 3],
    tables: [Vec<u8>; 3],
    size: [usize; 2],
    bounds: [[i32; 2]; 2],
}
impl Picture<'_> {
    fn fill_stripes(&self, stripes: &mut Stripes, n: usize) {
        let [w, _] = self.size;
        let g = self.model.g;
        let mut random = Random(
            g.seed ^ ((((n * 37 + 178) & 255) << 8) as u32) ^ ((n * 173 + 105) & 255) as u32,
        );
        for s in &mut *stripes {
            s.swap(0, 1);
        }
        for x in (0..w.div_ceil(2)).step_by(16) {
            let r = random.get(8);
            let (ox, oy) = (r >> 4, r & 15);

            for (p, stripe) in stripes.iter_mut().enumerate() {
                if self.model.used[p] {
                    self.copy_block(&mut stripe[1], p, x, (ox, oy));
                }
            }
        }
    }
    fn copy_block(&self, stripe: &mut [i16], p: usize, x: usize, (ox, oy): (usize, usize)) {
        let (sx, sy) = self.model.sub(p);
        let wide = self.size[0] + 64;
        let from_x = if sx == 1 { 6 + ox } else { 9 + ox * 2 };
        let from_y = if sy == 1 { 6 + oy } else { 9 + oy * 2 };
        let at = (x * 2) >> sx;
        for i in 0..34 >> sy {
            let src = &self.templates[p][from_y + i][from_x..][..34 >> sx];
            let line = &mut stripe[i * wide + at..][..34 >> sx];
            let mut keep = [0i16; 2];
            let overlap = if self.model.g.overlap && x > 0 {
                2 >> sx
            } else {
                0
            };
            keep[..overlap].copy_from_slice(&line[..overlap]);
            line.copy_from_slice(src);
            for j in 0..overlap {
                line[j] = self.model.limit(mix(keep[j], src[j], j, sx));
            }
        }
    }
    fn render(&self, planes: &mut [Plane; 3]) {
        let [w, h] = self.size;
        // Noise of two consecutive stripes; the overlap needs both.
        let wide = w + 64;
        let mut stripes = [0, 1, 2].map(|_| [vec![0i16; wide * 34], vec![0i16; wide * 34]]);
        let mut average = vec![0u16; w + 2];
        for (n, top) in (0..h).step_by(32).enumerate() {
            self.fill_stripes(&mut stripes, n);
            // Chroma scaling depends on luma without grain.
            for p in [1, 2, 0] {
                if self.model.used[p] {
                    self.apply_plane(planes, &mut stripes[p], &mut average, (top, p));
                }
            }
        }
    }
    fn apply_plane(
        &self,
        planes: &mut [Plane; 3],
        stripe: &mut [Vec<i16>; 2],
        average: &mut [u16],
        (top, p): (usize, usize),
    ) {
        let g = self.model.g;
        let [w, h] = self.size;
        let (sx, sy) = self.model.sub(p);
        let (pw, ph) = ((w + sx) >> sx, (h + sy) >> sy);
        let first = top >> sy;
        for i in 0..(32 >> sy).min(ph - first) {
            let y = first + i;

            let grain = self.row(stripe, (pw, sy), top, i);
            let table = &self.tables[p];
            let bounds = self.bounds[(p > 0) as usize];
            let (line, by) = if p == 0 {
                (&mut planes[0].row_mut(y)[..w], None)
            } else {
                let line = self.chroma(planes, &mut average[..pw], (p, y));
                (line, Some(&average[..pw]))
            };
            add(line, by, grain, table, g.scaling_shift, bounds);
        }
    }
    fn row<'a>(
        &self,
        stripe: &'a mut [Vec<i16>; 2],
        (pw, sy): (usize, usize),
        top: usize,
        i: usize,
    ) -> &'a mut [i16] {
        let wide = self.size[0] + 64;
        let [old, new] = stripe;
        let grain = &mut new[i * wide..][..pw];
        if self.model.g.overlap && top > 0 && i < 2 >> sy {
            let old = &old[(i + (32 >> sy)) * wide..][..pw];
            for (v, o) in grain.iter_mut().zip(old) {
                *v = self.model.limit(mix(*o, *v, i, sy));
            }
        }

        grain
    }
    fn chroma<'a>(
        &self,
        planes: &'a mut [Plane; 3],
        average: &mut [u16],
        (p, y): (usize, usize),
    ) -> &'a mut [u16] {
        let [w, h] = self.size;
        let (sx, sy) = self.model.sub(p);
        let pw = average.len();
        let (y_plane, rest) = planes.split_first_mut().unwrap();
        let source = &y_plane.row((y << sy).min(h - 1))[..w];

        horizontal(source, average, sx);
        let line = &mut rest[p - 1].row_mut(y)[..pw];

        let g = self.model.g;
        let up = self.model.s.depth as u32 - 8;
        if !g.from_luma {
            let [own, other, offset] = g.mult[p - 1];
            let (own, other, offset) = (own - 128, other - 128, offset - 256);
            let max = (256 << up) - 1;
            for (a, v) in average.iter_mut().zip(line.iter()) {
                let sum = *a as i32 * other + *v as i32 * own;
                *a = ((sum >> 6) + (offset << up)).clamp(0, max) as u16;
            }
        }

        line
    }
}

fn horizontal(source: &[u16], average: &mut [u16], sx: usize) {
    let w = source.len();
    let pw = average.len();
    if sx == 1 {
        for (x, a) in average[..pw].iter_mut().enumerate() {
            let next = source[(2 * x + 1).min(w - 1)];
            *a = (source[2 * x] + next + 1) >> 1;
        }
    } else {
        average[..pw].copy_from_slice(&source[..pw]);
    }
}
#[test]
fn odd_chroma_row_repeats_the_final_luma_sample() {
    let mut line = [0; 3];
    horizontal(&[4, 7, 15, 9, 255], &mut line, 1);
    assert_eq!(line, [6, 12, 255]);
}
/// Add grain to a picture of the given size.
pub fn apply(g: &Grain, s: &Sequence, planes: &mut [Plane; 3], size: [usize; 2]) {
    let depth = s.depth;
    let up = depth as u32 - 8;
    let used: [bool; 3] = std::array::from_fn(|p| {
        p < s.planes() && (!g.points[p].is_empty() || p > 0 && g.from_luma)
    });
    let tables: [Vec<u8>; 3] =
        std::array::from_fn(|p| scaling(&g.points[if g.from_luma { 0 } else { p }], depth));
    let [max_y, max_uv] = if g.clip {
        let rgb = s.color.is_some_and(|c| c[2] == 0);
        [235, if rgb { 235 } else { 240 }].map(|v| v << up)
    } else {
        [(256 << up) - 1; 2]
    };
    let min = if g.clip { 16 << up } else { 0 };

    let model = Synthesis { g, s, used };
    let templates = model.templates();
    let bounds = [[min, max_y], [min, max_uv]];
    Picture {
        model,
        templates,
        tables,
        size,
        bounds,
    }
    .render(planes);
}
/// Blend grain of overlapping blocks; `i` is the distance into the newer one.
fn mix(old: i16, new: i16, i: usize, sub: usize) -> i32 {
    let (a, b) = match (sub, i) {
        (1, _) => (23, 22),
        (_, 0) => (27, 17),
        _ => (17, 27),
    };
    round(old as i32 * a + new as i32 * b, 5)
}
vectorized! {
    fn add(line: &mut [u16],
        by: Option<&[u16]>,
        grain: &[i16], table: &[u8], shift: u32, range: [i32; 2]) {
        let half = 1 << shift >> 1;
        let mask = table.len() - 1;
        for (i, (v, g)) in line.iter_mut().zip(grain).enumerate() {
            let at = match by {
                Some(b) => b[i],
                None => *v,
            };
            let noise = (table[at as usize & mask] as i32 * *g as i32 + half) >> shift;
            *v = (*v as i32 + noise).clamp(range[0], range[1]) as u16;
        }
    }
}

#[test]
fn grain_respects_inactive_chroma_and_padding_in_odd_stripes() {
    let g = Grain {
        seed: 17,
        scaling_shift: 8,
        coeff_shift: 6,
        overlap: true,
        points: [vec![[0, 100]], vec![], vec![]],
        ..Grain::default()
    };
    let s = Sequence {
        depth: 10,
        sx: 1,
        sy: 1,
        ..Sequence::default()
    };
    let mut planes = std::array::from_fn(|_| Plane {
        w: 35,
        h: 33,
        stride: 40,
        data: vec![500; 40 * 33],
    });
    apply(&g, &s, &mut planes, [35, 33]);
    assert!(planes[0].row(32)[..35].iter().any(|&v| v != 500));
    for y in 0..33 {
        assert_eq!(planes[0].row(y)[35..], [500; 5]);
    }
    for p in &planes[1..] {
        assert!(p.data.iter().all(|&v| v == 500));
    }
}
