//! Deblocking (section 7.14 of the specification).
use super::block::{Maps, Mi, modes};
use super::header::{Header, SEG_LF, Sequence};
use super::tables::*;
use crate::planar::Plane;
use crate::pool::Writer;
use crate::simd::vectorized;

/// Filter levels for a direction or plane.
struct Levels<'a> {
    h: &'a Header,
    /// Levels without block changes by segment, reference and mode type.
    table: [[[u8; 2]; 8]; 8],
    index: usize,
}
impl<'a> Levels<'a> {
    fn new(h: &'a Header, index: usize) -> Self {
        let table = std::array::from_fn(|segment| {
            std::array::from_fn(|r| {
                std::array::from_fn(|mode| level(h, index, [segment, r, mode], 0))
            })
        });
        Self { h, table, index }
    }
    fn of(&self, m: &Mi) -> u8 {
        let mode =
            m.mode >= modes::NEAREST && m.mode != modes::GLOBAL && m.mode != modes::GLOBAL_GLOBAL;
        let (segment, r) = (m.segment as usize & 7, m.refs[0].max(0) as usize);
        if self.h.delta_lf_res.is_none() {
            return self.table[segment][r][mode as usize];
        }
        let i = if self.h.delta_lf_multi { self.index } else { 0 };
        level(
            self.h,
            self.index,
            [segment, r, mode as usize],
            m.delta_lf[i],
        )
    }
}
fn level(h: &Header, index: usize, [segment, r, mode]: [usize; 3], delta: i8) -> u8 {
    let mut v = (h.lf_level[index] as i32 + delta as i32).clamp(0, 63);
    if let Some(d) = h.seg[segment][SEG_LF + index] {
        v = (v + d as i32).clamp(0, 63);
    }
    if h.lf_delta {
        let shift = v >> 5;
        v += (h.lf_ref[r] as i32) << shift;
        if r > 0 {
            v += (h.lf_mode[mode] as i32) << shift;
        }
        v = v.clamp(0, 63);
    }
    v as u8
}

pub(super) struct Frame<'a> {
    pub s: &'a Sequence,
    pub h: &'a Header,
    pub maps: &'a Maps,
    pub lf_tx: &'a [Vec<u8>; 2],
}

impl Frame<'_> {
    /// Filter the edges of transform blocks that start in some lines. `done` holds
    /// the rows of 4x4 samples of each plane that are finished. The last one of
    /// those before `end`, a multiple of 64 lines or the end of the frame, is left
    /// out: intra prediction still needs it.
    pub(super) fn filter(
        &self,
        planes: &mut [Plane<Writer<u16>>; 3],
        done: &mut [usize; 3],
        end: usize,
    ) {
        let (s, h) = (self.s, self.h);
        if h.lf_level[0] == 0 && h.lf_level[1] == 0 {
            return;
        }
        for (plane, (p, done)) in planes.iter_mut().zip(done).enumerate().take(s.planes()) {
            if plane > 0 && h.lf_level[1 + plane] == 0 {
                continue;
            }
            let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
            // Units of 4x4 samples with a sample inside the picture.
            let cols = h.width.div_ceil(4).div_ceil(1 << sx);
            let mut rows = h.height.div_ceil(4).div_ceil(1 << sy);
            if end < h.mi_rows * 4 {
                rows = ((end / 4) >> sy) - 1
            }

            self.passes(p, plane, *done..rows, cols);
            *done = rows
        }
    }

    fn passes(
        &self,
        p: &mut Plane<Writer<u16>>,
        plane: usize,
        rows: std::ops::Range<usize>,
        cols: usize,
    ) {
        let (s, h, maps, lf_tx) = (self.s, self.h, self.maps, self.lf_tx);
        let (sx, sy) = if plane > 0 { (s.sx, s.sy) } else { (0, 0) };
        for pass in 0..2 {
            let levels = Levels::new(h, if plane == 0 { pass } else { plane + 1 });

            let scan = Scan {
                maps,
                plane,
                sx,
                sy,
                tx_map: &lf_tx[(plane > 0) as usize],
                depth: s.depth,
                levels,
                pass,
            };
            for y in rows.clone() {
                scan.row(p, y, cols);
            }
        }
    }
}

