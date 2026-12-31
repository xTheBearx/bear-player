//! Operating points, sequence dimensions and colour configuration.
use super::*;

impl Sequence {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let b = &mut Bits::new(data);
        let mut s = Self {
            profile: b.get(3)?,
            still: b.flag()?,
            reduced: b.flag()?,
            screen: 2,
            integer_mv: 2,
            sx: 1,
            sy: 1,
            ..Self::default()
        };
        if s.profile > 2 {
            return None;
        }
        if s.reduced {
            b.get(5)?;
            s.points.push((0, false));
        } else {
            s.timing(b)?;
            s.operating_points(b)?;
        }
        s.size_bits = [b.get(4)? + 1, b.get(4)? + 1];
        s.width = b.get(s.size_bits[0])? + 1;
        s.height = b.get(s.size_bits[1])? + 1;
        if !s.reduced && b.flag()? {
            let diff = b.get(4)? + 2;
            s.ids = Some([diff, diff + b.get(3)? + 1]);
        }
        s.sb128 = b.flag()?;
        s.filter_intra = b.flag()?;
        s.intra_edge = b.flag()?;
        if !s.reduced {
            s.interintra = b.flag()?;
            s.masked = b.flag()?;
            s.warped = b.flag()?;
            s.dual_filter = b.flag()?;
            let hints = b.flag()?;
            if hints {
                s.jnt_comp = b.flag()?;
                s.ref_mvs = b.flag()?;
            }
            if !b.flag()? {
                s.screen = b.get(1)?;
            }
            if s.screen > 0 && !b.flag()? {
                s.integer_mv = b.get(1)?;
            }
            if hints {
                s.order_bits = b.get(3)? + 1;
            }
        }
        s.superres = b.flag()?;
        s.cdef = b.flag()?;
        s.restoration = b.flag()?;
        s.colour_config(b)?;
        s.grain = b.flag()?;
        Some(s)
    }
    fn timing(&mut self, b: &mut Bits) -> Option<()> {
        if b.flag()? {
            b.get(32)?;
            b.get(32)?;
            self.equal_interval = b.flag()?;
            if self.equal_interval {
                let mut n = 0;
                while !b.flag()? {
                    n += 1;
                }
                if n < 32 {
                    b.get(n)?;
                }
            }
            if b.flag()? {
                let delay = b.get(5)? + 1;
                b.get(32)?;
                self.model = Some([delay, b.get(5)? + 1, b.get(5)? + 1]);
            }
        }
        Some(())
    }
    fn operating_points(&mut self, b: &mut Bits) -> Option<()> {
        let delay = b.flag()?;
        for _ in 0..=b.get(5)? {
            let layers = b.get(12)?;
            if b.get(5)? > 7 {
                b.get(1)?;
            }
            let mut model = false;
            if let Some([n, ..]) = self.model {
                model = b.flag()?;
                if model {
                    b.get(n)?;
                    b.get(n)?;
                    b.get(1)?;
                }
            }
            if delay && b.flag()? {
                b.get(4)?;
            }
            self.points.push((layers, model));
        }
        Some(())
    }
    fn colour_config(&mut self, b: &mut Bits) -> Option<()> {
        let high = b.flag()?;
        self.depth = if self.profile == 2 && high && b.flag()? {
            12
        } else {
            8 + 2 * high as usize
        };
        self.mono = self.profile != 1 && b.flag()?;
        if b.flag()? {
            self.color = Some([b.get(8)? as u8, b.get(8)? as u8, b.get(8)? as u8]);
        }
        if self.mono {
            self.full = b.flag()?;
        } else {
            if self.color == Some([1, 13, 0]) {
                self.full = true;
                (self.sx, self.sy) = (0, 0);
            } else {
                self.full = b.flag()?;
                (self.sx, self.sy) = match (self.profile, self.depth) {
                    (0, _) => (1, 1),
                    (1, _) => (0, 0),
                    (_, 12) => {
                        let x = b.get(1)?;
                        (x, if x == 1 { b.get(1)? } else { 0 })
                    }
                    _ => (1, 0),
                };
                if self.sx + self.sy == 2 {
                    b.get(2)?;
                }
            }
            self.separate_uv = b.flag()?;
        }
        Some(())
    }
    /// Signed distance between two order hints.
    pub fn distance(&self, a: usize, b: usize) -> i32 {
        if self.order_bits == 0 {
            return 0;
        }
        let m = 1 << (self.order_bits - 1);
        let d = a as i32 - b as i32;
        (d & (m - 1)) - (d & m)
    }
    pub fn planes(&self) -> usize {
        if self.mono { 1 } else { 3 }
    }
    /// Whether frames of the two sequences can predict each other.
    pub fn same_format(&self, o: &Self) -> bool {
        (self.depth, self.mono, self.sx, self.sy) == (o.depth, o.mono, o.sx, o.sy)
    }
}
