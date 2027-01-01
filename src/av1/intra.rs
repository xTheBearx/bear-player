//! Intra prediction (sections 7.11.2, 7.11.4 and 7.11.5 of the specification).
use super::block::modes;
use super::paint::Paint;
use super::tables::*;
use crate::simd::vectorized;
mod angles;
use angles::{angular, filter_edges};

/// Neighbouring samples; index `AT` is the sample next to the block corner.
const AT: usize = 16;
type Border = [u16; 352];
static SMOOTH: [&[u8]; 5] = [&SMOOTH_4, &SMOOTH_8, &SMOOTH_16, &SMOOTH_32, &SMOOTH_64];
static ANGLES: [i32; 9] = [0, 90, 180, 45, 135, 113, 157, 203, 67];

/// Where a block is predicted and which neighbours exist.
#[derive(Clone, Copy)]
pub struct Place {
    pub plane: usize,
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub left: bool,
    pub above: bool,
}

struct Edges {
    top: Border,
    side: Border,
    max: [usize; 2],
}
type Output<'a> = (&'a mut [u16], usize);
impl Paint<'_> {
    pub fn predict_intra(&mut self, p: Place, mode: u8) {
        let (plane, w, h) = (p.plane, p.w, p.h);
        let depth = self.s.depth;
        let directional = (modes::V..=modes::D67).contains(&mode);
        let extend = directional && !(plane == 0 && self.b.filter_intra.is_some());
        let n = if extend { w + h } else { w.max(h) };

        let mut edges = self.neighbours(p, n);
        let stride = self.planes[plane].stride;
        let out = &mut self.planes[plane].data[p.y * stride + p.x..];
        if plane == 0
            && let Some(kind) = self.b.filter_intra
        {
            recursive((out, stride), [w, h], &edges, (kind, (1 << depth) - 1));
            return;
        }
        let (a, l) = (&edges.top[AT..AT + n], &edges.side[AT..AT + n]);
        let corner = edges.top[AT - 1];
        let near = [p.above.then_some(a), p.left.then_some(l)];
        match mode {
            modes::DC => dc((out, stride), [w, h], near, depth),
            modes::SMOOTH => smooth(out, stride, w, h, a, l),
            modes::SMOOTH_V => smooth_v(out, stride, w, h, a, l),
            modes::SMOOTH_H => smooth_h(out, stride, w, h, a, l),
            modes::PAETH => paeth(out, stride, w, h, a, l, corner),

            _ => self.predict_direction(p, mode, &mut edges),
        }
    }
    fn predict_direction(&mut self, p: Place, mode: u8, edges: &mut Edges) {
        let (plane, w, h) = (p.plane, p.w, p.h);
        let stride = self.planes[plane].stride;
        let at = p.y * stride + p.x;
        let out = &mut self.planes[plane].data[at..];
        let (a, l) = (&edges.top[AT..], &edges.side[AT..]);
        let delta = self.b.angle[(plane > 0) as usize];
        let angle = ANGLES[mode as usize] + delta * 3;
        match angle {
            90 => {
                for line in out.chunks_mut(stride).take(h) {
                    line[..w].copy_from_slice(&a[..w]);
                }
            }
            180 => {
                for (line, v) in out.chunks_mut(stride).zip(&l[..h]) {
                    line[..w].fill(*v);
                }
            }
            _ => {
                let mut up = [false; 2];
                if self.s.intra_edge {
                    let smooth = self.smooth_neighbour(plane);
                    up = filter_edges(edges, p, angle, (smooth, self.s.depth));
                }
                let out = &mut self.planes[plane].data[at..];
                angular((out, stride), [w, h], edges, (angle, up));
            }
        }
    }

    fn limits(&self, p: Place) -> ([usize; 2], [bool; 2]) {
        let (plane, x, y, w, h) = (p.plane, p.x, p.y, p.w, p.h);
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let max_x = ((self.h.mi_cols * 4) >> sx) - 1;
        let max_y = ((self.h.mi_rows * 4) >> sy) - 1;
        let mask = if self.s.sb128 { 31 } else { 15 };
        let (row, col) = ((y / 4) & (mask >> sy), (x / 4) & (mask >> sx));
        // Bit and row 0 of the map lie just outside the superblock.
        let map = &self.t.decoded.0[plane];
        let above_right = map[row] >> (col + 1 + w / 4) & 1 != 0;
        let below_left = map[row + 1 + h / 4] >> col & 1 != 0;

        ([max_x + 1 - x, max_y + 1 - y], [above_right, below_left])
    }
    /// Extend the available edges and return the number of picture samples remaining.
    fn neighbours(&self, p: Place, n: usize) -> Edges {
        let (max, [above_right, below_left]) = self.limits(p);
        let (plane, x, y) = (p.plane, p.x, p.y);
        let depth = self.s.depth;
        let stride = self.planes[plane].stride;
        let data = &self.planes[plane].data;
        let at = y * stride + x;

        let (mut top, mut side) = ([0; 352], [0; 352]);
        self.top_border(p, &mut top[AT..AT + n], above_right, max[0]);
        self.side_border(p, &mut side[AT..AT + n], below_left, max[1]);
        let corner = match (p.above, p.left) {
            (true, true) => data[at - stride - 1],
            (true, false) => data[at - stride],
            (false, true) => data[at - 1],
            _ => 1 << (depth - 1),
        };
        top[AT - 1] = corner;
        side[AT - 1] = corner;

        Edges { top, side, max }
    }
    fn top_border(&self, p: Place, t: &mut [u16], above_right: bool, max: usize) {
        let (plane, x, y, w) = (p.plane, p.x, p.y, p.w);
        let (above, left, depth) = (p.above, p.left, self.s.depth);
        let stride = self.planes[plane].stride;
        let data = &self.planes[plane].data;
        let at = y * stride + x;
        if above {
            let have = (if above_right { 2 * w } else { w }).min(max).min(t.len());
            t[..have].copy_from_slice(&data[at - stride..][..have]);
            let last = t[have - 1];
            t[have..].fill(last);
        } else {
            t.fill(if left {
                data[at - 1]
            } else {
                (1 << (depth - 1)) - 1
            });
        }
    }

    fn side_border(&self, p: Place, s: &mut [u16], below_left: bool, max: usize) {
        let (plane, x, y, h) = (p.plane, p.x, p.y, p.h);
        let (above, left, depth) = (p.above, p.left, self.s.depth);
        let stride = self.planes[plane].stride;
        let data = &self.planes[plane].data;
        let at = y * stride + x;
        if left {
            let have = (if below_left { 2 * h } else { h }).min(max).min(s.len());
            for (v, line) in s[..have].iter_mut().zip(data[at - 1..].chunks(stride)) {
                *v = line[0];
            }
            let last = s[have - 1];
            s[have..].fill(last);
        } else {
            s.fill(if above {
                data[at - stride]
            } else {
                (1 << (depth - 1)) + 1
            });
        }
    }
    /// Whether the block above or to the left uses a smooth mode.
    fn smooth_neighbour(&self, plane: usize) -> bool {
        let b = &self.b;
        let check = |row: usize, col: usize| {
            let m = self.at(row, col);
            let mode = if plane == 0 {
                m.mode
            } else if m.refs[0] > 0 {
                return false;
            } else {
                m.uv_mode
            };
            (modes::SMOOTH..=modes::SMOOTH_H).contains(&mode)
        };
        let (row, col) = (b.row, b.col);
        if plane == 0 {
            return b.up && check(row - 1, col) || b.left && check(row, col - 1);
        }
        let (sx, sy) = (self.s.sx, self.s.sy);
        b.up_uv && check(row - 1 - (sy & row & 1), col + (sx & !col & 1))
            || b.left_uv && check(row + (sy & !row & 1), col - 1 - (sx & col & 1))
    }
    pub fn predict_palette(&mut self, p: Place) {
        let map = &self.t.color_map[(p.plane > 0) as usize].0;
        let colors = &self.t.colors[p.plane];
        let (sx, sy) = if p.plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let (x, y) = (p.x - (self.b.col >> sx) * 4, p.y - (self.b.row >> sy) * 4);
        let plane = &mut self.planes[p.plane];
        let stride = plane.stride;
        for (line, map) in plane
            .from(p.x, p.y)
            .chunks_mut(stride)
            .zip(map[y * 64 + x..].chunks(64))
            .take(p.h)
        {
            for (v, &i) in line[..p.w].iter_mut().zip(map) {
                *v = colors[i as usize & 7];
            }
        }
    }
    /// Add scaled luma detail to a chroma prediction; `luma` is the extent of
    /// the decoded luma samples.
    pub fn predict_from_luma(&mut self, p: Place, luma: [usize; 2]) {
        let alpha = self.b.cfl[p.plane - 1];
        let mut detail = [0i32; 32 * 32];

        let sum = self.luma_detail(p, luma, &mut detail);
        let shift = (p.w * p.h).ilog2();
        let average = (sum + (1 << shift >> 1)) >> shift;
        let max = (1 << self.s.depth) - 1;

        let plane = &mut self.planes[p.plane];
        let stride = plane.stride;
        for (line, detail) in plane
            .from(p.x, p.y)
            .chunks_mut(stride)
            .zip(detail.as_chunks::<32>().0.iter())
            .take(p.h)
        {
            for (v, d) in line[..p.w].iter_mut().zip(detail) {
                let a = alpha * (d - average);
                let a = ((a.abs() + 32) >> 6) * a.signum();
                *v = (*v as i32 + a).clamp(0, max) as u16;
            }
        }
    }

    fn luma_detail(&self, p: Place, luma: [usize; 2], detail: &mut [i32; 32 * 32]) -> i32 {
        let y_plane = &self.planes[0];
        let (sx, sy) = (self.s.sx, self.s.sy);
        let mut sum = 0;
        let columns = p.w.min((luma[0] >> sx).saturating_sub(p.x)).max(1);

        let rows = detail.as_chunks_mut::<32>().0;
        for (i, line) in rows.iter_mut().take(p.h).enumerate() {
            let y = ((p.y + i) << sy).min(luma[1] - (1 << sy));
            let a = &y_plane.row(y)[p.x << sx..];
            let b = &y_plane.row(y + sy)[p.x << sx..];
            for (j, v) in line[..columns].iter_mut().enumerate() {
                *v = match (sx, sy) {
                    (1, 1) => (a[2 * j] + a[2 * j + 1] + b[2 * j] + b[2 * j + 1]) as i32 * 2,
                    (1, _) => (a[2 * j] + a[2 * j + 1]) as i32 * 4,
                    (_, 1) => (a[j] + b[j]) as i32 * 4,
                    _ => a[j] as i32 * 8,
                };
            }
            let last = line[columns - 1];
            line[columns..p.w].fill(last);
            sum += line[..p.w].iter().sum::<i32>();
        }

        sum
    }
}
fn dc(
    (out, stride): Output<'_>,
    [w, h]: [usize; 2],
    [above, left]: [Option<&[u16]>; 2],
    depth: usize,
) {
    let sum = |v: Option<&[u16]>, n: usize| {
        v.map_or(0, |v| v[..n].iter().map(|&v| v as u32).sum::<u32>())
    };
    let n = above.map_or(0, |_| w as u32) + left.map_or(0, |_| h as u32);
    let total = sum(above, w) + sum(left, h);

    let value = (total + n / 2)
        .checked_div(n)
        .map_or(1 << (depth - 1), |v| v as u16);
    for line in out.chunks_mut(stride).take(h) {
        line[..w].fill(value);
    }
}
vectorized! {
    fn smooth(out: &mut [u16], stride: usize, w: usize, h: usize, above: &[u16], left: &[u16]) {
        let (wx, wy) = (SMOOTH[w.ilog2() as usize - 2], SMOOTH[h.ilog2() as usize - 2]);
        let (right, bottom) = (above[w - 1] as u32, left[h - 1] as u32);
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let (y, l) = (wy[i] as u32, left[i] as u32);
            let base = (256 - y) * bottom + 256;
            for ((v, &a), &x) in line[..w].iter_mut().zip(&above[..w]).zip(&wx[..w]) {
                let x = x as u32;
                *v = ((y * a as u32 + base + x * l + (256 - x) * right) >> 9) as u16;
            }
        }
    }
    fn smooth_v(out: &mut [u16], stride: usize, w: usize, h: usize, above: &[u16], left: &[u16]) {
        let wy = SMOOTH[h.ilog2() as usize - 2];
        let bottom = left[h - 1] as u32;
        for (line, &y) in out.chunks_mut(stride).zip(&wy[..h]) {
            let base = (256 - y as u32) * bottom + 128;
            for (v, &a) in line[..w].iter_mut().zip(&above[..w]) {
                *v = ((y as u32 * a as u32 + base) >> 8) as u16;
            }
        }
    }
    fn smooth_h(out: &mut [u16], stride: usize, w: usize, h: usize, above: &[u16], left: &[u16]) {
        let wx = SMOOTH[w.ilog2() as usize - 2];
        let right = above[w - 1] as u32;
        for (line, &l) in out.chunks_mut(stride).zip(&left[..h]) {
            for (v, &x) in line[..w].iter_mut().zip(&wx[..w]) {
                *v = ((x as u32 * l as u32 + (256 - x as u32) * right + 128) >> 8) as u16;
            }
        }
    }
    fn paeth(out: &mut [u16],
        stride: usize,
        w: usize, h: usize, above: &[u16], left: &[u16], corner: u16) {
        let c = corner as i32;
        for (line, &l) in out.chunks_mut(stride).zip(&left[..h]) {
            let l = l as i32;
            for (v, &a) in line[..w].iter_mut().zip(&above[..w]) {
                let a = a as i32;
                // Distances of the gradient a + l - c from each neighbour.
                let (dl, da, dc) = ((a - c).abs(), (l - c).abs(), (a + l - 2 * c).abs());
                let other = if da <= dc { a } else { c };
                *v = if dl <= da && dl <= dc { l } else { other } as u16;
            }
        }
    }
}

