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
    part: usize,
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
        let first = self.pieces[0];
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
        Some(())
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
            part,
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
        let [_, _, w, h] = area;
        let whole = u.stripes == Stripes::None;
        let intra = u.unit.mode == INTRA;
        // The other half of a unit has no residual.
        let empty = u.half.is_some_and(|k| (part == 0) == k.second);
        let large = u.w.max(u.h) > 64;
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
        if (large || p.coded[0] || colour) && p.luma && self.p.qp_delta && !self.delta_known {
            self.quantiser()?
        }
        if (large || colour)
            && u.tree != Tree::Luma
            && p.chroma.is_some()
            && self.sh.chroma_qp
            && !self.chroma_known
        {
            self.chroma_quantiser()
        }
        if self.s.joint && (intra && colour || p.coded[1] && p.coded[2]) {
            let context = 2 * p.coded[1] as usize + p.coded[2] as usize - 1;
            p.joint = self.c.bin(JOINT_FLAG + context)
        }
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
            let k = Coding {
                chroma: i > 0,
                dependent: self.sh.dependent,
                hide: self.sh.hide,
                short: self.s.mts && u.half.is_some(),
                reverse: self.sh.reverse_last,
                skip: p.plain[i],
                delta,
                extended: self.s.rice,
                base: match (self.s.rice, self.s.depth > 12, self.sh.kind == I) {
                    (false, ..) => 4,
                    (_, true, intra) => 2 - intra as u32,
                    (_, false, intra) => 3 - intra as u32,
                },
                rice: self.sh.skip_rice,
            };
            let logs = (w.ilog2() as usize, h.ilog2() as usize);
            p.start[i] = self.used;
            let out = &mut self.levels[self.used..][..w * h];
            self.used += w * h;
            if p.plain[i] && !self.sh.plain_skip {
                p.extent[i] = plain(&mut self.c, logs, k, out)
            } else {
                let history = self.s.persistent.then_some(&mut self.history[i]);
                let e = levels(&mut self.c, logs, k, history, out);
                t.more |= e.late && !p.plain[i];
                t.spread |= !e.secondary;
                t.outside |= !e.inside;
                t.several |= e.more && i == 0;
                p.extent[i] = e
            }
        }
        if self.c.exhausted() {
            return None;
        }
        self.outline(u, &p);
        self.pieces.push(p);
        Some(())
    }
    pub fn quantiser(&mut self) -> Option<()> {
        let mut v = self.c.unary(5, |i| QP_DELTA + (i > 0) as usize);
        if v == 5 {
            v += self.c.golomb(0)?
        }
        let sign = v > 0 && self.c.bypass();
        self.delta_known = true;
        let v = v.min(1 << 10) as i32;
        self.delta = if sign { -v } else { v };
        Some(())
    }
    pub fn chroma_quantiser(&mut self) {
        self.chroma_known = true;
        let list = &self.p.offsets;
        self.chroma_offset = [0; 3];
        if self.c.bin(CHROMA_QP) {
            let i = self.c.unary(list.len().max(1) - 1, |_| CHROMA_QP_INDEX);
            self.chroma_offset = list.get(i).copied().unwrap_or_default()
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
                self.side.mark(p.area, LEFT)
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
            self.side.mark(area, LEFT_CHROMA)
        }
    }
    /// Predict and reconstruct a unit.
    pub fn rebuild(&mut self, u: &Cu) {
        let intra = u.unit.mode == INTRA;
        #[cfg(test)]
        if std::env::var("BEAR_VVC_TRACE").is_ok() {
            eprintln!(
                "U {} {:?} {} {} {} {} {u:?} pieces {:?}",
                self.pic.poc, u.tree, u.x, u.y, u.w, u.h, self.pieces
            )
        }
        if !intra {
            self.predict_unit(u);
            self.cover(u)
        }
        let cols = self.side.cols;
        for i in 0..self.pieces.len() {
            let p = self.pieces[i];
            if u.act {
                self.colours(u, &p)
            }
            if p.luma {
                if intra {
                    self.predict_luma(u, &p)
                }
                #[cfg(test)]
                if std::env::var("BEAR_VVC_TRACE").is_ok() {
                    let pl = &self.pic.planes[0];
                    eprintln!(
                        "P {} {} {:?}",
                        u.x,
                        u.y,
                        &pl.data[p.area[1] * pl.stride + p.area[0]..][..p.area[2]]
                    )
                }
                if p.coded[0] || u.act {
                    if !u.act {
                        self.residual(u, &p, 0)
                    }
                    self.add(0, p.area)
                }
                if intra {
                    Side::fill(&mut self.side.owner[0], cols, p.area, u.id)
                }
            }
            let Some(area) = p.chroma else {
                continue;
            };
            let colour = p.coded[1] || p.coded[2];
            if colour && !u.act {
                self.chroma_residuals(u, &p)
            }
            let scale = colour || u.act;
            let factor = (scale && self.curve.is_some() && self.h.chroma_scale && self.sh.lmcs)
                .then(|| area[2] * area[3] > 4)
                .unwrap_or(false)
                .then(|| self.luma_factor(area[0] << self.dx, area[1] << self.dy));
            for c in 1..3 {
                if intra {
                    self.predict_chroma(u, c, area)
                }
                #[cfg(test)]
                if std::env::var("BEAR_VVC_TRACE").is_ok() {
                    let pl = &self.pic.planes[c];
                    for j in 0..area[3].min(4) {
                        eprintln!(
                            "C{c} {} {} {:?} {:?} {factor:?}",
                            u.x,
                            u.y,
                            &pl.data[(area[1] + j) * pl.stride + area[0]..][..area[2]],
                            (p.coded[c] || p.joint || u.act)
                                .then(|| &self.work[c][j * area[2]..][..area[2]])
                        )
                    }
                }
                if p.coded[c] || p.joint || u.act {
                    if let Some(f) = factor {
                        let most = 1 << self.s.depth;
                        for v in &mut self.work[c][..area[2] * area[3]] {
                            let r = (*v).clamp(-most, most - 1);
                            *v = r.signum() * ((r.abs() * f + (1 << 10)) >> 11)
                        }
                    }
                    self.add(c, area)
                }
            }
            if intra {
                let area = if u.stripes == Stripes::None {
                    p.area
                } else {
                    u.area()
                };
                Side::fill(&mut self.side.owner[1], cols, area, u.id)
            }
        }
    }
    fn add(&mut self, c: usize, [x, y, w, h]: [usize; 4]) {
        let p = &mut self.pic.planes[c];
        add(
            &mut p.data[y * p.stride + x..],
            p.stride,
            (w, h),
            &self.work[c],
            (1 << self.s.depth) - 1,
        )
    }
    /// Residuals of all components in another colour space, H.266 8.7.4.6.
    fn colours(&mut self, u: &Cu, p: &Piece) {
        let n = p.area[2] * p.area[3];
        if p.coded[0] {
            self.residual(u, p, 0)
        } else {
            self.work[0][..n].fill(0)
        }
        self.chroma_residuals(u, p);
        for i in 1..3 {
            if !p.coded[i] && !p.joint {
                self.work[i][..n].fill(0)
            }
        }
        let most = 1 << (self.s.depth + 1);
        let [a, b, c] = &mut *self.work;
        for ((y, cb), cr) in a[..n].iter_mut().zip(b).zip(c) {
            let [l, g, o] = [*y, *cb, *cr].map(|v| v.clamp(-most, most - 1));
            let t = l - (g >> 1);
            *y = g + t;
            *cb = t - (o >> 1);
            *cr = o + *cb
        }
    }
    fn chroma_residuals(&mut self, u: &Cu, p: &Piece) {
        for i in 1..3 {
            if p.coded[i] && !(i == 2 && p.joint && p.coded[1]) {
                self.residual(u, p, i)
            }
        }
        if p.joint {
            let n = p.chroma.map_or(0, |a| a[2] * a[3]);
            let sign = if self.h.joint_sign { -1 } else { 1 };
            let shift = !(p.coded[1] && p.coded[2]) as i32;
            let [_, b, c] = &mut *self.work;
            let (from, to) = if p.coded[1] { (b, c) } else { (c, b) };
            for (d, s) in to[..n].iter_mut().zip(from) {
                *d = (sign * *s) >> shift
            }
        }
    }
    /// Turn the levels of a block into its residual.
    fn residual(&mut self, u: &Cu, p: &Piece, c: usize) {
        let [_, _, w, h] = if c == 0 {
            p.area
        } else {
            p.chroma.unwrap_or(p.area)
        };
        let (lw, lh) = (w.ilog2() as usize, h.ilog2() as usize);
        let e = p.extent[c];
        let joint = c > 0 && p.joint && p.coded[1] && p.coded[2];
        let low = self.s.low();
        let mut qp = low
            + match c {
                0 => u.unit.qp,
                _ if joint => u.unit.chroma[2],
                _ => u.unit.chroma[c - 1],
            } as i32;
        if u.act {
            qp += [-5, 1, if joint { 1 } else { 3 }][c]
        }
        let mode = match c {
            0 => u.mode,
            _ if u.chroma >= LINEAR => self.followed(u),
            _ => u.chroma,
        };
        let kinds = if c == 0 {
            self.kinds(u, w, h)
        } else {
            Default::default()
        };
        let levels = &mut self.levels[p.start[c]..][..w * h];
        let out = &mut self.work[c];
        let depth = self.s.depth as i32;
        if p.plain[c] {
            let qp = qp.clamp(self.s.min_skip_qp, 63 + low);
            if let Some(down) = u.delta[(c > 0) as usize] {
                accumulate(levels, w, down)
            }
            let f = 16 * SCALE[0][(qp % 6) as usize] << (qp / 6);
            scale(levels, out, w, (w, h), f, 10);
            return;
        }
        out[..w * h].fill(0);
        let oblong = (lw + lh) & 1;
        let shift = depth - 5 + (oblong + (lw + lh) / 2) as i32 + self.sh.dependent as i32;
        let qp = qp.clamp(0, 63 + low) + self.sh.dependent as i32;
        let f = SCALE[oblong][(qp % 6) as usize] << (qp / 6);
        let secondary = if (c == 0) == u.has_luma() {
            u.secondary
        } else {
            0
        };
        let lists = self.scaling.filter(|_| {
            self.sh.scaling
                && (secondary == 0 || self.s.scaling_lfnst)
                && (self.s.scaling_act || self.s.scaling_colour != u.act)
        });
        if let Some(l) = lists {
            matrix_scale(
                l,
                matrix_id(u.unit.mode == INTRA, c, lw.max(lh)),
                levels,
                out,
                (lw, lh),
                (e.w, e.h),
                f,
                shift,
            )
        } else {
            scale(levels, out, w, (e.w, e.h), 16 * f, shift)
        }
        let mut n = (e.w, e.h);
        if secondary > 0 {
            let (a, b) = if c == 0 && u.stripes != Stripes::None {
                (u.unit.w as usize, u.unit.h as usize)
            } else {
                (lw, lh)
            };
            transform::secondary(out, (lw, lh), widen(mode, a, b), secondary - 1, 15);
            let side = if lw < 3 || lh < 3 { 4 } else { 8 };
            n = (side, side)
        }
        let most = |k: Kind| if k == Kind::Cosine { 32 } else { 16 };
        n = (n.0.min(most(kinds.0)), n.1.min(most(kinds.1)));
        let shift = if w > 1 && h > 1 { 20 } else { 21 } - depth;
        inverse(out, (lw, lh), n, kinds, shift, 15)
    }
    /// Horizontal and vertical transforms of a luma block.
    fn kinds(&self, u: &Cu, w: usize, h: usize) -> (Kind, Kind) {
        use Kind::*;
        let stripes = u.stripes != Stripes::None;
        if stripes && u.secondary > 0 || !self.s.mts {
            return (Cosine, Cosine);
        }
        if let Some(k) = u.half
            && w.max(h) <= 32
        {
            let along = if k.second { Sine } else { Flipped };
            return if k.vertical {
                (along, Sine)
            } else {
                (Sine, along)
            };
        }
        let implied =
            !self.s.mts_intra && u.unit.mode == INTRA && u.secondary == 0 && u.matrix.is_none();
        if stripes || implied {
            let kind = |n: usize| if (4..=16).contains(&n) { Sine } else { Cosine };
            return (kind(w), kind(h));
        }
        [
            (Cosine, Cosine),
            (Sine, Sine),
            (Flipped, Sine),
            (Sine, Flipped),
            (Flipped, Flipped),
        ][u.select]
    }
    /// Factor of chroma residuals from the luma around a block of 64 samples,
    /// H.266 8.7.5.3.
    fn luma_factor(&mut self, x: usize, y: usize) -> i32 {
        let size = 64.min(1 << self.s.ctb);
        let (x, y) = (x & !(size - 1), y & !(size - 1));
        if let Some((a, b, f)) = self.factor
            && (a, b) == (x, y)
        {
            return f;
        }
        let owner = self.side.owner[0][self.side.cell(x, y)];
        let (ux, uy) = match self.side.units.get(owner as usize) {
            Some(u) => (u.x as usize, u.y as usize),
            None => (x, y),
        };
        let p = &self.pic.planes[0];
        let (mut sum, mut n) = (0, 0);
        if self.open(ux as isize - 1, uy as isize, 0) {
            for i in 0..size {
                sum += p.data[(uy + i).min(p.h - 1) * p.stride + ux - 1] as u32
            }
            n += size as u32
        }
        if self.open(ux as isize, uy as isize - 1, 0) {
            for i in 0..size {
                sum += p.data[(uy - 1) * p.stride + (ux + i).min(p.w - 1)] as u32
            }
            n += size as u32
        }
        let level = if n > 0 {
            (sum + n / 2) >> n.ilog2()
        } else {
            1 << (self.s.depth - 1)
        };
        let f = self.curve.map_or(1 << 11, |c| c.chroma(level as i32));
        self.factor = Some((x, y, f));
        f
    }
    fn predict_luma(&mut self, u: &Cu, p: &Piece) {
        let [x, y, w, h] = p.area;
        let stripes = u.stripes != Stripes::None;
        let wide = w.max(4);
        if w < 4 && x % 4 != 0 {
            // Predicted together with the first narrow stripe.
            return;
        }
        let around = if stripes {
            (u.w + wide, u.h + h)
        } else {
            (2 * w, 2 * h)
        };
        let mut b = self.border(0, [x, y, wide, h], around, u.line);
        #[cfg(test)]
        if std::env::var("BEAR_VVC_TRACE").is_ok() && x == 104 && y == 0 {
            eprintln!("B {around:?} {:?} {:?}", &b.left, &b.top)
        }
        let plane = &mut self.pic.planes[0];
        let out = &mut plane.data[y * plane.stride + x..];
        let depth = self.s.depth;
        if let Some(m) = u.matrix {
            return matrix(&b, (w, h), m, depth, out, plane.stride);
        }
        let mode = if stripes {
            widen(u.mode, u.unit.w as usize, u.unit.h as usize)
        } else {
            widen(u.mode, w.ilog2() as usize, h.ilog2() as usize)
        };
        let shape = Shape {
            w: wide,
            h,
            mode,
            luma: true,
            part: stripes,
            delta: u.delta[0].is_some(),
            depth,
        };
        predict(&mut b, &shape, out, plane.stride)
    }
    fn predict_chroma(&mut self, u: &Cu, c: usize, area: [usize; 4]) {
        let [x, y, w, h] = area;
        if u.chroma >= LINEAR {
            return self.predict_linear(u.chroma - LINEAR, c, area);
        }
        let mut b = self.border(c, area, (2 * w, 2 * h), 0);
        let plane = &mut self.pic.planes[c];
        let out = &mut plane.data[y * plane.stride + x..];
        let depth = self.s.depth;
        if u.chroma_matrix
            && let Some(m) = u.matrix
        {
            return matrix(&b, (w, h), m, depth, out, plane.stride);
        }
        let shape = Shape {
            w,
            h,
            mode: widen(u.chroma, w.ilog2() as usize, h.ilog2() as usize),
            luma: false,
            part: false,
            delta: u.delta[1].is_some(),
            depth,
        };
        predict(&mut b, &shape, out, plane.stride)
    }
    /// Collect neighbouring samples and replace those that are missing.
    pub fn border(
        &self,
        c: usize,
        [x, y, _, _]: [usize; 4],
        (rw, rh): (usize, usize),
        line: usize,
    ) -> Border {
        let (dx, dy) = if c == 0 { (0, 0) } else { (self.dx, self.dy) };
        let tree = (c > 0) as usize;
        let (cw, ch) = (4 >> dx, 4 >> dy);
        let p = &self.pic.planes[c];
        // From the bottom of the left column to the corner and on to the right.
        let mut all = [0u16; 400];
        let mut missing = [(0usize, 0usize); 72];
        let mut gaps = 0;
        let corner = rh + line;
        let open = |x: usize, y: usize| self.open((x << dx) as isize, (y << dy) as isize, tree);
        let mut gap = |a: usize, b: usize| {
            if gaps > 0 && missing[gaps - 1].1 == a {
                missing[gaps - 1].1 = b
            } else {
                missing[gaps] = (a, b);
                gaps += 1
            }
        };
        let mut end = y + rh;
        while end > y {
            let start = ((end - 1) / ch * ch).max(y);
            let at = y + rh - end;
            if x > 0 && open(x - 1, start) {
                for (i, v) in all[at..at + end - start].iter_mut().enumerate() {
                    *v = p.data[(end - 1 - i) * p.stride + x - 1 - line]
                }
            } else {
                gap(at, at + end - start)
            }
            end = start
        }
        if x > 0 && y > 0 && open(x - 1, y - 1) {
            for i in 0..=line {
                all[rh + i] = p.data[(y - 1 - i) * p.stride + x - 1 - line];
                all[corner + i] = p.data[(y - 1 - line) * p.stride + x - 1 - line + i]
            }
        } else {
            gap(rh, corner + line + 1)
        }
        let first = corner + line + 1;
        let mut start = x;
        while start < x + rw {
            let end = (start / cw * cw + cw).min(x + rw);
            let at = first + start - x;
            if y > 0 && open(start, y - 1) {
                let row = (y - 1 - line) * p.stride;
                all[at..at + end - start].copy_from_slice(&p.data[row + start..row + end])
            } else {
                gap(at, at + end - start)
            }
            start = end
        }
        let total = first + rw;
        for (i, &(a, b)) in missing[..gaps].iter().enumerate() {
            let v = if a > 0 {
                all[a - 1]
            } else if b < total {
                all[b]
            } else {
                1 << (self.s.depth - 1)
            };
            debug_assert!(i == 0 || a > 0);
            all[a..b].fill(v)
        }
        let mut b = Border {
            line,
            ..Default::default()
        };
        for (d, s) in b.left.iter_mut().zip(all[..=corner].iter().rev()) {
            *d = *s
        }
        let n = total - corner;
        b.top[..n].copy_from_slice(&all[corner..total]);
        let (last, far) = (all[0], all[total - 1]);
        b.left[corner + 1..].fill(last);
        b.top[n..].fill(far);
        b
    }
    /// Chroma as a linear function of luma, H.266 8.4.5.2.14.
    fn predict_linear(&mut self, kind: i32, c: usize, [x, y, w, h]: [usize; 4]) {
        let (dx, dy) = (self.dx, self.dy);
        let (lx, ly) = (x << dx, y << dy);
        let left = self.open(lx as isize - 1, ly as isize, 1);
        let top = self.open(lx as isize, ly as isize - 1, 1);
        // How many samples follow past the corner of the block.
        let more = |n: usize, most: usize, at: &dyn Fn(usize) -> (usize, usize)| {
            let mut count = 0;
            while count < n.min(most) {
                let (x, y) = at(n + count);
                if !self.open(x as isize, y as isize, 1) {
                    break;
                }
                count += 1
            }
            count
        };
        let both = kind == 0;
        let above = match kind {
            _ if !top => 0,
            0 => w,
            2 => w + more(w, h, &|i| (lx + (i << dx), ly - 1)),
            _ => 0,
        };
        let beside = match kind {
            _ if !left => 0,
            0 => h,
            1 => h + more(h, w, &|i| (lx - 1, ly + (i << dy))),
            _ => 0,
        };
        let luma = &self.pic.planes[0];
        let at = |sx: isize, sy: isize| {
            // Samples that are missing repeat the first column or row.
            let sx = if left { sx } else { sx.max(0) };
            let sy = if top { sy } else { sy.max(0) };
            let (sx, sy) = (lx as isize + sx, ly as isize + sy);
            luma.data[sy as usize * luma.stride + sx as usize] as i32
        };
        let on_row = self.s.collocated[1];
        // Luma at the place of a chroma sample.
        let down = |i: isize, j: isize| {
            let (sx, sy) = (i << dx, j << dy);
            let row = |sy: isize| at(sx - 1, sy) + 2 * at(sx, sy) + at(sx + 1, sy);
            if dx == 0 && dy == 0 {
                at(sx, sy)
            } else if dy == 0 {
                (row(sy) + 2) >> 2
            } else if on_row {
                (at(sx, sy - 1) + row(sy) + 2 * at(sx, sy) + at(sx, sy + 1) + 4) >> 3
            } else {
                (row(sy) + row(sy + 1) + 4) >> 3
            }
        };
        let plane = &self.pic.planes[c];
        let mut pairs = [[0; 2]; 4];
        let mut n = 0;
        let one = !(top && left && both) as usize;
        let edge = ly & ((1 << self.s.ctb) - 1) == 0;
        for (count, across) in [(above, true), (beside, false)] {
            let (first, step) = (count >> (2 + one), (count >> (1 + one)).max(1));
            for i in 0..count.min((1 + one) << 1) {
                let i = first + i * step;
                pairs[n] = if across {
                    // One line of the tree block above is enough.
                    let v = if dx == 0 && dy == 0 {
                        at(i as isize, -1)
                    } else if dy == 0 || edge {
                        let sx = (i << dx) as isize;
                        (at(sx - 1, -1) + 2 * at(sx, -1) + at(sx + 1, -1) + 2) >> 2
                    } else {
                        down(i as isize, -1)
                    };
                    [v, plane.data[(y - 1) * plane.stride + x + i] as i32]
                } else {
                    [
                        down(-1, i as isize),
                        plane.data[(y + i) * plane.stride + x - 1] as i32,
                    ]
                };
                n += 1
            }
        }
        let [a, k, b] = if n == 0 {
            [0, 0, 1 << (self.s.depth - 1)]
        } else {
            fit(&pairs[..n])
        };
        let most = (1 << self.s.depth) - 1;
        let mut out = [0u16; 64 * 64];
        for (j, row) in out.chunks_exact_mut(w).take(h).enumerate() {
            for (i, v) in row.iter_mut().enumerate() {
                *v = (((down(i as isize, j as isize) * a) >> k) + b).clamp(0, most) as u16
            }
        }
        let plane = &mut self.pic.planes[c];
        for (row, d) in out
            .chunks_exact(w)
            .zip(plane.data[y * plane.stride + x..].chunks_mut(plane.stride))
            .take(h)
        {
            d[..w].copy_from_slice(row)
        }
    }
}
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
        (true, _) => 6 * log - 10 + c,
        (false, 6) if c == 0 => 27,
        (false, 6) => 23 + c,
        (false, _) if c == 0 => 6 * log - 7,
        (false, _) => 6 * log - 7 + c,
    }
}
#[allow(clippy::too_many_arguments)]
fn matrix_scale(
    l: &Scaling,
    id: usize,
    levels: &[i32],
    out: &mut transform::Block,
    (lw, lh): (usize, usize),
    n: (usize, usize),
    f: i32,
    shift: i32,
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
