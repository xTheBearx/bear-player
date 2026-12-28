//! Transform sizes, coefficient neighborhoods and reconstruction for
//! quantized inter pictures. Coordinates use samples in each plane.
use super::{Symbols, partition::Block, quant::Coeff};

#[derive(Clone)]
pub(super) struct State {
    pub lr: super::restoration::Model,
    pub modes: Box<super::quant::Modes>,
    pub coeff: Box<Coeff>,
    split: [[usize; 3]; 21],
}
impl State {
    pub fn new(mut coeff: Box<Coeff>) -> Self {
        coeff.reset();
        Self {
            lr: Default::default(),
            modes: Box::default(),
            coeff,
            split: [
                28581, 23846, 20847, 24315, 18196, 12133, 18791, 10887, 11005, 27179, 20004, 11281,
                26549, 19308, 14224, 28015, 21546, 14400, 28165, 22401, 16088,
            ]
            .map(|v| [v, 32768, 0]),
        }
    }
    pub fn reset(&mut self) {
        self.coeff.reset();
        self.modes.reset();
        self.lr.reset();
        for c in &mut self.split {
            c[2] = 0
        }
    }
}
#[derive(Clone, Copy, Default)]
struct Cell {
    size: [u8; 2],
    level: u8,
    sign: i8,
    kind: u8,
}
pub(super) struct Frame {
    w: usize,
    h: usize,
    cells: [Vec<Cell>; 3],
    pub levels: Vec<[i8; 4]>,
    pub indices: Vec<Option<usize>>,
    pub coded: Vec<bool>,
    pub edges: Vec<(usize, usize, usize, usize, usize)>,
    pub select: bool,
}
impl Frame {
    pub fn new(w: usize, h: usize, select: bool) -> Self {
        Self {
            w,
            h,
            select,
            cells: [w * h / 16, w * h / 64, w * h / 64].map(|n| vec![Cell::default(); n]),
            levels: vec![[0; 4]; w.div_ceil(64) * h.div_ceil(64)],
            indices: vec![None; w.div_ceil(64) * h.div_ceil(64)],
            coded: vec![false; w * h / 64],
            edges: Vec::new(),
        }
    }
    pub fn store_levels(&mut self, b: Block, sb: usize, levels: [i8; 4]) {
        for y in (b.y..(b.y + sb).min(self.h)).step_by(64) {
            for x in (b.x..(b.x + sb).min(self.w)).step_by(64) {
                self.levels[y / 64 * self.w.div_ceil(64) + x / 64] = levels;
            }
        }
    }
    fn partition(
        &mut self,
        s: &mut Symbols,
        model: &mut State,
        b: Block,
        depth: usize,
        max: usize,
    ) -> Option<()> {
        let Block { x, y, w, h } = b;
        if x >= self.w || y >= self.h {
            return Some(());
        }
        let stride = self.w / 4;
        let pos = y / 4 * stride + x / 4;
        let cells = &mut self.cells[0];
        let split = if self.select && w.max(h) > 4 && depth < 2 {
            let a = y != 0 && (cells[pos - stride].size[0] as usize) < w;
            let l = x != 0 && (cells[pos - 1].size[1] as usize) < h;
            let ctx = 6 * (6 - max.ilog2() as usize)
                + 3 * usize::from(w.max(h) != max)
                + a as usize
                + l as usize;
            s.read(model.split.get_mut(ctx)?)? != 0
        } else {
            false
        };
        if split {
            let half = w.max(h) / 2;
            let (tw, th) = (w.min(half), h.min(half));
            for j in (y..y + h).step_by(th) {
                for i in (x..x + w).step_by(tw) {
                    self.partition(
                        s,
                        model,
                        Block {
                            x: i,
                            y: j,
                            w: tw,
                            h: th,
                        },
                        depth + 1,
                        max,
                    )?;
                }
            }
        } else {
            for j in (y..(y + h).min(self.h)).step_by(4) {
                for i in (x..(x + w).min(self.w)).step_by(4) {
                    cells[j / 4 * stride + i / 4].size = [w as u8, h as u8];
                }
            }
        }
        Some(())
    }
    pub fn begin(
        &mut self,
        s: &mut Symbols,
        model: &mut State,
        b: Block,
        skip: bool,
    ) -> Option<()> {
        if b.w.max(b.h) > 128 || b.w.max(b.h) > 4 * b.w.min(b.h) {
            return None;
        }
        let stride = self.w.div_ceil(64);
        let index = self.indices[b.y / 64 * stride + b.x / 64];
        for y in (b.y..(b.y + b.h).min(self.h)).step_by(64) {
            for x in (b.x..(b.x + b.w).min(self.w)).step_by(64) {
                self.indices[y / 64 * stride + x / 64] = index;
                let region = Block {
                    x,
                    y,
                    w: b.w.min(64),
                    h: b.h.min(64),
                };
                self.partition(
                    s,
                    model,
                    region,
                    if skip { 2 } else { 0 },
                    region.w.max(region.h),
                )?;
            }
        }
        if !skip {
            for y in (b.y..(b.y + b.h).min(self.h)).step_by(8) {
                for x in (b.x..(b.x + b.w).min(self.w)).step_by(8) {
                    self.coded[y / 8 * (self.w / 8) + x / 8] = true;
                }
            }
        }
        Some(())
    }
    pub fn above_size(&self, x: usize, y: usize) -> usize {
        if y == 0 {
            0
        } else {
            self.cells[0][(y / 4 - 1) * (self.w / 4) + x / 4].size[0] as usize
        }
    }
    pub fn left_size(&self, x: usize, y: usize) -> usize {
        if x == 0 {
            0
        } else {
            self.cells[0][y / 4 * (self.w / 4) + x / 4 - 1].size[1] as usize
        }
    }
    pub fn residual(
        &mut self,
        s: &mut Symbols,
        m: &mut State,
        p: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        b: Block,
        skip: bool,
        intra: Option<(usize, usize)>,
    ) -> Option<super::quant::Block> {
        let sub = usize::from(p != 0);
        let (stride, height) = (self.w >> sub, self.h >> sub);
        let pitch = stride / 4;
        let pos = y / 4 * pitch + x / 4;
        let cells = &self.cells[p];
        let (mut a, mut l, mut sign) = (0, 0, 0);
        if y != 0 {
            for k in 0..w.min(stride - x) / 4 {
                let c = cells[pos - pitch + k];
                a = a.max(c.level);
                sign += c.sign as i32;
            }
        }
        if x != 0 {
            for k in 0..h.min(height - y) / 4 {
                let c = cells[pos - 1 + k * pitch];
                l = l.max(c.level);
                sign += c.sign as i32;
            }
        }
        let (lo, hi) = (a.min(l), a.max(l));
        let split = if (w, h) == ((b.w >> sub).max(4), (b.h >> sub).max(4)) {
            None
        } else {
            Some(match (lo, hi) {
                (0, 0) => 0,
                (0, 1..=3) => 1,
                (0, _) => 2,
                (_, 1..=3) => 3,
                (1..=3, _) => 4,
                _ => 5,
            })
        };
        let inherited = if p == 0 {
            0
        } else {
            // Shared chroma inherits the transform of the current luma block.
            let row = (y / 2).max(b.y / 4);
            let col = (x / 2).max(b.x / 4);
            self.cells[0][row * (self.w / 4) + col].kind as usize
        };
        let (mode, color) = intra.unwrap_or_default();
        let (block, level, dc) = if skip {
            (super::quant::Block::Constant(0), 0, 0)
        } else {
            m.coeff.read(
                s,
                p,
                sign,
                usize::from(a != 0) + usize::from(l != 0),
                split,
                w,
                h,
                mode,
                color,
                if intra.is_some() {
                    None
                } else {
                    Some(inherited)
                },
            )?
        };
        let kind = if skip { 0 } else { m.coeff.last_kind };
        self.edges.push((p, x, y, w, h));
        for j in (y..(y + h).min(height)).step_by(4) {
            for i in (x..(x + w).min(stride)).step_by(4) {
                self.cells[p][j / 4 * pitch + i / 4] = Cell {
                    size: [w as u8, h as u8],
                    level: level as u8,
                    sign: dc as i8,
                    kind: kind as u8,
                };
            }
        }
        Some(block)
    }
    pub fn plane(
        &mut self,
        s: &mut Symbols,
        m: &mut State,
        p: usize,
        b: Block,
        skip: bool,
        offset: (usize, usize),
        mut out: Option<&mut [u16]>,
        depth: usize,
    ) -> Option<()> {
        let sub = usize::from(p != 0);
        let (stride, height) = (self.w >> sub, self.h >> sub);
        let (x0, y0) = (
            ((b.x + offset.0) >> sub) & !3,
            ((b.y + offset.1) >> sub) & !3,
        );
        let (bw, bh) = ((b.w.min(64) >> sub).max(4), (b.h.min(64) >> sub).max(4));
        let pitch = stride / 4;
        if skip {
            self.edges.push((p, x0, y0, bw, bh));
            return Some(());
        }
        let mut pending = vec![(x0, y0, bw, bh)];
        while let Some((x, y, w, h)) = pending.pop() {
            if x >= stride || y >= height {
                continue;
            }
            let pos = y / 4 * pitch + x / 4;
            let cells = &self.cells[p];
            if p == 0 && cells[pos].size != [w as u8, h as u8] {
                let half = w.max(h) / 2;
                if half < 4 {
                    return None;
                }
                let (tw, th) = (w.min(half), h.min(half));
                for j in (y..y + h).step_by(th).rev() {
                    for i in (x..x + w).step_by(tw).rev() {
                        pending.push((i, j, tw, th))
                    }
                }
                continue;
            }
            let block = self.residual(s, m, p, x, y, w, h, b, skip, None)?;
            let dst = out.as_deref_mut()?;
            for j in 0..h.min(height - y) {
                for i in 0..w.min(stride - x) {
                    let k = (y + j) * stride + x + i;
                    dst[k] =
                        (dst[k] as i32 + block.at(j * w + i)).clamp(0, (1 << depth) - 1) as u16;
                }
            }
        }
        Some(())
    }
}