/// One plane in a vertical or horizontal pass.
struct Scan<'a> {
    maps: &'a Maps,
    plane: usize,
    sx: usize,
    sy: usize,
    tx_map: &'a [u8],
    depth: usize,
    levels: Levels<'a>,
    pass: usize,
}
impl Scan<'_> {
    fn row(&self, p: &mut Plane<Writer<u16>>, y: usize, cols: usize) {
        let pass = self.pass;
        let stride = self.maps.stride;
        if pass == 1 && y == 0 {
            return;
        }
        let mut x = 0;
        while x < cols {
            let tx = self.tx_map[y * stride + x] as usize;
            let (across, size) = if pass == 0 {
                (TX_WIDTH_LOG2[tx], x)
            } else {
                (TX_HEIGHT_LOG2[tx], y)
            };
            // Walk along a row, one transform or one unit at a time.
            let step = if pass == 0 { 1 << across >> 2 } else { 1 };
            let on_edge = size > 0 && size & ((1 << across >> 2) - 1) == 0;
            if on_edge {
                self.filter_edge(p, [x, y], size, across);
            }
            x += step;
        }
    }

    fn edge_level(&self, x: usize, y: usize, size: usize) -> u8 {
        let (sx, sy, pass) = (self.sx, self.sy, self.pass);
        let (mi, stride) = (&self.maps.mi, self.maps.stride);
        let levels = &self.levels;
        let at = (y << sy | sy) * stride + (x << sx | sx);
        let m = &mi[at];
        let back = if pass == 0 { 1 << sx } else { stride << sy };
        let previous = &mi[at - back];
        let area = SUBSAMPLED_SIZE[m.size as usize][sx][sy] as usize;
        let block = if pass == 0 { MI_W[area] } else { MI_H[area] } as usize;
        let apply = size & (block - 1) == 0 || !m.skip || m.refs[0] <= 0;
        let mut level = if apply { levels.of(m) } else { 0 };
        if apply && level == 0 {
            level = levels.of(previous);
        }

        level
    }
    fn filter_edge(&self, p: &mut Plane<Writer<u16>>, [x, y]: [usize; 2], size: usize, across: u8) {
        let (pass, plane) = (self.pass, self.plane);
        let stride = self.maps.stride;
        let level = self.edge_level(x, y, size);
        let tx_map = self.tx_map;
        if level > 0 {
            let other = if pass == 0 {
                TX_WIDTH_LOG2[tx_map[y * stride + x - 1] as usize]
            } else {
                TX_HEIGHT_LOG2[tx_map[(y - 1) * stride + x] as usize]
            };
            let most = if plane == 0 { 4 } else { 3 };
            let size = across.min(other).min(most);
            let taps = match (size, plane) {
                (2, _) => 4,
                (_, 1..) => 6,
                (3, _) => 8,
                _ => 16,
            };
            let edge = Edge::new(level, self.levels.h.lf_sharp, self.depth);
            let at = y * 4 * p.stride + x * 4;
            let step = if pass == 0 {
                [1, p.stride]
            } else {
                [p.stride, 1]
            };
            let (data, start) = p.data.tail();
            smooth(data, at - start, step, taps, edge);
        }
    }
}
/// Limits deciding how an edge is filtered.
#[derive(Clone, Copy)]
struct Edge {
    limit: i32,
    outer: i32,
    high: i32,
    depth: u32,
}
impl Edge {
    fn new(level: u8, sharp: usize, depth: usize) -> Self {
        let level = level as i32;
        let shift = (sharp > 0) as i32 + (sharp > 4) as i32;
        let mut limit = level >> shift;
        if sharp > 0 {
            limit = limit.min(9 - sharp as i32);
        }
        let limit = limit.max(1);
        let up = depth as u32 - 8;
        Self {
            limit: limit << up,
            outer: (2 * (level + 2) + limit) << up,
            high: level >> 4 << up,
            depth: depth as u32,
        }
    }
}
type L = [i32; 4];
#[inline(always)]
fn map2(a: L, b: L, f: impl Fn(i32, i32) -> i32) -> L {
    std::array::from_fn(|i| f(a[i], b[i]))
}
#[inline(always)]
fn select(mask: L, a: L, b: L) -> L {
    std::array::from_fn(|i| if mask[i] != 0 { a[i] } else { b[i] })
}
/// Largest difference of each lane.
#[inline(always)]
fn spread(a: L, b: L, high: L) -> L {
    std::array::from_fn(|i| (a[i] - b[i]).abs().max(high[i]))
}
#[inline(always)]
fn neighbour([p, q]: [&[L; 7]; 2], i: i32, n: i32) -> L {
    let i = i.clamp(-n - 1, n);
    if i < 0 {
        p[(-1 - i) as usize]
    } else {
        q[i as usize]
    }
}
/// Average each of the `n` lines on both sides of an edge with those around
/// it, the `2 * twice + 1` nearest of which count twice.
#[inline(always)]
fn average(
    [p, q]: [&[L; 7]; 2],
    [np, nq]: [&mut [L; 7]; 2],
    (n, twice, shift): (i32, i32, u32),
    mask: L,
) {
    // Lines in order from the far left to the far right.
    let line = |i| neighbour([p, q], i, n);
    // Sum of the 2 * n + 1 nearest lines, starting left of the first.
    let mut near = [1 << shift >> 1; 4];
    for j in -2 * n - 1..0 {
        near = map2(near, line(j), |s, v| s + v);
    }
    for i in -n..n {
        near = map2(near, line(i + n), |s, v| s + v);
        near = map2(near, line(i - n - 1), |s, v| s - v);
        let mut sum = near;
        for j in -twice..=twice {
            sum = map2(sum, line(i + j), |s, v| s + v);
        }
        let v = sum.map(|v| v >> shift);
        let o = if i < 0 {
            &mut np[(-1 - i) as usize]
        } else {
            &mut nq[i as usize]
        };
        *o = select(mask, v, *o);
    }
}
vectorized! {
    /// Filter four lines across an edge. `step` holds the distances between
    /// samples across and along it.
    fn smooth(data: &mut [u16], at: usize, step: [usize; 2], taps: usize, e: Edge) {
        let [across, along] = step;
        let reach = match taps { 4 => 2, 6 => 3, 8 => 4, _ => 7 };
        // Samples before the edge are p[0], p[1]...
        let (mut p, mut q) = ([[0i32; 4]; 7], [[0i32; 4]; 7]);
        for i in 0..reach {
            for j in 0..4 {
                q[i][j] = data[at + i * across + j * along] as i32;
                p[i][j] = data[at - (i + 1) * across + j * along] as i32;
            }
        }
        let inner = spread(q[1], q[0], spread(p[1], p[0], [0; 4]));
        let mut widest = inner;
        if taps >= 6 {
            widest = spread(q[2], q[1], spread(p[2], p[1], widest));
        }
        if taps >= 8 {
            widest = spread(q[3], q[2], spread(p[3], p[2], widest));
        }
        let mut on = [0; 4];
        for i in 0..4 {
            let step = (p[0][i] - q[0][i]).abs() * 2 + (p[1][i] - q[1][i]).abs() / 2;
            on[i] = (widest[i] <= e.limit && step <= e.outer) as i32;
        }
        if on == [0; 4] {
            return;
        }
        let one = 1 << (e.depth - 8);
        let mut flat = [0; 4];
        if taps >= 6 {
            let mut d = spread(q[2], q[0], spread(p[2], p[0], inner));
            if taps >= 8 {
                d = spread(q[3], q[0], spread(p[3], p[0], d));
            }
            flat = map2(d, on, |d, on| (d <= one) as i32 & on);
        }
        let mut flat2 = [0; 4];
        if taps == 16 {
            let mut d = [0; 4];
            for i in 4..7 {
                d = spread(q[i], q[0], spread(p[i], p[0], d));
            }
            flat2 = map2(d, flat, |d, on| (d <= one) as i32 & on);
        }
        let (mut np, mut nq) = (p, q);
        if flat != [1; 4] {
            let low = -(1 << (e.depth - 1));
            let clamp = |v: i32| v.clamp(low, -low - 1);
            for i in 0..4 {
                let [p1, p0, q0, q1] = [p[1][i], p[0][i], q[0][i], q[1][i]].map(|v| v + low);
                let hev = inner[i] > e.high;
                let f = if hev { clamp(p1 - q1) } else { 0 };
                let f = clamp(f + 3 * (q0 - p0));
                let (f1, f2) = (clamp(f + 4) >> 3, clamp(f + 3) >> 3);
                let f3 = if hev { 0 } else { (f1 + 1) >> 1 };
                np[0][i] = clamp(p0 + f2) - low;
                nq[0][i] = clamp(q0 - f1) - low;
                np[1][i] = clamp(p1 + f3) - low;
                nq[1][i] = clamp(q1 - f3) - low;
            }
            for i in 0..2 {
                np[i] = select(on, np[i], p[i]);
                nq[i] = select(on, nq[i], q[i]);
            }
        }
        if flat != [0; 4] {
            if taps == 6 {
                average([&p, &q], [&mut np, &mut nq], (2,1,3), flat);
            } else {
                average([&p, &q], [&mut np, &mut nq], (3,0,3), flat);
            }
        }
        if flat2 != [0; 4] {
            average([&p, &q], [&mut np, &mut nq], (6,1,4), flat2);
        }
        let n = if flat2 != [0; 4] { 6 } else if flat != [0; 4] { reach.min(4) - 1 } else { 2 };
        for i in 0..n {
            for j in 0..4 {
                data[at + i * across + j * along] = nq[i][j] as u16;
                data[at - (i + 1) * across + j * along] = np[i][j] as u16;
            }
        }
    }
}

#[test]
fn smooth_preserves_flat_edges_at_all_reaches_and_depths() {
    for depth in [8, 10, 12] {
        let mid = 1 << (depth - 1);
        for taps in [4, 6, 8, 16] {
            let mut samples = [mid; 64];
            smooth(&mut samples, 8, [1, 16], taps, Edge::new(31, 4, depth));
            assert_eq!(samples, [mid; 64]);
        }
    }
}
