//! Sequence parameter set syntax and tool availability.
use super::*;

impl Sequence {
    /// Chroma subsampling as shifts. Pictures without chroma report zero.
    pub fn sub(&self) -> (usize, usize) {
        match self.format {
            1 => (1, 1),
            2 => (1, 0),
            _ => (0, 0),
        }
    }
    pub fn planes(&self) -> usize {
        if self.format == 0 { 1 } else { 3 }
    }
    pub fn low(&self) -> i32 {
        6 * (self.depth as i32 - 8)
    }
    pub fn parse(r: &mut Bits) -> Option<Self> {
        let mut s = Self {
            id: r.get(4)?,
            ..Self::default()
        };
        let video = r.get(4)?;
        let layers = r.get(3)? + 1;
        s.format = r.get(2)?;
        s.ctb = r.get(2)? + 5;
        let described = r.flag()?;
        if s.ctb > 7 || layers > 7 {
            return None;
        }
        if described {
            (s.profile, s.high, s.level) = profile(r, layers)?
        }
        s.dimensions(r)?;
        s.order(r)?;
        if described {
            let all = layers > 1 && r.flag()?;
            decoding_buffer(r, layers, all)?
        }
        s.read_tools(r, video)?;
        if described && r.flag()? {
            s.fps = timing(r, layers)?
        }
        s.extensions(r)?;
        Some(s)
    }
    fn read_tools(&mut self, r: &mut Bits, video: usize) -> Option<()> {
        self.splits(r)?;
        self.transforms(r)?;
        self.references(r, video)?;
        self.motion_tools(r)?;
        self.intra_tools(r)?;
        self.filter_tools(r)?;
        Some(())
    }
    fn dimensions(&mut self, r: &mut Bits) -> Option<()> {
        r.skip(1)?;
        self.resampling = r.flag()?;
        if self.resampling {
            r.skip(1)?
        }
        self.w = r.ue()?;
        self.h = r.ue()?;
        if self.w == 0 || self.h == 0 || self.w.max(self.h) > 16888 || self.w * self.h > 1 << 26 {
            return None;
        }
        if r.flag()? {
            self.window = [r.ue()?, r.ue()?, r.ue()?, r.ue()?]
        }
        self.has_subpictures = r.flag()?;
        self.subpictures(r)?;
        Some(())
    }
    fn order(&mut self, r: &mut Bits) -> Option<()> {
        self.depth = r.ue()?.checked_add(8)?;
        if self.depth > 12 {
            return None;
        }
        self.sync = r.flag()?;
        self.entries = r.flag()?;
        self.bits = r.get(4)? + 4;
        if self.bits > 16 {
            return None;
        }
        if r.flag()? {
            let n = r.ue()?.checked_add(1)?;
            if n > 32 - self.bits {
                return None;
            }
            self.cycle = Some(n)
        }
        let mut extra = || {
            let n = r.get(2)? * 8;
            Some(r.get(n)?.count_ones() as usize)
        };
        self.extra_picture = extra()?;
        self.extra_slice = extra()?;
        Some(())
    }
    fn splits(&mut self, r: &mut Bits) -> Option<()> {
        self.min = r.ue()?.checked_add(2)?;
        if self.min > self.ctb.min(6)
            || !self.w.is_multiple_of(1 << self.min.max(3))
            || !self.h.is_multiple_of(1 << self.min.max(3))
        {
            return None;
        }
        self.override_splits = r.flag()?;
        self.intra = Splits::parse(r, self)?;
        if self.format != 0 && r.flag()? {
            self.chroma = Some(Splits::parse(r, self)?)
        }
        self.inter = Splits::parse(r, self)?;
        Some(())
    }
    fn transforms(&mut self, r: &mut Bits) -> Option<()> {
        self.max_t = 5 + (self.ctb > 5 && r.flag()?) as usize;
        self.skip = r.flag()?;
        if self.skip {
            self.max_skip = r.ue()?.checked_add(2)?;
            self.bdpcm = r.flag()?;
            if self.max_skip > 5 {
                return None;
            }
        }
        self.mts = r.flag()?;
        if self.mts {
            self.mts_intra = r.flag()?;
            self.mts_inter = r.flag()?
        }
        self.lfnst = r.flag()?;
        if self.format != 0 {
            self.joint = r.flag()?;
            let same = r.flag()?;
            let count = if same { 1 } else { 2 + self.joint as usize };
            for i in 0..count {
                self.qp_tables[i] = qp_table(r, self.depth)?
            }
            for i in count..3 {
                self.qp_tables[i] = self.qp_tables[0].clone()
            }
        }
        Some(())
    }
    fn references(&mut self, r: &mut Bits, video: usize) -> Option<()> {
        self.sao = r.flag()?;
        self.alf = r.flag()?;
        self.ccalf = self.alf && self.format != 0 && r.flag()?;
        self.lmcs = r.flag()?;
        self.weight = [r.flag()?, r.flag()?];
        self.long = r.flag()?;
        self.layered = video > 0 && r.flag()?;
        self.idr_lists = r.flag()?;
        let same = r.flag()?;
        for i in 0..if same { 1 } else { 2 } {
            let count = r.ue()?;
            if count > 64 {
                return None;
            }
            for _ in 0..count {
                let list = List::parse(r, self, true)?;
                self.lists[i].push(list)
            }
        }
        if same {
            self.lists[1] = self.lists[0].clone()
        }
        Some(())
    }
    fn extensions(&mut self, r: &mut Bits) -> Option<()> {
        self.field = r.flag()?;
        // Damaged usability information does not prevent decoding.
        if r.flag()? {
            let size = r.ue()?.checked_add(1)?;
            align(r)?;
            let end = r.pos.checked_add(size.checked_mul(8)?)?;
            let mut part = r.clone();
            part.end = end.min(r.end);
            self.usability(&mut part);
            r.pos = end.min(r.end)
        }
        if r.flag().unwrap_or(false) {
            let range = r.flag()?;
            r.skip(7)?;
            if range {
                self.extended = r.flag()?;
                self.skip_rice = self.skip && r.flag()?;
                self.rice = r.flag()?;
                self.persistent = r.flag()?;
                self.reverse_last = r.flag()?;
            }
        }
        Some(())
    }
    fn subpictures(&mut self, r: &mut Bits) -> Option<()> {
        let (cols, rows) = (
            self.w.div_ceil(1 << self.ctb),
            self.h.div_ceil(1 << self.ctb),
        );
        let whole = Subpicture {
            area: [0, 0, cols, rows],
            alone: true,
            across: false,
        };
        self.independent = true;
        self.subpictures = vec![whole];
        if !self.has_subpictures {
            return Some(());
        }
        let count = r.ue()?.checked_add(1)?;
        if count > 1000 || count > cols * rows {
            return None;
        }
        if count > 1 {
            self.regions(r, whole, count)?;
        }
        self.region_ids(r, count)
    }
    fn region_ids(&mut self, r: &mut Bits, count: usize) -> Option<()> {
        self.subpicture_bits = r.ue()?.checked_add(1)?;
        if self.subpicture_bits > 16 {
            return None;
        }
        self.subpicture_ids = (0..count).collect();
        self.explicit_ids = r.flag()?;
        if self.explicit_ids && r.flag()? {
            for id in &mut self.subpicture_ids {
                *id = r.get(self.subpicture_bits)?
            }
        }
        Some(())
    }
    fn regions(&mut self, r: &mut Bits, whole: Subpicture, count: usize) -> Option<()> {
        let [_, _, cols, rows] = whole.area;
        self.independent = r.flag()?;
        let same = r.flag()?;
        self.subpictures.clear();
        for i in 0..count {
            let mut p = whole;
            if i == 0 || !same {
                p.area = Self::read_region(r, (cols, rows), (i, count))?
            } else {
                let [_, _, w, h] = self.subpictures[0].area;
                let per = cols / w;
                if per == 0 {
                    return None;
                }
                p.area = [i % per * w, i / per * h, w, h]
            }
            let [x, y, w, h] = p.area;
            if x + w > cols || y + h > rows {
                return None;
            }
            if !self.independent {
                p.alone = r.flag()?;
                p.across = r.flag()?
            }
            self.subpictures.push(p)
        }
        Some(())
    }
    fn read_region(
        r: &mut Bits,
        (cols, rows): (usize, usize),
        (i, count): (usize, usize),
    ) -> Option<[usize; 4]> {
        let [x, y] = [width(cols), width(rows)];
        let mut field = |on: bool, n: usize, other: usize| Some(if on { r.get(n)? } else { other });
        let (wide, tall) = (cols > 1, rows > 1);
        let left = field(i > 0 && wide, x, 0)?;
        let top = field(i > 0 && tall, y, 0)?;
        let last = i + 1 == count;
        let w = field(!last && wide, x, cols.checked_sub(left + 1)?)? + 1;
        let h = field(!last && tall, y, rows.checked_sub(top + 1)?)? + 1;
        Some([left, top, w, h])
    }
}
impl Sequence {
    fn motion_tools(&mut self, r: &mut Bits) -> Option<()> {
        self.wrap = r.flag()?;
        self.temporal = r.flag()?;
        self.sbtmvp = self.temporal && r.flag()?;
        self.amvr = r.flag()?;
        self.bdof = r.flag()?;
        self.bdof_control = self.bdof && r.flag()?;
        self.smvd = r.flag()?;
        self.dmvr = r.flag()?;
        self.dmvr_control = self.dmvr && r.flag()?;
        self.mmvd = r.flag()?;
        self.mmvd_whole = self.mmvd && r.flag()?;
        self.merge = 6usize.checked_sub(r.ue()?)?;
        if self.merge == 0 {
            return None;
        }
        self.sbt = r.flag()?;
        self.affine_tools(r)?;
        self.geometric_merge(r)?;
        self.parallel = r.ue()?.checked_add(2)?;
        if self.parallel > self.ctb {
            return None;
        }
        Some(())
    }
    fn affine_tools(&mut self, r: &mut Bits) -> Option<()> {
        self.affine = r.flag()?;
        if self.affine {
            self.subblock_merge = 5usize.checked_sub(r.ue()?)?;
            self.affine6 = r.flag()?;
            self.affine_amvr = self.amvr && r.flag()?;
            self.prof = r.flag()?;
            self.prof_control = self.prof && r.flag()?
        }
        Some(())
    }
    fn geometric_merge(&mut self, r: &mut Bits) -> Option<()> {
        self.bcw = r.flag()?;
        self.ciip = r.flag()?;
        if self.merge >= 2 {
            self.gpm = r.flag()?;
            if self.gpm {
                self.gpm_merge = if self.merge >= 3 {
                    self.merge.checked_sub(r.ue()?)?
                } else {
                    2
                };
                if self.gpm_merge < 2 {
                    return None;
                }
            }
        }
        Some(())
    }
    fn intra_tools(&mut self, r: &mut Bits) -> Option<()> {
        self.isp = r.flag()?;
        self.mrl = r.flag()?;
        self.mip = r.flag()?;
        self.cclm = self.format != 0 && r.flag()?;
        self.collocated = [true; 2];
        if self.format == 1 {
            self.collocated = [r.flag()?, r.flag()?]
        }
        self.palette = r.flag()?;
        self.act = self.format == 3 && self.max_t < 6 && r.flag()?;
        if self.skip || self.palette {
            self.min_skip_qp = 4 + 6 * r.ue()?.min(8) as i32
        }
        self.ibc = r.flag()?;
        if self.ibc {
            self.ibc_merge = 6usize.checked_sub(r.ue()?)?;
            if self.ibc_merge == 0 {
                return None;
            }
        }
        Some(())
    }
    fn filter_tools(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            let count = r.get(2)? + 1;
            let mut level = 0;
            self.ladf.push((0, r.se()?));
            for _ in 0..count {
                let offset = r.se()?;
                level += r.ue()?.min(1 << 16) as i32 + 1;
                self.ladf.push((level, offset))
            }
        }
        self.scaling = r.flag()?;
        self.scaling_lfnst = !(self.lfnst && self.scaling && r.flag()?);
        let disabled = self.act && self.scaling && r.flag()?;
        self.scaling_act = !disabled;
        self.scaling_colour = disabled && r.flag()?;
        self.dependent = r.flag()?;
        self.hide = r.flag()?;
        self.boundaries = r.flag()?;
        if self.boundaries && r.flag()? {
            self.boundary = Some([boundaries(r, self.w)?, boundaries(r, self.h)?])
        }
        Some(())
    }
    /// Rec. H.274 7.2.
    fn usability(&mut self, r: &mut Bits) -> Option<()> {
        let [progressive, interlaced] = [r.flag()?, r.flag()?];
        r.skip(2)?;
        if r.flag()? {
            r.skip(1)?;
            let kind = r.get(8)?;
            let mut own = (0, 0);
            if kind == 255 {
                own = (r.get(16)?, r.get(16)?)
            }
            self.shape = crate::shape::listed(kind, own)
        }
        if r.flag()? {
            r.skip(1)?
        }
        self.read_signal(r)?;
        if r.flag()? {
            for _ in 0..if progressive && !interlaced { 1 } else { 2 } {
                r.ue()?;
            }
        }
        Some(())
    }
    fn read_signal(&mut self, r: &mut Bits) -> Option<()> {
        if r.flag()? {
            let mut signal = crate::color::Signal {
                primaries: r.get(8)?,
                transfer: r.get(8)?,
                matrix: r.get(8)?,
                full: r.flag()?,
            };
            // Matrix zero means GBR planes, but only with full chroma.
            if signal.matrix == 0 && self.format == 3 {
                signal.matrix = usize::MAX
            }
            self.signal = Some(signal)
        }
        Some(())
    }
}
