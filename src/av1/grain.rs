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
/// White noise of the size of a template.
fn noise(g: &Grain, depth: usize, seed: u32, used: bool, [w, h]: [usize; 2]) -> Box<Template> {
    let mut out = Box::new([[0; COLS]; ROWS]);
    let mut random = Random(seed);
    let shift = 12 - depth as u32 + g.scale_shift;
    if used {
        for line in &mut out[..h] {
            for v in &mut line[..w] {
                *v = round(GAUSSIAN[random.get(11)] as i32, shift) as i16;
            }
        }
    }
    out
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

fn templates(g: &Grain, s: &Sequence, used: [bool; 3]) -> [Box<Template>; 3] {
    let depth = s.depth;
    let up = depth as u32 - 8;
    let low = -(128 << up);
    let limit = move |v: i32| v.clamp(low, -low - 1);
    let (sx, sy) = (s.sx, s.sy);
    let size = [
        if sx == 1 { 44 } else { COLS },
        if sy == 1 { 38 } else { ROWS },
    ];
    let mut luma = noise(g, depth, g.seed, !g.points[0].is_empty(), [COLS, ROWS]);
    let lag = g.lag;
    // Coefficients of the rows above and of the samples to the left.
    let regress = |t: &Template, c: &[i8; 25], y: usize, x: usize| {
        let mut sum = 0;
        let mut c = c.iter();
        for (dy, line) in t[y - lag..=y].iter().enumerate() {
            let n = if dy == lag { lag } else { 2 * lag + 1 };
            for (v, c) in line[x - lag..][..n].iter().zip(&mut c) {
                sum += *v as i32 * *c as i32;
            }
        }
        sum
    };
    if !g.points[0].is_empty() {
        for y in 3..ROWS {
            for x in 3..COLS - 3 {
                let v =
                    luma[y][x] as i32 + round(regress(&luma, &g.coeffs[0], y, x), g.coeff_shift);
                luma[y][x] = limit(v) as i16;
            }
        }
    }
    let chroma = [1, 2].map(|p| {
        let seed = g.seed ^ [0xb524, 0x49d8][p - 1];
        let mut t = noise(g, depth, seed, used[p], size);
        let c = &g.coeffs[p];
        for y in 3..size[1] {
            for x in 3..size[0] - 3 {
                if !used[p] {
                    break;
                }
                let mut sum = regress(&t, c, y, x);
                if !g.points[0].is_empty() {
                    let (lx, ly) = (((x - 3) << sx) + 3, ((y - 3) << sy) + 3);
                    let mut v = 0;
                    for line in &luma[ly..=ly + sy] {
                        v += line[lx..=lx + sx].iter().map(|&v| v as i32).sum::<i32>();
                    }
                    let v = round(v, (sx + sy) as u32);
                    sum += v * c[2 * lag * (lag + 1)] as i32;
                }
                t[y][x] = limit(t[y][x] as i32 + round(sum, g.coeff_shift)) as i16;
            }
        }
        t
    });

    let [cb, cr] = chroma;
    [luma, cb, cr]
}

type Stripes = [[Vec<i16>; 2]; 3];
fn fill_stripes(
    g: &Grain,
    s: &Sequence,
    templates: &[Box<Template>; 3],
    used: [bool; 3],
    stripes: &mut Stripes,
    n: usize,
    w: usize,
) {
    let depth = s.depth;
    let up = depth as u32 - 8;
    let low = -(128 << up);
    let limit = move |v: i32| v.clamp(low, -low - 1);
    let (sx, sy) = (s.sx, s.sy);
    let wide = w + 64;
    let mut random =
        Random(g.seed ^ ((((n * 37 + 178) & 255) << 8) as u32) ^ ((n * 173 + 105) & 255) as u32);
    for s in &mut *stripes {
        s.swap(0, 1);
    }
    for x in (0..w.div_ceil(2)).step_by(16) {
        let r = random.get(8);
        let (ox, oy) = (r >> 4, r & 15);
        for p in 0..3 {
            if !used[p] {
                continue;
            }
            let (sx, sy) = if p > 0 { (sx, sy) } else { (0, 0) };
            let from_x = if sx == 1 { 6 + ox } else { 9 + ox * 2 };
            let from_y = if sy == 1 { 6 + oy } else { 9 + oy * 2 };
            let at = (x * 2) >> sx;
            for i in 0..34 >> sy {
                let src = &templates[p][from_y + i][from_x..][..34 >> sx];
                let line = &mut stripes[p][1][i * wide + at..][..34 >> sx];
                let mut keep = [0i16; 2];
                let overlap = if g.overlap && x > 0 { 2 >> sx } else { 0 };
                keep[..overlap].copy_from_slice(&line[..overlap]);
                line.copy_from_slice(src);
                for j in 0..overlap {
                    line[j] = limit(mix(keep[j], src[j], j, sx)) as i16;
                }
            }
        }
    }
}
/// Add grain to a picture of the given size.
pub fn apply(g: &Grain, s: &Sequence, planes: &mut [Plane; 3], w: usize, h: usize) {
    let depth = s.depth;
    let up = depth as u32 - 8;
    let low = -(128 << up);
    let limit = move |v: i32| v.clamp(low, -low - 1);
    let (sx, sy) = (s.sx, s.sy);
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

    let templates = templates(g, s, used);
    // Noise of two consecutive stripes; the overlap needs both.
    let wide = w + 64;
    let mut stripes = [0, 1, 2].map(|_| [vec![0i16; wide * 34], vec![0i16; wide * 34]]);
    let mut average = vec![0u16; w + 2];
    for (n, top) in (0..h).step_by(32).enumerate() {
        fill_stripes(g, s, &templates, used, &mut stripes, n, w);
        // Chroma scaling depends on luma without grain.
        for p in [1, 2, 0] {
            if !used[p] {
                continue;
            }
            let (sx, sy) = if p > 0 { (sx, sy) } else { (0, 0) };
            let (pw, ph) = ((w + sx) >> sx, (h + sy) >> sy);
            let first = top >> sy;
            for i in 0..(32 >> sy).min(ph - first) {
                let y = first + i;
                let [old, new] = &mut stripes[p];
                let grain = &mut new[i * wide..][..pw];
                if g.overlap && n > 0 && i < 2 >> sy {
                    let old = &old[(i + (32 >> sy)) * wide..][..pw];
                    for (v, o) in grain.iter_mut().zip(old) {
                        *v = limit(mix(*o, *v, i, sy)) as i16;
                    }
                }
                let table = &tables[p];
                if p == 0 {
                    let line = &mut planes[0].row_mut(y)[..w];
                    add(line, None, grain, table, g.scaling_shift, [min, max_y]);
                    continue;
                }
                let (y_plane, rest) = planes.split_first_mut().unwrap();
                let source = &y_plane.row((y << sy).min(h - 1))[..w];
                if sx == 1 {
                    for (x, a) in average[..pw].iter_mut().enumerate() {
                        let next = source[(2 * x + 1).min(w - 1)];
                        *a = (source[2 * x] + next + 1) >> 1;
                    }
                } else {
                    average[..pw].copy_from_slice(&source[..pw]);
                }
                let line = &mut rest[p - 1].row_mut(y)[..pw];
                if !g.from_luma {
                    let [own, other, offset] = g.mult[p - 1];
                    let (own, other, offset) = (own - 128, other - 128, offset - 256);
                    let max = (256 << up) - 1;
                    for (a, v) in average[..pw].iter_mut().zip(line.iter()) {
                        let sum = *a as i32 * other + *v as i32 * own;
                        *a = ((sum >> 6) + (offset << up)).clamp(0, max) as u16;
                    }
                }
                add(
                    line,
                    Some(&average[..pw]),
                    grain,
                    table,
                    g.scaling_shift,
                    [min, max_uv],
                );
            }
        }
    }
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
    apply(&g, &s, &mut planes, 35, 33);
    assert!(planes[0].row(32)[..35].iter().any(|&v| v != 500));
    for y in 0..33 {
        assert_eq!(planes[0].row(y)[35..], [500; 5]);
    }
    for p in &planes[1..] {
        assert!(p.data.iter().all(|&v| v == 500));
    }
}
