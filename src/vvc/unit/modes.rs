//! Intra prediction direction and inter sub-block selection.
use super::*;
impl Worker<'_> {
    pub(super) fn luma_mode(&mut self, u: &mut Cu, near: [Option<Unit>; 2]) {
        let (w, h) = (u.w, u.h);
        if self.s.bdpcm && w.max(h) <= 1 << self.s.max_skip && self.c.bin(BDPCM) {
            let down = self.c.bin(BDPCM_DIR);
            u.delta[0] = Some(down);
            u.mode = if down { DOWN } else { ACROSS };
            return;
        }
        if self.s.mip {
            let context = if u.unit.w.abs_diff(u.unit.h) > 1 {
                3
            } else {
                near.iter().flatten().filter(|u| u.is(Unit::MATRIX)).count()
            };
            if self.c.bin(MIP + context) {
                let turned = self.c.bypass();
                let most = match (w, h) {
                    (4, 4) => 15,
                    (4, _) | (_, 4) | (8, 8) => 7,
                    _ => 5,
                };
                u.matrix = Some((self.c.truncated(most), turned));
                return;
            }
        }
        self.angular_mode(u);
    }
    fn prediction_line(&mut self, u: &mut Cu) {
        let (w, h) = (u.w, u.h);
        if self.s.mrl && u.y & ((1 << self.s.ctb) - 1) > 0 {
            u.line = self.c.unary(2, |i| MRL + i)
        }
        let most = 1 << self.s.max_t;
        if self.s.isp && u.line == 0 && w.max(h) <= most && w * h > 16 && !u.act && self.c.bin(ISP)
        {
            u.stripes = if self.c.bin(ISP_SPLIT) {
                Stripes::Columns
            } else {
                Stripes::Rows
            }
        }
    }
    fn angular_mode(&mut self, u: &mut Cu) {
        self.prediction_line(u);
        let known = u.line > 0 || self.c.bin(MPM);
        if known && u.line == 0 {
            let context = (u.stripes == Stripes::None) as usize;
            if !self.c.bin(NOT_PLANAR + context) {
                u.mode = PLANAR;
                return;
            }
        }
        let code = if known {
            self.c.count(4)
        } else {
            self.c.truncated(60)
        };
        let mut list = self.angular_neighbors(u);
        u.mode = if known {
            list[code]
        } else {
            list.sort_unstable();
            list.iter()
                .fold(code as i32 + 1, |m, &v| m + (m >= v) as i32)
        }
    }
    fn angular_neighbors(&self, u: &Cu) -> [i32; 5] {
        let (w, h) = (u.w, u.h);
        let (x, y) = (u.x as isize, u.y as isize);
        let mode = |v: Option<Unit>| match v {
            Some(v) if v.mode == INTRA && !v.is(Unit::MATRIX) => v.intra as i32,
            _ => PLANAR,
        };
        let a = mode(self.neighbour(x - 1, y + h as isize - 1, 0));
        let inside = u.y & ((1 << self.s.ctb) - 1) > 0;
        let b = mode(
            inside
                .then(|| self.neighbour(x + w as isize - 1, y - 1, 0))
                .flatten(),
        );
        probable(a, b)
    }
    /// Luma mode that chroma follows, from the middle of the unit.
    pub fn followed(&self, u: &Cu) -> i32 {
        if u.has_luma() {
            return if u.matrix.is_some() { PLANAR } else { u.mode };
        }
        let cell = self.side.cell(u.x + u.w / 2, u.y + u.h / 2);
        let v = self.side.unit(0, cell);
        match v.mode {
            COPY | PALETTE => DC,
            _ if v.is(Unit::MATRIX) => PLANAR,
            _ => v.intra as i32,
        }
    }
    pub(super) fn chroma_mode(&mut self, u: &mut Cu) {
        let full = self.s.format == 3 && u.tree == Tree::Single;
        let luma = self.followed(u);
        if u.act {
            u.chroma = luma;
            u.chroma_matrix = u.matrix.is_some();
            return;
        }
        let (w, h) = (u.w >> self.dx, u.h >> self.dy);
        if self.s.bdpcm && w.max(h) <= 1 << self.s.max_skip && self.c.bin(BDPCM_CHROMA) {
            let down = self.c.bin(BDPCM_CHROMA_DIR);
            u.delta[1] = Some(down);
            u.chroma = if down { DOWN } else { ACROSS };
            return;
        }
        if self.state.linear && self.c.bin(CCLM) {
            u.chroma = LINEAR + self.c.index(2, CCLM_MODE) as i32;
            return;
        }

        self.explicit_chroma(u, luma, full);
        if self.s.format == 2 {
            u.chroma = STRETCHED[u.chroma as usize] as i32
        }
    }
    fn explicit_chroma(&mut self, u: &mut Cu, luma: i32, full: bool) {
        if self.c.bin(CHROMA_MODE) {
            let mode = [PLANAR, DOWN, ACROSS, DC][self.c.raw(2) as usize];
            // A matrix leaves no mode that these could repeat.
            let same = luma == mode && !(full && u.matrix.is_some());
            u.chroma = if same { 66 } else { mode }
        } else {
            u.chroma = luma;
            if full && u.matrix.is_some() {
                u.chroma_matrix = true
            }
        }
    }
    /// An inter unit may have a residual in one half or quarter only.
    pub(super) fn half(&mut self, u: &mut Cu) {
        let whole = [u.h >= 8, u.w >= 8];
        let quarter = [u.h >= 16, u.w >= 16];
        if !whole[0] && !whole[1] {
            return;
        }
        if !self.c.bin(SBT + (u.w * u.h <= 256) as usize) {
            return;
        }
        let less = quarter.contains(&true) && self.c.bin(SBT_QUAD);
        let may = if less { quarter } else { whole };
        let across = if may[0] && may[1] {
            let context = match u.w.cmp(&u.h) {
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Less => 1,
                _ => 2,
            };
            self.c.bin(SBT_HORIZONTAL + context)
        } else {
            may[0]
        };
        u.half = Some(Half {
            vertical: !across,
            second: self.c.bin(SBT_POSITION),
            quarter: less,
        })
    }
}