fn recursive(
    (out, stride): Output<'_>,
    [w, h]: [usize; 2],
    edges: &Edges,
    (kind, max): (usize, i32),
) {
    let taps = &INTRA_FILTER_TAPS[kind];
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(4) {
            let p = recursive_neighbours((out, stride), edges, [x, y]);
            for (i, t) in taps.iter().enumerate() {
                let sum: i32 = t.iter().zip(&p).map(|(&t, &p)| t as i32 * p).sum();
                let v = super::mvpred::round_signed(sum, 4);
                out[(y + i / 4) * stride + x + i % 4] = v.clamp(0, max) as u16;
            }
        }
    }
}

fn recursive_neighbours(
    (out, stride): (&[u16], usize),
    edges: &Edges,
    [x, y]: [usize; 2],
) -> [i32; 7] {
    let (top, side) = (&edges.top, &edges.side);
    let mut p = [0i32; 7];
    for (i, v) in p[..5].iter_mut().enumerate() {
        *v = if y == 0 {
            top[AT - 1 + x + i]
        } else if x == 0 && i == 0 {
            side[AT + y - 1]
        } else {
            out[(y - 1) * stride + x + i - 1]
        } as i32;
    }
    for i in 0..2 {
        p[5 + i] = if x == 0 {
            side[AT + y + i]
        } else {
            out[(y + i) * stride + x - 1]
        } as i32;
    }

    p
}

