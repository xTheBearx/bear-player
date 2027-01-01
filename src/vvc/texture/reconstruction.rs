//! Inverse quantization, transforms and reconstruction of each piece.
use super::*;
impl Worker<'_> {
    /// Predict and reconstruct a unit.
    pub fn rebuild(&mut self, u: &Cu) {
        let intra = u.unit.mode == INTRA;
        if !intra {
            self.predict_unit(u);
            self.cover(u)
        }
        for i in 0..self.pieces.len() {
            let p = self.pieces[i];
            if u.act {
                self.colours(u, &p)
            }
            if p.luma {
                self.rebuild_luma(u, &p, intra);
            }
            let Some(area) = p.chroma else {
                continue;
            };
            self.rebuild_chroma(u, &p, area);
        }
    }
    fn rebuild_luma(&mut self, u: &Cu, p: &Piece, intra: bool) {
        let cols = self.side.cols;
        if intra {
            self.predict_luma(u, p)
        }
        if p.coded[0] || u.act {
            if !u.act {
                self.residual(u, p, 0)
            }
            self.add(0, p.area)
        }
        if intra {
            Side::fill(&mut self.side.owner[0], cols, p.area, u.id)
        }
    }
    fn rebuild_chroma(&mut self, u: &Cu, p: &Piece, area: [usize; 4]) {
        let intra = u.unit.mode == INTRA;
        let colour = p.has_chroma_residual();
        if colour && !u.act {
            self.chroma_residuals(u, p)
        }
        let factor = self.chroma_factor(colour || u.act, area);
        for c in 1..3 {
            if intra {
                self.predict_chroma(u, c, area)
            }
            if p.coded[c] || p.joint || u.act {
                self.add_chroma(c, area, factor);
            }
        }
        if intra {
            self.mark_chroma(u, p);
        }
    }
    fn mark_chroma(&mut self, u: &Cu, p: &Piece) {
        let cols = self.side.cols;
        let area = if u.stripes == Stripes::None {
            p.area
        } else {
            u.area()
        };
        Side::fill(&mut self.side.owner[1], cols, area, u.id)
    }
    fn chroma_factor(&mut self, scale: bool, area: [usize; 4]) -> Option<i32> {
        let scale = scale && self.curve.is_some() && self.h.chroma_scale && self.sh.lmcs;
        (scale && area[2] * area[3] > 4)
            .then(|| self.luma_factor(area[0] << self.dx, area[1] << self.dy))
    }
    fn add_chroma(&mut self, c: usize, area: [usize; 4], factor: Option<i32>) {
        if let Some(f) = factor {
            let most = 1 << self.s.depth;
            for v in &mut self.work[c][..area[2] * area[3]] {
                let r = (*v).clamp(-most, most - 1);
                *v = r.signum() * ((r.abs() * f + (1 << 10)) >> 11)
            }
        }
        self.add(c, area)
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
            self.joint_residuals(p);
        }
    }
    fn joint_residuals(&mut self, p: &Piece) {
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
impl Worker<'_> {
    fn scaling_enabled(&self, secondary: usize, act: bool) -> bool {
        self.sh.scaling
            && (secondary == 0 || self.s.scaling_lfnst)
            && (self.s.scaling_act || self.s.scaling_colour != act)
    }
    /// Turn the levels of a block into its residual.
    fn residual(&mut self, u: &Cu, p: &Piece, c: usize) {
        let (w, h) = p.dimensions(c);
        let qp = self.residual_qp(u, p, c);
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
        if p.plain[c] {
            self.plain_residual(u, p, c, qp);
            return;
        }
        let secondary = self.dequantize(u, p, c, qp);
        self.undo_transforms(u, p, c, (mode, kinds, secondary));
    }
    fn plain_residual(&mut self, u: &Cu, p: &Piece, c: usize, qp: i32) {
        let (w, h) = p.dimensions(c);
        let low = self.s.low();
        let levels = &mut self.levels[p.start[c]..][..w * h];
        let out = &mut self.work[c];
        let qp = qp.clamp(self.s.min_skip_qp, 63 + low);
        if let Some(down) = u.delta[(c > 0) as usize] {
            accumulate(levels, w, down)
        }
        let f = (16 * SCALE[0][(qp % 6) as usize]) << (qp / 6);
        scale(levels, out, w, (w, h), f, 10);
    }
    fn dequantize(&mut self, u: &Cu, p: &Piece, c: usize, qp: i32) -> usize {
        let (w, h) = p.dimensions(c);
        let (lw, lh) = (w.ilog2() as usize, h.ilog2() as usize);
        let e = p.extent[c];
        let low = self.s.low();
        let secondary = if (c == 0) == u.has_luma() {
            u.secondary
        } else {
            0
        };
        let lists = self
            .scaling
            .filter(|_| self.scaling_enabled(secondary, u.act));
        let levels = &self.levels[p.start[c]..][..w * h];
        let out = &mut self.work[c];
        out[..w * h].fill(0);
        let oblong = (lw + lh) & 1;
        let shift =
            self.s.depth as i32 - 5 + (oblong + (lw + lh) / 2) as i32 + self.sh.dependent as i32;
        let qp = qp.clamp(0, 63 + low) + self.sh.dependent as i32;
        let f = SCALE[oblong][(qp % 6) as usize] << (qp / 6);
        let size = ((lw, lh), (e.w, e.h));
        if let Some(l) = lists {
            let id = matrix_id(u.unit.mode == INTRA, c, lw.max(lh));
            matrix_scale((l, id), (levels, out), size, (f, shift))
        } else {
            scale(levels, out, w, (e.w, e.h), 16 * f, shift)
        }
        secondary
    }
    fn undo_transforms(
        &mut self,
        u: &Cu,
        p: &Piece,
        c: usize,
        (mode, kinds, secondary): (i32, (Kind, Kind), usize),
    ) {
        let (w, h) = p.dimensions(c);
        let (lw, lh) = (w.ilog2() as usize, h.ilog2() as usize);
        let e = p.extent[c];
        let out = &mut self.work[c];
        let depth = self.s.depth as i32;
        let mut n = (e.w, e.h);
        if secondary > 0 {
            let (a, b) = if c == 0 && u.stripes != Stripes::None {
                (u.unit.w as usize, u.unit.h as usize)
            } else {
                (lw, lh)
            };
            transform::secondary(out, (lw, lh), (widen(mode, a, b), secondary - 1), 15);
            let side = if lw < 3 || lh < 3 { 4 } else { 8 };
            n = (side, side)
        }
        let most = |k: Kind| if k == Kind::Cosine { 32 } else { 16 };
        n = (n.0.min(most(kinds.0)), n.1.min(most(kinds.1)));
        let shift = if w > 1 && h > 1 { 20 } else { 21 } - depth;
        inverse(out, (lw, lh), n, kinds, shift, 15)
    }
    fn residual_qp(&self, u: &Cu, p: &Piece, c: usize) -> i32 {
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
        qp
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
        self.transform_pair(u, w, h, stripes)
    }
    fn transform_pair(&self, u: &Cu, w: usize, h: usize, stripes: bool) -> (Kind, Kind) {
        use Kind::*;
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
        if let Some((a, b, f)) = self.state.factor
            && (a, b) == (x, y)
        {
            return f;
        }
        let owner = self.side.owner[0][self.side.cell(x, y)];
        let (ux, uy) = match self.side.units.get(owner as usize) {
            Some(u) => (u.x as usize, u.y as usize),
            None => (x, y),
        };
        let level = self.nearby_level(ux, uy, size);
        let f = self.curve.map_or(1 << 11, |c| c.chroma(level as i32));
        self.state.factor = Some((x, y, f));
        f
    }
    fn nearby_level(&self, ux: usize, uy: usize, size: usize) -> u32 {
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
        if n > 0 {
            (sum + n / 2) >> n.ilog2()
        } else {
            1 << (self.s.depth - 1)
        }
    }
}
impl Piece {
    fn has_chroma_residual(&self) -> bool {
        self.coded[1] || self.coded[2]
    }
    fn dimensions(&self, c: usize) -> (usize, usize) {
        let [_, _, w, h] = if c == 0 {
            self.area
        } else {
            self.chroma.unwrap_or(self.area)
        };
        (w, h)
    }
}
