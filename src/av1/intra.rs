//! Intra prediction (sections 7.11.2, 7.11.4 and 7.11.5 of the specification).
use super::block::modes;
use super::paint::Paint;
use super::tables::*;
use crate::simd::vectorized;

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

impl Paint<'_> {
    pub fn predict_intra(&mut self, p: Place, mode: u8) {
        let Place {
            plane,
            x,
            y,
            w,
            h,
            left,
            above,
        } = p;
        let (sx, sy) = if plane > 0 {
            (self.s.sx, self.s.sy)
        } else {
            (0, 0)
        };
        let depth = self.s.depth;
        let max_x = ((self.h.mi_cols * 4) >> sx) - 1;
        let max_y = ((self.h.mi_rows * 4) >> sy) - 1;
        let mask = if self.s.sb128 { 31 } else { 15 };
        let (row, col) = ((y / 4) & (mask >> sy), (x / 4) & (mask >> sx));
        // Bit and row 0 of the map lie just outside the superblock.
        let map = &self.t.decoded.0[plane];
        let above_right = map[row] >> (col + 1 + w / 4) & 1 != 0;
        let below_left = map[row + 1 + h / 4] >> col & 1 != 0;
        let stride = self.planes[plane].stride;
        let data = &mut self.planes[plane].data;
        let at = y * stride + x;
        let mut top: Border = [0; 352];
        let mut side: Border = [0; 352];
        let directional = (modes::V..=modes::D67).contains(&mode);
        let extend = directional && !(plane == 0 && self.b.filter_intra.is_some());
        let n = if extend { w + h } else { w.max(h) };
        {
            let t = &mut top[AT..AT + n];
            if above {
                let have = (if above_right { 2 * w } else { w })
                    .min(max_x + 1 - x)
                    .min(n);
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
        {
            let s = &mut side[AT..AT + n];
            if left {
                let have = (if below_left { 2 * h } else { h })
                    .min(max_y + 1 - y)
                    .min(n);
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
        let corner = match (above, left) {
            (true, true) => data[at - stride - 1],
            (true, false) => data[at - stride],
            (false, true) => data[at - 1],
            _ => 1 << (depth - 1),
        };
        top[AT - 1] = corner;
        side[AT - 1] = corner;
        let out = &mut data[at..];
        if plane == 0
            && let Some(kind) = self.b.filter_intra
        {
            recursive(out, stride, w, h, &top, &side, kind, (1 << depth) - 1);
            return;
        }
        let (a, l) = (&top[AT..AT + n], &side[AT..AT + n]);
        match mode {
            modes::DC => dc(
                out,
                stride,
                w,
                h,
                above.then_some(a),
                left.then_some(l),
                depth,
            ),
            modes::SMOOTH => smooth(out, stride, w, h, a, l),
            modes::SMOOTH_V => smooth_v(out, stride, w, h, a, l),
            modes::SMOOTH_H => smooth_h(out, stride, w, h, a, l),
            modes::PAETH => paeth(out, stride, w, h, a, l, corner),
            _ => {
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
                        let max = [max_x + 1 - x, max_y + 1 - y];
                        let mut up = [false; 2];
                        if self.s.intra_edge {
                            let smooth = self.smooth_neighbour(plane);
                            up = filter_edges(&mut top, &mut side, p, angle, smooth, max, depth);
                        }
                        let out = &mut self.planes[plane].data[at..];
                        angular(out, stride, w, h, &mut top, &mut side, angle, up);
                    }
                }
            }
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
        let (sx, sy) = (self.s.sx, self.s.sy);
        let mut detail = [0i32; 32 * 32];
        let (y_plane, rest) = self.planes.split_first_mut().unwrap();
        let mut sum = 0;
        let columns = p.w.min((luma[0] >> sx).saturating_sub(p.x)).max(1);
        for (i, line) in detail
            .as_chunks_mut::<32>()
            .0
            .iter_mut()
            .take(p.h)
            .enumerate()
        {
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
        let shift = (p.w * p.h).ilog2();
        let average = (sum + (1 << shift >> 1)) >> shift;
        let max = (1 << self.s.depth) - 1;
        let plane = &mut rest[p.plane - 1];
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
}

fn dc(
    out: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    above: Option<&[u16]>,
    left: Option<&[u16]>,
    depth: usize,
) {
    let sum = |v: Option<&[u16]>, n: usize| {
        v.map_or(0, |v| v[..n].iter().map(|&v| v as u32).sum::<u32>())
    };
    let n = above.map_or(0, |_| w as u32) + left.map_or(0, |_| h as u32);
    let total = sum(above, w) + sum(left, h);
    let value = if n == 0 {
        1 << (depth - 1)
    } else {
        ((total + n / 2) / n) as u16
    };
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
#[allow(clippy::too_many_arguments)]
fn recursive(
    out: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    top: &Border,
    side: &Border,
    kind: usize,
    max: i32,
) {
    let taps = &INTRA_FILTER_TAPS[kind];
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(4) {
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
            for (i, t) in taps.iter().enumerate() {
                let sum: i32 = t.iter().zip(&p).map(|(&t, &p)| t as i32 * p).sum();
                let v = super::mvpred::round_signed(sum, 4);
                out[(y + i / 4) * stride + x + i % 4] = v.clamp(0, max) as u16;
            }
        }
    }
}
/// Smooth and upsample the neighbours used by an angle, reporting which of
/// them were upsampled.
fn filter_edges(
    top: &mut Border,
    side: &mut Border,
    p: Place,
    angle: i32,
    smooth: bool,
    max: [usize; 2],
    depth: usize,
) -> [bool; 2] {
    let (w, h) = (p.w, p.h);
    if angle > 90 && angle < 180 && w + h >= 24 {
        let s = side[AT] as u32 * 5 + top[AT - 1] as u32 * 6 + top[AT] as u32 * 5;
        top[AT - 1] = ((s + 8) >> 4) as u16;
        side[AT - 1] = top[AT - 1];
    }
    let mut up = [false; 2];
    for (i, edge, have, own, other, turn) in [
        (
            0,
            top,
            p.above,
            w,
            if angle < 90 { h } else { 0 },
            angle - 90,
        ),
        (
            1,
            side,
            p.left,
            h,
            if angle > 180 { w } else { 0 },
            angle - 180,
        ),
    ] {
        let d = turn.unsigned_abs() as usize;
        if have {
            let n = own.min(max[i]) + other + 1;
            smooth_edge(&mut edge[AT - 1..AT - 1 + n], strength(w + h, smooth, d));
        }
        up[i] = d > 0 && d < 40 && w + h <= if smooth { 8 } else { 16 };
        if up[i] {
            upsample(edge, own + other, (1 << depth) - 1);
        }
    }
    up
}
fn strength(size: usize, smooth: bool, d: usize) -> usize {
    // Thresholds of strengths 1, 2 and 3.
    const NO: usize = 99;
    let t = match (smooth, size) {
        (false, ..=8) => [56, NO, NO],
        (false, ..=16) => [40, NO, NO],
        (false, ..=24) => [8, 16, 32],
        (false, ..=32) => [0, 4, 32],
        (true, ..=8) => [40, 64, NO],
        (true, ..=16) => [20, 48, NO],
        (true, ..=24) => [NO, NO, 4],
        _ => [0, 0, 0],
    };
    t.iter().rposition(|&v| d >= v).map_or(0, |i| i + 1)
}
fn smooth_edge(edge: &mut [u16], strength: usize) {
    if strength == 0 {
        return;
    }
    let kernel = [[0, 4, 8, 4, 0], [0, 5, 6, 5, 0], [2, 4, 4, 4, 2]][strength - 1];
    let n = edge.len();
    let mut old = [0u16; 136];
    old[2..2 + n].copy_from_slice(edge);
    old[..2].fill(edge[0]);
    old[2 + n..4 + n].fill(edge[n - 1]);
    for (v, near) in edge.iter_mut().zip(old.windows(5)).skip(1) {
        let s: u32 = near.iter().zip(kernel).map(|(&a, k)| a as u32 * k).sum();
        *v = ((s + 8) >> 4) as u16;
    }
}
fn upsample(edge: &mut Border, n: usize, max: i32) {
    let mut dup = [0i32; 20];
    for (d, v) in dup[1..n + 2].iter_mut().zip(&edge[AT - 1..]) {
        *d = *v as i32;
    }
    dup[0] = dup[1];
    dup[n + 2] = dup[n + 1];
    edge[AT - 2] = dup[0] as u16;
    for i in 0..n {
        let s = 9 * (dup[i + 1] + dup[i + 2]) - dup[i] - dup[i + 3];
        edge[AT + 2 * i - 1] = ((s + 8) >> 4).clamp(0, max) as u16;
        edge[AT + 2 * i] = dup[i + 2] as u16;
    }
}
#[allow(clippy::too_many_arguments)]
fn angular(
    out: &mut [u16],
    stride: usize,
    w: usize,
    h: usize,
    top: &mut Border,
    side: &mut Border,
    angle: i32,
    up: [bool; 2],
) {
    let slope = |a: i32| DR_INTRA_DERIVATIVE[a as usize] as i32;
    if angle < 90 {
        let end = AT + ((w + h - 1) << up[0] as usize);
        let last = top[end];
        top[end..].fill(last);
        slant(out, stride, w, h, &top[AT..], slope(angle), up[0]);
    } else if angle > 180 {
        let end = AT + ((w + h - 1) << up[1] as usize);
        let last = side[end];
        side[end..].fill(last);
        let mut turned = [0; 64 * 64];
        slant(
            &mut turned,
            64,
            h,
            w,
            &side[AT..],
            slope(270 - angle),
            up[1],
        );
        for (y, line) in out.chunks_mut(stride).take(h).enumerate() {
            for (v, column) in line[..w].iter_mut().zip(turned.as_chunks::<64>().0.iter()) {
                *v = column[y];
            }
        }
    } else {
        middle(
            out,
            stride,
            w,
            h,
            top,
            side,
            slope(180 - angle),
            slope(angle - 90),
            up,
        );
    }
}
vectorized! {
    /// Project samples from one edge, each line further along it.
    fn slant(out: &mut [u16],
        stride: usize,
        w: usize, h: usize, edge: &[u16], step: i32, up: bool) {
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let at = (i as i32 + 1) * step;
            let base = (at >> (6 - up as i32)) as usize;
            let shift = (((at << up as i32) >> 1) & 31) as u32;
            let mix = |a: u16, b: u16| {
                ((a as u32 * (32 - shift) + b as u32 * shift + 16) >> 5) as u16
            };
            let line = &mut line[..w];
            if up {
                let edge = &edge[base..][..2 * w];
                for (v, e) in line.iter_mut().zip(edge.as_chunks::<2>().0.iter()) {
                    *v = mix(e[0], e[1]);
                }
            } else {
                let edge = &edge[base..][..w + 1];
                for ((v, &a), &b) in line.iter_mut().zip(edge).zip(&edge[1..]) {
                    *v = mix(a, b);
                }
            }
        }
    }
    /// Angles between straight up and straight left, which use both edges.
    fn middle(
        out: &mut [u16], stride: usize, w: usize, h: usize,
        top: &Border, side: &Border, dx: i32, dy: i32, up: [bool; 2],
    ) {
        for (i, line) in out.chunks_mut(stride).take(h).enumerate() {
            let i = i as i32;
            let from = (i + 1) * dx;
            // First column whose projection lands on the upper edge.
            let first = (((from - 64) + 63) >> 6).clamp(0, w as i32) as usize;
            let u = up[1] as i32;
            for (j, v) in line[..first].iter_mut().enumerate() {
                let at = (i << 6) - (j as i32 + 1) * dy;
                let base = (AT as i32 + (at >> (6 - u))) as usize;
                let shift = (((at << u) >> 1) & 31) as u32;
                *v = ((side[base] as u32 * (32 - shift)
                    + side[base + 1] as u32 * shift + 16) >> 5) as u16;
            }
            if first == w {
                continue;
            }
            let u = up[0] as i32;
            let at = ((first as i32) << 6) - from;
            let base = (AT as i32 + (at >> (6 - u))) as usize;
            let shift = (((at << u) >> 1) & 31) as u32;
            let mix = |a: u16, b: u16| {
                ((a as u32 * (32 - shift) + b as u32 * shift + 16) >> 5) as u16
            };
            let line = &mut line[first..w];
            if up[0] {
                for (v, e) in line.iter_mut().zip(top[base..].as_chunks::<2>().0.iter()) {
                    *v = mix(e[0], e[1]);
                }
            } else {
                for ((v, &a), &b) in line.iter_mut().zip(&top[base..]).zip(&top[base + 1..]) {
                    *v = mix(a, b);
                }
            }
        }
    }
}