#[test]
fn dc_fills_only_block_with_rounded_neighbours_or_midpoint() {
    let mut pixels = [0; 12];
    let top = [1, 3, 5, 8];
    let side = [7, 9];
    dc((&mut pixels, 6), [4, 2], [Some(&top), Some(&side)], 10);
    assert_eq!(pixels, [6, 6, 6, 6, 0, 0, 6, 6, 6, 6, 0, 0]);
    dc((&mut pixels, 6), [4, 2], [None, None], 10);
    assert_eq!(pixels, [512, 512, 512, 512, 0, 0, 512, 512, 512, 512, 0, 0]);
}

#[test]
fn recursive_corner_uses_top_then_left_then_prior_output() {
    let mut edges = Edges {
        top: [2; 352],
        side: [5; 352],
        max: [8, 4],
    };
    edges.top[AT - 1] = 7;
    let data = ([9; 32], 8);
    let src = (&data.0[..], data.1);
    assert_eq!(
        recursive_neighbours(src, &edges, [0, 0]),
        [7, 2, 2, 2, 2, 5, 5]
    );
    assert_eq!(
        recursive_neighbours(src, &edges, [0, 2]),
        [5, 9, 9, 9, 9, 5, 5]
    );
    assert_eq!(recursive_neighbours(src, &edges, [4, 2]), [9; 7]);
}
