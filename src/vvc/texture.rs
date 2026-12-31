// Transform units, H.266 7.3.11.9 and 7.3.11.10, their residuals, 8.7.2 to
// 8.7.4, and the reconstruction of units.
use super::{context::*, intra::*, residual::*, transform::*, tree::*, unit::*, *};
/// One transform unit.
#[derive(Clone, Copy, Default, Debug)]
pub struct Piece {
    pub area: [usize; 4],
    /// Position and size in chroma samples, unless it has only luma.
    pub chroma: Option<[usize; 4]>,
    pub luma: bool,
    pub coded: [bool; 3],
    pub joint: bool,
    /// Residuals without a transform.
    pub plain: [bool; 3],
    start: [usize; 3],
    extent: [Extent; 3],
}
#[derive(Default)]
struct State {
    /// Coded luma of the unit before, and whether any was coded.
    last: bool,
    any: bool,
    /// Limits for selecting secondary and separable transforms.
    more: bool,
    spread: bool,
    outside: bool,
    several: bool,
}
impl Worker<'_> {
    pub fn residuals(&mut self, u: &mut Cu) -> Option<()> {
        let mut t = State::default();
        self.transform_tree(u, u.area(), &mut t)?;
        self.secondary_flag(u, &t);
        self.separable_flag(u, &t);
        Some(())
    }
    fn secondary_flag(&mut self, u: &mut Cu, t: &State) {
        let stripes = |n: usize, on: bool| if on { n / self.stripes(u) } else { n };
        let (w, h) = if u.has_luma() {
            (
                stripes(u.w, u.stripes == Stripes::Columns),
                stripes(u.h, u.stripes == Stripes::Rows),
            )
        } else {
            (u.w >> self.dx, u.h >> self.dy)
        };
        let skips = |p: &Piece| (0..3).any(|i| p.coded[i] && p.plain[i]);
        let plain = self.pieces.iter().any(skips);
        let large = 1 << self.s.max_t;
        if self.s.lfnst
            && w.min(h) >= 4
            && u.unit.mode == INTRA
            && !plain
            && (u.matrix.is_none() || w.min(h) >= 16)
            && u.w.max(u.h) <= large
            && (u.stripes != Stripes::None || t.more)
            && !t.spread
        {
            let context = LFNST + (u.tree != Tree::Single) as usize;
            if self.c.bin(context) {
                u.secondary = 1 + self.c.bin(LFNST + 2) as usize
            }
        }
    }
    fn separable_flag(&mut self, u: &mut Cu, t: &State) {
        let first = self.pieces[0];
        let may = match u.unit.mode {
            INTRA => self.s.mts_intra,
            INTER => self.s.mts_inter,
            _ => false,
        };
        if may
            && u.has_luma()
            && u.secondary == 0
            && !first.plain[0]
            && u.w.max(u.h) <= 32
            && u.stripes == Stripes::None
            && u.half.is_none()
            && !t.outside
            && t.several
        {
            u.select = self.c.unary(4, |i| MTS + i)
        }
    }
    /// Edges of a unit without coded residuals.
    pub fn no_residuals(&mut self, u: &Cu) {
        self.divide(u.area(), &mut |w, area| {
            let mut p = w.piece(u, area, 0);
            p.coded = [false; 3];
            w.outline(u, &p);
            Some(())
        });
    }
    /// Split an area into pieces that transforms can cover.
    fn divide(
        &mut self,
        area: [usize; 4],
        each: &mut dyn FnMut(&mut Self, [usize; 4]) -> Option<()>,
    ) -> Option<()> {
        let [x, y, w, h] = area;
        let most = 1 << self.s.max_t;
        if w > most && w > h {
            self.divide([x, y, w / 2, h], each)?;
            self.divide([x + w / 2, y, w / 2, h], each)
        } else if w.max(h) > most {
            self.divide([x, y, w, h / 2], each)?;
            self.divide([x, y + h / 2, w, h / 2], each)
        } else {
            each(self, area)
        }
    }
    fn stripes(&self, u: &Cu) -> usize {
        match u.stripes {
            Stripes::None => 1,
            _ if u.w * u.h == 32 => 2,
            _ => 4,
        }
    }
    fn transform_tree(&mut self, u: &Cu, area: [usize; 4], t: &mut State) -> Option<()> {
        let [x, y, w, h] = area;
        let n = self.stripes(u);
        if w.max(h) > 1 << self.s.max_t {
            return self.divide(area, &mut |s, area| s.transform_unit(u, area, 0, t));
        }
        if let Some(k) = u.half {
            let side = if k.vertical { w } else { h };
            let small = if k.quarter { side / 4 } else { side / 2 };
            let first = if k.second { side - small } else { small };
            for (part, at, size) in [(0, 0, first), (1, first, side - first)] {
                let area = if k.vertical {
                    [x + at, y, size, h]
                } else {
                    [x, y + at, w, size]
                };
                self.transform_unit(u, area, part, t)?
            }
            return Some(());
        }
        for part in 0..n {
            let area = match u.stripes {
                Stripes::None => area,
                Stripes::Rows => [x, y + part * h / n, w, h / n],
                Stripes::Columns => [x + part * w / n, y, w / n, h],
            };
            self.transform_unit(u, area, part, t)?
        }
        Some(())
    }
    /// Which components a transform unit has.
    fn piece(&self, u: &Cu, area: [usize; 4], part: usize) -> Piece {
        let last = part + 1 == self.stripes(u) || u.half.is_some();
        let has = u.tree != Tree::Luma && self.s.format != 0 && last;
        let [x, y, w, h] = if u.stripes == Stripes::None {
            area
        } else {
            u.area()
        };
        Piece {
            area,
            chroma: has.then_some([x >> self.dx, y >> self.dy, w >> self.dx, h >> self.dy]),
            luma: u.has_luma(),
            ..Default::default()
        }
    }
    fn transform_unit(
        &mut self,
        u: &Cu,
        area: [usize; 4],
        part: usize,
        t: &mut State,
    ) -> Option<()> {
        let mut p = self.piece(u, area, part);
        self.coded_flags(u, &mut p, part, t);
        self.transform_quantizers(u, &mut p)?;
        self.transform_levels(u, &mut p, t);
        if self.c.exhausted() {
            return None;
        }
        self.outline(u, &p);
        self.pieces.push(p);
        Some(())
    }
    fn coded_flags(&mut self, u: &Cu, p: &mut Piece, part: usize, t: &mut State) {
        let whole = u.stripes == Stripes::None;
        let intra = u.unit.mode == INTRA;
        // The other half of a unit has no residual.
        let empty = u.half.is_some_and(|k| (part == 0) == k.second);
        if p.chroma.is_some() && !empty {
            let context = CODED_CB + u.delta[1].is_some() as usize;
            p.coded[1] = self.c.bin(context);
            let context = if u.delta[1].is_some() {
                2
            } else {
                p.coded[1] as usize
            };
            p.coded[2] = self.c.bin(CODED_CR + context)
        }
        let colour = p.coded[1] || p.coded[2];
        if p.luma {
            let sent = if whole {
                !empty && (intra && !u.act || colour || u.w.max(u.h) > 1 << self.s.max_t)
            } else {
                part + 1 < self.stripes(u) || t.any
            };
            let context = if u.delta[0].is_some() {
                1
            } else if whole {
                0
            } else {
                2 + t.last as usize
            };
            // What is not sent must be coded, or the unit would be empty.
            p.coded[0] = if sent {
                self.c.bin(CODED_Y + context)
            } else {
                !empty
            };
            t.last = p.coded[0];
            t.any |= p.coded[0]
        }
    }
    fn transform_quantizers(&mut self, u: &Cu, p: &mut Piece) -> Option<()> {
        let intra = u.unit.mode == INTRA;
        let large = u.w.max(u.h) > 64;
        let colour = p.coded[1] || p.coded[2];
        if (large || p.coded[0] || colour) && p.luma && self.p.qp_delta && !self.state.delta_known {
            self.quantiser()?
        }
        if (large || colour)
            && u.tree != Tree::Luma
            && p.chroma.is_some()
            && self.sh.chroma_qp
            && !self.state.chroma_known
        {
            self.chroma_quantiser()
        }
        if self.s.joint && (intra && colour || p.coded[1] && p.coded[2]) {
            let context = 2 * p.coded[1] as usize + p.coded[2] as usize - 1;
            p.joint = self.c.bin(JOINT_FLAG + context)
        }
        Some(())
    }
    fn transform_levels(&mut self, u: &Cu, p: &mut Piece, t: &mut State) {
        let whole = u.stripes == Stripes::None;
        let [_, _, w, h] = p.area;
        for i in 0..3 {
            if !p.coded[i] || i == 2 && p.joint && p.coded[1] {
                continue;
            }
            let (w, h) = match (i, p.chroma) {
                (0, _) => (w, h),
                (_, Some([_, _, w, h])) => (w, h),
                _ => continue,
            };
            let delta = u.delta[(i > 0) as usize].is_some();
            p.plain[i] = delta
                || self.s.skip
                    && w.max(h) <= 1 << self.s.max_skip
                    && (whole || i > 0)
                    && u.half.is_none()
                    && self.c.bin(TRANSFORM_SKIP + (i > 0) as usize);
            let k = self.coding(u, i, delta);
            let logs = (w.ilog2() as usize, h.ilog2() as usize);
            p.start[i] = self.used;
            let out = &mut self.levels[self.used..][..w * h];
            self.used += w * h;
            if p.plain[i] && !self.sh.plain_skip {
                p.extent[i] = plain(&mut self.c, logs, k, out)
            } else {
                let history = self.s.persistent.then_some(&mut self.state.history[i]);
                let e = levels(&mut self.c, logs, k, history, out);
                t.more |= e.late && !p.plain[i];
                t.spread |= !e.secondary;
                t.outside |= !e.inside;
                t.several |= e.more && i == 0;
                p.extent[i] = e
            }
        }
    }
}
impl Worker<'_> {
    fn coding(&self, u: &Cu, i: usize, delta: bool) -> Coding {
        Coding {
            chroma: i > 0,
            dependent: self.sh.dependent,
            hide: self.sh.hide,
            short: self.s.mts && u.half.is_some(),
            reverse: self.sh.reverse_last,
            delta,
            extended: self.s.rice,
            base: match (self.s.rice, self.s.depth > 12, self.sh.kind == I) {
                (false, ..) => 4,
                (_, true, intra) => 2 - intra as u32,
                (_, false, intra) => 3 - intra as u32,
            },
            rice: self.sh.skip_rice,
        }
    }
    pub fn quantiser(&mut self) -> Option<()> {
        let mut v = self.c.unary(5, |i| QP_DELTA + (i > 0) as usize);
        if v == 5 {
            v += self.c.golomb(0)?
        }
        let sign = v > 0 && self.c.bypass();
        self.state.delta_known = true;
        let v = v.min(1 << 10) as i32;
        self.state.delta = if sign { -v } else { v };
        Some(())
    }
    pub fn chroma_quantiser(&mut self) {
        self.state.chroma_known = true;
        let list = &self.p.offsets;
        self.state.chroma_offset = [0; 3];
        if self.c.bin(CHROMA_QP) {
            let i = self.c.unary(list.len().max(1) - 1, |_| CHROMA_QP_INDEX);
            self.state.chroma_offset = list.get(i).copied().unwrap_or_default()
        }
    }
    /// Note the edges and coded residuals of a piece for deblocking.
    fn outline(&mut self, u: &Cu, p: &Piece) {
        let cols = self.side.cols;
        let size = |w: usize, h: usize| (w.ilog2() | h.ilog2() << 4) as u16;
        if p.luma {
            let [x, y, w, h] = p.area;
            let v = size(w.max(4), h.max(4)) | if p.coded[0] { HAS } else { 0 };
            Side::fill(&mut self.side.blocks[0], cols, p.area, v);
            // Narrow stripes share a cell.
            if x % 4 == 0 && y % 4 == 0 {
                self.side.mark(p.area, LEFT, LEFT << 1)
            } else if x % 4 == 0 {
                let cell = self.side.cell(x, y);
                self.side.edges[cell] |= LEFT
            }
        }
        if let Some([_, _, w, h]) = p.chroma {
            let area = if u.stripes == Stripes::None {
                p.area
            } else {
                u.area()
            };
            let mut v = size(w, h);
            for (on, bit) in [
                (p.coded[1] || p.joint, HAS),
                (p.coded[2] || p.joint, HAS_CR),
                (p.joint && p.coded[1] && p.coded[2], HAS_JOINT),
            ] {
                if on {
                    v |= bit
                }
            }
            Side::fill(&mut self.side.blocks[1], cols, area, v);
            self.side.mark(area, LEFT_CHROMA, LEFT_CHROMA << 1)
        }
    }
}

