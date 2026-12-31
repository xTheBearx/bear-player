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
        if self.secondary_possible(u) && !t.spread && (u.stripes != Stripes::None || t.more) {
            let context = LFNST + (u.tree != Tree::Single) as usize;
            if self.c.bin(context) {
                u.secondary = 1 + self.c.bin(LFNST + 2) as usize
            }
        }
    }
    fn secondary_possible(&self, u: &Cu) -> bool {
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
        self.s.lfnst
            && w.min(h) >= 4
            && u.unit.mode == INTRA
            && !plain
            && (u.matrix.is_none() || w.min(h) >= 16)
            && u.w.max(u.h) <= large
    }
    fn separable_flag(&mut self, u: &mut Cu, t: &State) {
        let first = self.pieces[0];
        if self.separable_allowed(u) && !t.outside && t.several && u.has_luma() && !first.plain[0] {
            u.select = self.c.unary(4, |i| MTS + i)
        }
    }
    fn separable_allowed(&self, u: &Cu) -> bool {
        let may = match u.unit.mode {
            INTRA => self.s.mts_intra,
            INTER => self.s.mts_inter,
            _ => false,
        };
        may && u.secondary == 0
            && u.w.max(u.h) <= 32
            && u.stripes == Stripes::None
            && u.half.is_none()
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
            return self.transform_halves(u, area, k, t);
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
    fn transform_halves(
        &mut self,
        u: &Cu,
        [x, y, w, h]: [usize; 4],
        k: Half,
        t: &mut State,
    ) -> Option<()> {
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
        // The other half of a unit has no residual.
        let empty = u.half.is_some_and(|k| (part == 0) == k.second);
        self.chroma_flags(u, p, empty);
        if p.luma {
            let sent = self.luma_sent(u, p, (part, empty), t);
            let whole = u.stripes == Stripes::None;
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
    fn luma_sent(&self, u: &Cu, p: &Piece, (part, empty): (usize, bool), t: &State) -> bool {
        let whole = u.stripes == Stripes::None;
        let intra = u.unit.mode == INTRA;
        let colour = p.coded[1] || p.coded[2];
        if whole {
            !empty && (intra && !u.act || colour || u.w.max(u.h) > 1 << self.s.max_t)
        } else {
            part + 1 < self.stripes(u) || t.any
        }
    }
    fn chroma_flags(&mut self, u: &Cu, p: &mut Piece, empty: bool) {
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
    }
    fn transform_quantizers(&mut self, u: &Cu, p: &mut Piece) -> Option<()> {
        let large = u.w.max(u.h) > 64;
        let colour = p.coded[1] || p.coded[2];
        let has_chroma_or_large = large || colour;
        if (has_chroma_or_large || p.coded[0])
            && p.luma
            && self.p.qp_delta
            && !self.state.delta_known
        {
            self.quantiser()?
        }
        self.chroma_delta(u, p, has_chroma_or_large);
        if self.s.joint && p.joint_possible(u.unit.mode == INTRA) {
            let context = 2 * p.coded[1] as usize + p.coded[2] as usize - 1;
            p.joint = self.c.bin(JOINT_FLAG + context)
        }
        Some(())
    }
    fn chroma_delta(&mut self, u: &Cu, p: &Piece, needed: bool) {
        if needed
            && u.tree != Tree::Luma
            && p.chroma.is_some()
            && self.sh.chroma_qp
            && !self.state.chroma_known
        {
            self.chroma_quantiser()
        }
    }
    fn transform_levels(&mut self, u: &Cu, p: &mut Piece, t: &mut State) {
        for i in 0..3 {
            let Some((w, h)) = p.coded_size(i) else {
                continue;
            };
            let delta = u.delta[(i > 0) as usize].is_some();
            p.plain[i] = delta || self.skip_transform(u, i, (w, h));
            let k = self.coding(u, i, delta);
            let logs = (w.ilog2() as usize, h.ilog2() as usize);
            p.start[i] = self.used;
            let out = &mut self.levels[self.used..][..w * h];
            self.used += w * h;
            if p.plain[i] && !self.sh.plain_skip {
                p.extent[i] = plain(&mut self.c, logs, k, out)
            } else {
                let history = self.s.persistent.then_some(&mut self.state.history[i]);
                let e = levels(&mut self.c, logs, (k, history), out);
                t.more |= e.late && !p.plain[i];
                t.spread |= !e.secondary;
                t.outside |= !e.inside;
                t.several |= e.more && i == 0;
                p.extent[i] = e
            }
        }
    }
    fn skip_transform(&mut self, u: &Cu, i: usize, (w, h): (usize, usize)) -> bool {
        let whole = u.stripes == Stripes::None;
        self.s.skip
            && w.max(h) <= 1 << self.s.max_skip
            && (whole || i > 0)
            && u.half.is_none()
            && self.c.bin(TRANSFORM_SKIP + (i > 0) as usize)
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
            let v = size(w, h) | p.chroma_bits();
            Side::fill(&mut self.side.blocks[1], cols, area, v);
            self.side.mark(area, LEFT_CHROMA, LEFT_CHROMA << 1)
        }
    }
}
impl Piece {
    fn joint_possible(&self, intra: bool) -> bool {
        let [_, a, b] = self.coded;
        intra && (a || b) || a && b
    }
    fn chroma_bits(&self) -> u16 {
        let mut v = 0;
        for (on, bit) in [
            (self.coded[1] || self.joint, HAS),
            (self.coded[2] || self.joint, HAS_CR),
            (self.joint && self.coded[1] && self.coded[2], HAS_JOINT),
        ] {
            if on {
                v |= bit
            }
        }
        v
    }
}
mod prediction;
mod quantization;
mod reconstruction;
use quantization::*;

impl Piece {
    fn coded_size(&self, i: usize) -> Option<(usize, usize)> {
        if !self.coded[i] || i == 2 && self.joint && self.coded[1] {
            return None;
        }
        let [_, _, w, h] = if i == 0 { self.area } else { self.chroma? };
        Some((w, h))
    }
}
#[test]
fn joint_coefficients_are_read_once_but_mark_both_chroma_edges() {
    let mut p = Piece {
        chroma: Some([0, 0, 4, 8]),
        coded: [false, true, true],
        joint: true,
        ..Default::default()
    };
    assert_eq!(p.coded_size(1), Some((4, 8)));
    assert_eq!(p.coded_size(2), None);
    assert_eq!(p.chroma_bits(), HAS | HAS_CR | HAS_JOINT);
    p.coded[1] = false;
    assert_eq!(p.coded_size(2), Some((4, 8)));
    assert_eq!(p.chroma_bits(), HAS | HAS_CR);
    assert!(p.joint_possible(true));
    assert!(!p.joint_possible(false));
}
