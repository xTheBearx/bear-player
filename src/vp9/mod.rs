mod entropy;
mod motion;
use std::sync::Arc;
mod filter;
mod predict;
mod tables;
mod transform;
use super::*;
use crate::{bits::Bits, range::Bool};
use tables::*;
#[derive(Clone)]
struct Prob {
    motion: motion::Motion,
    uv: [Node; 90],
    coeff: [Node; 1728],
    tx: [Node; 24],
    skip: [Node; 3],
    partition: [Node; 48],
}
impl Default for Prob {
    fn default() -> Self {
        Self {
            motion: Default::default(),
            uv: UV.map(Node::new),
            coeff: COEFF.map(Node::new),
            tx: TX.map(Node::new),
            skip: [192, 128, 64].map(Node::new),
            partition: PART.map(Node::new),
        }
    }
}
// VP9 section 8.4. The forward updates in the compressed header determine
// the decoding probability, but backward updates start at the saved value.
#[derive(Clone)]
struct Node {
    value: u8,
    counts: std::cell::Cell<[u32; 2]>,
}
impl Node {
    fn new(value: u8) -> Self {
        Self {
            value,
            counts: Default::default(),
        }
    }
    fn record(&self, b: bool) {
        let mut c = self.counts.get();
        c[b as usize] += 1;
        self.counts.set(c)
    }
    fn read(&self, r: &mut Bool) -> Option<bool> {
        let b = r.bit(self.value)?;
        self.record(b);
        Some(b)
    }
    fn merge(&mut self, prior: &Node, sat: u64, factor: u64) {
        let [a, b] = self.counts.take().map(u64::from);
        let n = a + b;
        self.value = prior.value;
        if n != 0 {
            let p = ((a * 256 + n / 2) / n).clamp(1, 255);
            let weight = factor * n.min(sat) / sat;
            self.value = ((self.value as u64 * (256 - weight) + p * weight + 128) >> 8) as u8
        }
    }
}
fn tree(r: &mut Bool, t: &[i8], p: &[Node]) -> Option<usize> {
    let mut i = 0;
    loop {
        let v = t[i + p[i / 2].read(r)? as usize];
        if v <= 0 {
            return Some((-v) as usize);
        }
        i = v as usize
    }
}
impl Prob {
    fn finish(&mut self, prev: &Prob, parallel: bool, intra: bool, after_key: bool) {
        let factor = if !intra && after_key { 128 } else { 112 };
        for (node, prior) in self.coeff.iter_mut().zip(&prev.coeff) {
            if parallel {
                node.counts.take();
            } else {
                node.merge(prior, 24, factor)
            }
        }
        let pairs = [
            (&mut self.tx[..], &prev.tx[..]),
            (&mut self.partition[..], &prev.partition[..]),
            (&mut self.skip[..], &prev.skip[..]),
            (&mut self.uv[..], &prev.uv[..]),
            (&mut self.motion.intra[..], &prev.motion.intra[..]),
            (&mut self.motion.y[..], &prev.motion.y[..]),
            (&mut self.motion.mode[..], &prev.motion.mode[..]),
            (&mut self.motion.filter[..], &prev.motion.filter[..]),
            (&mut self.motion.single[..], &prev.motion.single[..]),
            (&mut self.motion.comp[..], &prev.motion.comp[..]),
            (&mut self.motion.comp_ref[..], &prev.motion.comp_ref[..]),
            (&mut self.motion.mv[..], &prev.motion.mv[..]),
        ];
        for (now, old) in pairs {
            for (node, prior) in now.iter_mut().zip(old) {
                if parallel || intra {
                    node.counts.take();
                } else {
                    node.merge(prior, 20, 128)
                }
            }
        }
    }
}
#[derive(Default)]
struct Header {
    chroma: Chroma,
    depth: usize,
    intra_only: bool,
    ref_mode: usize,
    seg: Segments,
    levels: [i32; 8],
    old_map: Vec<u8>,
    refs: [Option<Arc<Picture>>; 3],
    previous: Option<Arc<Picture>>,
    hp: bool,
    filter: usize,
    bias: [bool; 4],
    refresh: usize,
    show: bool,
    keep: bool,
    parallel: bool,
    context: usize,
    tile_x: usize,
    tile_y: usize,
    prob: Box<Prob>,
    lossless: bool,
    tx: usize,
    level: i32,
    sharp: i32,
    adjust: [i32; 6],
    q: [[[i32; 2]; 2]; 8],
    key: bool,
}
fn signed(r: &mut Bits, n: usize) -> Option<i32> {
    let x = r.get(n)? as i32;
    Some(if r.flag()? { -x } else { x })
}
fn compressed(b: &[u8]) -> Option<Bool<'_>> {
    let mut r = Bool::new(b)?;
    (!r.flag()?).then_some(r)
}
impl Header {
    fn parse(&mut self, m: &mut Media, b: &[u8], dec: &mut Decoder) -> Option<usize> {
        let mut r = Bits::new(b);
        let tag = r.get(4)?;
        if !(8..=11).contains(&tag) || (tag == 11 && r.flag()?) || r.flag()? {
            return None;
        }
        self.depth = dec.depth;
        self.chroma = dec.chroma;
        self.key = !r.flag()?;
        self.show = r.flag()?;
        let error = r.flag()?;
        let intra = !self.key && !self.show && r.flag()?;
        self.intra_only = intra;
        let reset = if !self.key && !error { r.get(2)? } else { 0 };
        if self.key {
            *dec = Decoder::default();
            self.refresh = 255
        }
        if self.key || intra {
            if r.get(24)? != 0x498342 {
                return None;
            }
            if self.key || tag != 8 {
                self.depth = if tag & 1 != 0 { 10 + 2 * r.get(1)? } else { 8 };
                let space = r.get(3)?;
                if space == 7 {
                    if tag < 10 || r.flag()? {
                        return None;
                    }
                    self.chroma = Chroma::Gbr;
                    m.signal.full = true
                } else {
                    m.signal.full = r.flag()?;
                    match space {
                        2 => m.signal.matrix = 1,
                        5 => m.signal.matrix = 9,
                        1 | 3 => m.signal.matrix = 6,
                        _ => {}
                    }
                    self.chroma = if tag >= 10 {
                        match r.get(3)? {
                            0 => Chroma::C444,
                            4 => Chroma::C422,
                            _ => return None,
                        }
                    } else {
                        Chroma::C420
                    }
                }
            } else {
                self.depth = 8
            }
            if !self.key {
                self.refresh = r.get(8)?;
                self.key = true
            }
            m.dimensions(1 + r.get(16)?, 1 + r.get(16)?, m.fps)?;
            if r.flag()? {
                r.skip(32)?
            }
        } else {
            if (tag & 1 != 0) != (self.depth > 8) || (tag >= 10) != (self.chroma != Chroma::C420) {
                return None;
            }
            self.refresh = r.get(8)?;
            for i in 0..3 {
                self.refs[i] = Some(dec.slots[r.get(3)?].clone()?);
                self.bias[i + 1] = r.flag()?
            }
            if !r.flag()?
                && !r.flag()?
                && !r.flag()?
                && (1 + r.get(16)?, 1 + r.get(16)?) != (m.w, m.h)
            {
                return None;
            }
            if r.flag()? {
                r.skip(32)?
            }
            self.hp = r.flag()?;
            self.filter = if r.flag()? {
                4
            } else {
                [1, 0, 2, 3][r.get(2)?]
            };
            if !error {
                self.previous = dec.previous.clone()
            }
        }
        let w = m.w;
        self.keep = !error && r.flag()?;
        self.parallel = error || r.flag()?;
        self.context = r.get(2)?;
        if self.key || error {
            if error || reset == 3 {
                dec.contexts = Default::default()
            } else if reset == 2 {
                dec.contexts[self.context] = Default::default()
            }
            self.context = 0;
            dec.adjust = [1, 0, -1, -1, 0, 0];
            dec.seg = Segments::default();
            dec.map.clear();
        } else {
            self.prob = dec.contexts[self.context].clone()
        }
        self.level = r.get(6)? as i32;
        self.sharp = r.get(3)? as i32;
        if r.flag()? {
            self.adjust = dec.adjust;
            if r.flag()? {
                for d in &mut self.adjust {
                    if r.flag()? {
                        *d = signed(&mut r, 6)?
                    }
                }
            }
        }
        let q = r.get(8)? as i32;
        let mut delta = [0; 3];
        for v in &mut delta {
            if r.flag()? {
                *v = signed(&mut r, 4)?
            }
        }
        self.lossless = q == 0 && delta == [0; 3];
        self.seg = dec.seg.clone();
        self.seg.read(&mut r)?;
        if self.seg.enabled && !self.key {
            self.old_map = std::mem::take(&mut dec.map);
        }
        let (dc, ac) = match self.depth {
            8 => (&DC, &AC),
            10 => (&DC10, &AC10),
            12 => (&DC12, &AC12),
            _ => return None,
        };
        for k in 0..8 {
            let base = self.seg.value(k, 0, q).clamp(0, 255);
            self.levels[k] = self.seg.value(k, 1, self.level).clamp(0, 63);
            let ix = |n: i32| (base + n).clamp(0, 255) as usize;
            self.q[k] = [
                [dc[ix(delta[0])], ac[ix(0)]],
                [dc[ix(delta[1])], ac[ix(delta[2])]],
            ];
        }
        let sb = w.div_ceil(64);
        while 64 << self.tile_x < sb {
            self.tile_x += 1
        }
        while sb >> (self.tile_x + 1) >= 4 && r.flag()? {
            self.tile_x += 1
        }
        self.tile_y = if r.flag()? { 1 + r.get(1)? } else { 0 };
        let len = r.get(16)?;
        let at = r.pos.div_ceil(8);
        let mut bits = compressed(b.get(at..at + len)?)?;
        self.tx = if self.lossless {
            0
        } else {
            let t = bits.take(2)?;
            if t == 3 { 3 + bits.flag()? as usize } else { t }
        };
        if self.tx == 4 {
            for sz in 1..4 {
                for ctx in 0..2 {
                    for j in 0..sz {
                        entropy::update(&mut bits, &mut self.prob.tx[sz * 6 + ctx * 3 + j])?
                    }
                }
            }
        }
        for sz in 0..=self.tx.min(3) {
            if bits.flag()? {
                for i in 0..432 {
                    if (9..18).contains(&(i % 108)) {
                        continue;
                    }
                    entropy::update(&mut bits, &mut self.prob.coeff[sz * 432 + i])?
                }
            }
        }
        for p in &mut self.prob.skip {
            entropy::update(&mut bits, p)?
        }
        if !self.key {
            motion::header(self, &mut bits)?
        }
        Some(at + len)
    }
}
#[derive(Clone, Copy, Default)]
struct Cell {
    second: usize,
    mv2: [motion::Mv; 4],
    seg: usize,
    predicted: bool,
    reference: usize,
    motion: usize,
    mv: [motion::Mv; 4],
    filter: usize,
    modes: [usize; 4],
    tx: usize,
    skip: bool,
    w: usize,
    h: usize,
}
#[derive(Default, Copy, Clone, PartialEq)]
enum Chroma {
    #[default]
    C420,
    C422,
    C444,
    Gbr,
}
impl Chroma {
    fn factors(self, i: usize) -> (usize, usize) {
        match (i, self) {
            (0, _) => (1, 1),
            (_, Self::C420) => (2, 2),
            (_, Self::C422) => (2, 1),
            _ => (1, 1),
        }
    }
}
// Profile 3 inserts a reserved bit immediately before show_existing_frame.
pub(crate) fn flags(v: u8) -> u8 {
    if v >> 4 == 11 { v << 1 } else { v }
}
struct Plane {
    stride: usize,
    width: usize,
    height: usize,
    max: i32,
    data: Vec<u16>,
    above: Vec<usize>,
    left: Vec<usize>,
}
impl Plane {
    fn new(width: usize, height: usize, depth: usize) -> Self {
        let stride = width.next_multiple_of(64);
        Self {
            stride,
            width,
            height,
            max: (1 << depth) - 1,
            data: vec![0; stride * height.next_multiple_of(64)],
            above: vec![0; stride / 4],
            left: vec![0; height.next_multiple_of(64) / 4],
        }
    }
}
struct Picture {
    chroma: Chroma,
    end: usize,
    start: usize,
    planes: [Plane; 3],
    cells: Vec<Cell>,
    cols: usize,
    rows: usize,
}
const MODES: [i8; 18] = [
    0, 2, -9, 4, -1, 6, 8, 12, -2, 10, -4, -5, -3, 14, -8, 16, -6, -7,
];
impl Picture {
    fn new(m: &Media, depth: usize, chroma: Chroma) -> Self {
        let cols = m.w.div_ceil(8);
        let rows = m.h.div_ceil(8);
        Self {
            chroma,
            cols,
            rows,
            end: cols,
            start: 0,
            cells: vec![Cell::default(); cols * rows],
            planes: std::array::from_fn(|i| {
                let (dx, dy) = chroma.factors(i);
                Plane::new(cols * 8 / dx, rows * 8 / dy, depth)
            }),
        }
    }
    fn output(&self, m: &mut Media) -> Option<()> {
        let mut bytes = vec![];
        let wide = m.signal.custom() && self.chroma != Chroma::Gbr;
        let shift = self.planes[0].max.count_ones() as usize - 8;
        for (i, p) in self.planes.iter().enumerate() {
            let (dx, dy) = self.chroma.factors(i);
            for row in p.data.chunks_exact(p.stride).take(m.h.div_ceil(dy)) {
                let row = row.get(..m.w.div_ceil(dx))?;
                if wide && shift > 0 {
                    bytes.extend(row.iter().flat_map(|v| v.to_le_bytes()))
                } else {
                    bytes.extend(row.iter().map(|v| (v >> shift) as u8))
                }
            }
        }
        m.room()?;
        if self.chroma == Chroma::Gbr {
            let n = m.w * m.h;
            if bytes.len() != 3 * n {
                return None;
            }
            m.frames.push(
                (0..n)
                    .flat_map(|i| [bytes[2 * n + i], bytes[i], bytes[n + i]])
                    .collect(),
            )
        } else if wide {
            m.frames.push(
                m.signal
                    .rgb_sampled(&bytes, m.w, m.h, shift, self.chroma.factors(1))?,
            )
        } else {
            m.yuv(
                &bytes,
                match self.chroma {
                    Chroma::C420 => b"420",
                    Chroma::C422 => b"422",
                    _ => b"444",
                },
            )?;
        }
        Some(())
    }
    fn block(
        &mut self,
        r: &mut Bool,
        h: &Header,
        x: usize,
        y: usize,
        w: usize,
        height: usize,
    ) -> Option<()> {
        if x >= self.cols || y >= self.rows {
            return Some(());
        }
        let a = if y == 0 {
            Cell::default()
        } else {
            self.cells[(y - 1) * self.cols + x]
        };
        let l = if x == self.start {
            Cell::default()
        } else {
            self.cells[y * self.cols + x - 1]
        };
        let mut cell = Cell {
            w,
            h: height,
            ..Default::default()
        };
        if h.seg.enabled {
            cell.predicted = !h.key
                && h.seg.update
                && h.seg.temporal
                && r.bit(h.seg.predict[a.predicted as usize + l.predicted as usize])?;
            if h.seg.update && !cell.predicted {
                cell.seg = r.tree(
                    &[2, 4, 6, 8, 10, 12, 0, -1, -2, -3, -4, -5, -6, -7],
                    &h.seg.tree,
                )?;
            } else if !h.key && h.old_map.len() == self.rows * self.cols {
                let mut id = 7;
                for j in y..(y + height.div_ceil(8)).min(self.rows) {
                    for i in x..(x + w.div_ceil(8)).min(self.cols) {
                        id = id.min(h.old_map[j * self.cols + i])
                    }
                }
                cell.seg = id as usize
            }
        }
        cell.skip = h.seg.feature(cell.seg, 3).is_some()
            || h.prob.skip[a.skip as usize + l.skip as usize].read(r)?;
        let ctx = match (y > 0, x > self.start) {
            (false, false) => 0,
            (true, false) => 2 * (a.reference == 0) as usize,
            (false, true) => 2 * (l.reference == 0) as usize,
            _ => match (a.reference == 0) as usize + (l.reference == 0) as usize {
                2 => 3,
                n => n,
            },
        };
        let inter = if h.key {
            false
        } else if let Some(id) = h.seg.feature(cell.seg, 2) {
            id != 0
        } else {
            h.prob.motion.intra[ctx].read(r)?
        };
        let max = ((w.min(height) / 4).ilog2() as usize).min(3);
        cell.tx = if h.tx == 4 && max != 0 && !(inter && cell.skip) {
            let mut u = if y == 0 || a.skip { max } else { a.tx };
            let mut v = if x == self.start || l.skip { max } else { l.tx };
            if y == 0 {
                u = v
            }
            if x == self.start {
                v = u
            }
            let off = max * 6 + 3 * usize::from(u + v > max);
            let mut t = 0;
            while t < max && h.prob.tx[off + t].read(r)? {
                t += 1
            }
            t
        } else {
            max.min(h.tx)
        };
        let uv = if inter {
            motion::modes(r, h, self, x, y, &mut cell, a, l)?;
            0
        } else {
            let (sx, sy) = (w.min(8) / 4, height.min(8) / 4);
            for j in (0..2).step_by(sy) {
                for i in (0..2).step_by(sx) {
                    let above = if j == 0 {
                        a.modes[2 + i]
                    } else {
                        cell.modes[i]
                    };
                    let left = if i == 0 {
                        l.modes[1 + 2 * j]
                    } else {
                        cell.modes[2 * j]
                    };
                    let group = match w.min(height) {
                        4 => 0,
                        8 => 1,
                        16 => 2,
                        _ => 3,
                    };
                    let mode = if h.key {
                        r.tree(&MODES, &KY[(above * 10 + left) * 9..])?
                    } else {
                        tree(r, &MODES, &h.prob.motion.y[group * 9..])?
                    };
                    for b in j..j + sy {
                        cell.modes[2 * b + i..2 * b + i + sx].fill(mode)
                    }
                }
            }
            let uv = cell.modes[3] * 9;
            if h.key {
                r.tree(&MODES, &KU[uv..])?
            } else {
                tree(r, &MODES, &h.prob.uv[uv..])?
            }
        };
        for j in y..(y + height.div_ceil(8)).min(self.rows) {
            self.cells[j * self.cols + x..j * self.cols + (x + w.div_ceil(8)).min(self.cols)]
                .fill(cell)
        }
        let mut any = false;
        for (i, p) in self.planes.iter_mut().enumerate() {
            let (dx, dy) = self.chroma.factors(i);
            let (x0, y0, bw, bh) = (x * 8 / dx, y * 8 / dy, w.max(8) / dx, height.max(8) / dy);
            let tx = cell.tx.min((bw.min(bh) / 4).ilog2() as usize);
            let n = 4 << tx;
            for yy in (0..bh).step_by(n) {
                for xx in (0..bw).step_by(n) {
                    let (px, py) = (x0 + xx, y0 + yy);
                    if px >= p.width || py >= p.height {
                        continue;
                    }
                    let mode = if i != 0 {
                        uv
                    } else if w < 8 || height < 8 {
                        cell.modes[yy / 4 * 2 + xx / 4]
                    } else {
                        cell.modes[3]
                    };
                    let ty = if inter || i != 0 || n == 32 || h.lossless {
                        0
                    } else {
                        [0, 1, 2, 0, 3, 1, 2, 2, 1, 3][mode]
                    };
                    if inter {
                        motion::render(
                            p,
                            &h.refs[cell.reference - 1].as_ref()?.planes[i],
                            cell,
                            px,
                            py,
                            (dx, dy),
                            n,
                            false,
                        );
                        if cell.second != 0 {
                            motion::render(
                                p,
                                &h.refs[cell.second - 1].as_ref()?.planes[i],
                                Cell {
                                    mv: cell.mv2,
                                    ..cell
                                },
                                px,
                                py,
                                (dx, dy),
                                n,
                                true,
                            )
                        }
                    } else {
                        predict::intra(p, px, py, n, mode, xx + n < bw, px != self.start * 8 / dx)
                    }
                    let top = &mut p.above[px / 4..(px + n) / 4];
                    let side = &mut p.left[py / 4..(py + n) / 4];
                    let mut data = [0; 1024];
                    let ctx = top.contains(&1) as usize + side.contains(&1) as usize;
                    let coded = !cell.skip
                        && entropy::coeff(r, h, cell.seg, tx, ty, ctx, i, inter, &mut data)?;
                    any |= coded;
                    top.fill(coded as usize);
                    side.fill(coded as usize);
                    if coded {
                        transform::inverse(&mut data, n, ty, h.lossless);
                        for k in 0..n * n {
                            let pos = (py + k / n) * p.stride + px + k % n;
                            p.data[pos] =
                                (p.data[pos] as i32).saturating_add(data[k]).clamp(0, p.max) as u16
                        }
                    }
                }
            }
        }
        if inter && !any && w.min(height) >= 8 {
            cell.skip = true;
            for j in y..(y + height / 8).min(self.rows) {
                self.cells[j * self.cols + x..j * self.cols + (x + w / 8).min(self.cols)].fill(cell)
            }
        }
        Some(())
    }
    fn partition(
        &mut self,
        r: &mut Bool,
        h: &Header,
        x: usize,
        y: usize,
        log: usize,
    ) -> Option<()> {
        if x >= self.cols || y >= self.rows {
            return Some(());
        }
        let n = 1 << log;
        let a = y > 0
            && (x..(x + n).min(self.cols)).any(|i| self.cells[(y - 1) * self.cols + i].w < n * 8);
        let l = x > self.start
            && (y..(y + n).min(self.rows)).any(|i| self.cells[i * self.cols + x - 1].h < n * 8);
        let ctx = 4 * log + 2 * l as usize + a as usize;
        let nodes = &h.prob.partition[3 * ctx..];
        let p = if h.key {
            std::array::from_fn::<_, 3, _>(|i| KP[3 * ctx + i])
        } else {
            std::array::from_fn(|i| nodes[i].value)
        };
        let part = match (x + n / 2 < self.cols, y + n / 2 < self.rows) {
            (true, true) => r.tree(&[0, 2, -1, 4, -2, -3], &p)?,
            (true, false) => {
                if r.bit(p[1])? {
                    3
                } else {
                    1
                }
            }
            (false, true) => {
                if r.bit(p[2])? {
                    3
                } else {
                    2
                }
            }
            _ => 3,
        };
        // Edge partitions imply branches that consume no bits.
        if !h.key {
            for i in 0..=part.min(2) {
                nodes[i].record(i < part)
            }
        }
        if log == 0 || part != 3 {
            let w = if part >= 2 { 4 * n } else { 8 * n };
            let bh = if part % 2 == 1 { 4 * n } else { 8 * n };
            self.block(r, h, x, y, w, bh)?;
            if n > 1 && part == 1 {
                self.block(r, h, x, y + n / 2, w, bh)?
            }
            if n > 1 && part == 2 {
                self.block(r, h, x + n / 2, y, w, bh)?
            }
        } else {
            for i in 0..4 {
                self.partition(r, h, x + i % 2 * n / 2, y + i / 2 * n / 2, log - 1)?
            }
        }
        Some(())
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    seg: Segments,
    map: Vec<u8>,
    slots: [Option<Arc<Picture>>; 8],
    contexts: [Box<Prob>; 4],
    chroma: Chroma,
    depth: usize,
    last_key: bool,
    adjust: [i32; 6],
    previous: Option<Arc<Picture>>,
}
impl Decoder {
    pub(crate) fn frame(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        let first = *b.first()?;
        if flags(first) & 8 != 0 {
            let slot = if first >> 4 == 11 {
                (first << 1 | b.get(1)? >> 7) & 7
            } else {
                first & 7
            };
            return self.slots[slot as usize].as_ref()?.output(m);
        }
        let mut header = Header::default();
        let offset = header.parse(m, b, self)?;
        let mut data = b.get(offset..)?;
        let mut pic = Picture::new(m, header.depth, header.chroma);
        let (cols, rows) = (1 << header.tile_x, 1 << header.tile_y);
        for j in 0..rows {
            for i in 0..cols {
                let len = if j + 1 == rows && i + 1 == cols {
                    data.len()
                } else {
                    let n = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
                    data = &data[4..];
                    n
                };
                let mut r = compressed(data.get(..len)?)?;
                data = &data[len..];
                let xcut = |i: usize| i * pic.cols.div_ceil(8) / cols * 8;
                let ycut = |j: usize| j * pic.rows.div_ceil(8) / rows * 8;
                pic.start = xcut(i);
                let xmax = xcut(i + 1);
                pic.end = xmax.min(pic.cols);
                for p in &mut pic.planes {
                    p.left.fill(0)
                }
                for y in (ycut(j)..ycut(j + 1)).step_by(8) {
                    for x in (pic.start..xmax).step_by(8) {
                        pic.partition(&mut r, &header, x, y, 3)?
                    }
                }
            }
        }
        filter::apply(&mut pic, &header);
        for (i, p) in pic.planes.iter_mut().enumerate() {
            let (dx, dy) = header.chroma.factors(i);
            p.width = m.w.div_ceil(dx);
            p.height = m.h.div_ceil(dy);
        }
        if header.seg.enabled {
            if header.seg.update {
                self.map = pic.cells.iter().map(|c| c.seg as u8).collect()
            } else {
                self.map = header.old_map
            }
        }
        self.seg = header.seg;
        self.adjust = header.adjust;
        if header.keep {
            header.prob.finish(
                &self.contexts[header.context],
                header.parallel,
                header.key,
                self.last_key,
            );
            self.contexts[header.context] = header.prob
        }
        self.depth = header.depth;
        self.chroma = header.chroma;
        self.last_key = header.key && !header.intra_only;
        let pic = Arc::new(pic);
        for i in 0..8 {
            if header.refresh & (1 << i) != 0 {
                self.slots[i] = Some(pic.clone())
            }
        }
        self.previous = header.show.then(|| pic.clone());
        if header.show {
            pic.output(m)?
        }
        Some(())
    }
}

pub(crate) fn sizes(tail: &[u8], len: usize) -> Option<Vec<usize>> {
    let marker = *tail.last()?;
    let width = (1 + ((marker >> 3) & 3)) as usize;
    let count = (1 + (marker & 7)) as usize;
    let span = 2 + width * count;
    if marker & 224 != 192 || tail.len() < span || tail[tail.len() - span] != marker {
        return Some(vec![len]);
    }
    let values = tail[tail.len() - span + 1..tail.len() - 1]
        .chunks_exact(width)
        .map(|b| b.iter().rev().fold(0usize, |x, &c| x * 256 + c as usize))
        .collect::<Vec<_>>();
    (values.iter().sum::<usize>() + span == len && !values.contains(&0)).then_some(values)
}
impl Decoder {
    pub(crate) fn packet(&mut self, m: &mut Media, mut b: &[u8]) -> Option<()> {
        let mut shown = false;
        for n in sizes(b, b.len())? {
            if shown {
                return None;
            }
            shown = flags(*b.first()?) & 10 != 0;
            self.frame(m, b.get(..n)?)?;
            b = &b[n..];
        }
        Some(())
    }
}

// VP9 sections 6.2 and 6.4. Segment features and the 8x8 map have
// independent update flags and persist across hidden reference pictures.
#[derive(Default, Clone)]
struct Segments {
    enabled: bool,
    update: bool,
    temporal: bool,
    absolute: bool,
    tree: [u8; 7],
    predict: [u8; 3],
    data: [[Option<i32>; 4]; 8],
}
impl Segments {
    fn read(&mut self, r: &mut Bits) -> Option<()> {
        self.enabled = r.flag()?;
        if !self.enabled {
            return Some(());
        }
        self.update = r.flag()?;
        if self.update {
            let probability = |r: &mut Bits| -> Option<u8> {
                Some(if r.flag()? { r.get(8)? as u8 } else { 255 })
            };
            for p in &mut self.tree {
                *p = probability(r)?
            }
            self.temporal = r.flag()?;
            if self.temporal {
                for p in &mut self.predict {
                    *p = probability(r)?
                }
            }
        }
        if r.flag()? {
            self.absolute = r.flag()?;
            for row in &mut self.data {
                for (i, v) in row.iter_mut().enumerate() {
                    *v = if r.flag()? {
                        Some(match i {
                            0 => signed(r, 8)?,
                            1 => signed(r, 6)?,
                            2 => r.get(2)? as i32,
                            _ => 0,
                        })
                    } else {
                        None
                    }
                }
            }
        }
        Some(())
    }
    fn feature(&self, k: usize, i: usize) -> Option<i32> {
        self.data[k][i].filter(|_| self.enabled)
    }
    fn value(&self, k: usize, i: usize, base: i32) -> i32 {
        self.feature(k, i)
            .map_or(base, |v| if self.absolute { v } else { base + v })
    }
}