mod prediction;
mod reconstruction;
const SCALE: [[i32; 6]; 2] = [[40, 45, 51, 57, 64, 72], [57, 64, 72, 80, 90, 102]];
wide! {
    fn add(out: &mut [u16], stride: usize, size: (usize, usize), r: &transform::Block, most: i32) {
        let (w, h) = size;
        for (row, r) in out.chunks_mut(stride).zip(r.chunks_exact(w)).take(h) {
            for (d, r) in row[..w].iter_mut().zip(r) {
                *d = (*d as i32 + r).clamp(0, most) as u16
            }
        }
    }
}
wide! {
    /// Multiply levels by one factor. Only `n` columns and rows have any.
    fn scale(
        levels: &[i32],
        out: &mut transform::Block,
        stride: usize,
        n: (usize, usize),
        f: i32,
        shift: i32,
    ) {
        let round = 1i32 << (shift - 1);
        for (row, l) in out.chunks_exact_mut(stride).zip(levels.chunks_exact(stride)).take(n.1) {
            for (d, &l) in row[..n.0].iter_mut().zip(l) {
                *d = if f < 1 << 15 {
                    ((l * f + round) >> shift).clamp(-32768, 32767)
                } else {
                    ((l as i64 * f as i64 + round as i64) >> shift).clamp(-32768, 32767) as i32
                }
            }
        }
    }
}
/// Scaling matrix of a block, H.266 table 38.
fn matrix_id(intra: bool, c: usize, log: usize) -> usize {
    match (intra, log) {
        (true, 6) if c > 0 => 20 + c,
        (true, _) => 6 * log + c - 10,
        (false, 6) if c == 0 => 27,
        (false, 6) => 23 + c,
        (false, _) if c == 0 => 6 * log - 7,
        (false, _) => 6 * log + c - 7,
    }
}
fn matrix_scale(
    (l, id): (&Scaling, usize),
    levels: &[i32],
    out: &mut transform::Block,
    (lw, lh): (usize, usize),
    n: (usize, usize),
    (f, shift): (i32, i32),
) {
    let log = match id {
        0..2 => 1,
        2..8 => 2,
        _ => 3,
    };
    let factors = &l.factor[id];
    for y in 0..n.1 {
        let row = ((y << log) >> lh) << log;
        for x in 0..n.0 {
            let v = levels[(y << lw) + x];
            if v == 0 {
                continue;
            }
            let m = if id > 13 && x + y == 0 {
                l.first[id]
            } else {
                factors[row + ((x << log) >> lw)]
            };
            let v = v as i64 * (m as i32 * f) as i64;
            out[(y << lw) + x] = ((v + (1 << (shift - 1))) >> shift).clamp(-32768, 32767) as i32
        }
    }
}
/// Levels that are differences from those on the left or above.
fn accumulate(levels: &mut [i32], w: usize, down: bool) {
    if down {
        for i in w..levels.len() {
            levels[i] = (levels[i] + levels[i - w]).clamp(-32768, 32767)
        }
    } else {
        for row in levels.chunks_exact_mut(w) {
            for i in 1..w {
                row[i] = (row[i] + row[i - 1]).clamp(-32768, 32767)
            }
        }
    }
}
#[test]
fn matrix_numbers() {
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(true, 0, l)),
        [2, 8, 14, 20, 26]
    );
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(true, 2, l)),
        [4, 10, 16, 22, 22]
    );
    assert_eq!(
        [2, 3, 4, 5, 6].map(|l| matrix_id(false, 0, l)),
        [5, 11, 17, 23, 27]
    );
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|l| matrix_id(false, 1, l)),
        [0, 6, 12, 18, 24, 24]
    );
    assert_eq!(
        [1, 2, 3, 4, 5, 6].map(|l| matrix_id(false, 2, l)),
        [1, 7, 13, 19, 25, 25]
    );
}
