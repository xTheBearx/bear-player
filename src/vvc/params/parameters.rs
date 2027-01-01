//! Picture parameter set syntax and tile division.
use super::*;

impl Parameters {
    pub fn parse(r: &mut Bits) -> Option<Self> {
        let mut p = Self {
            id: r.get(6)?,
            sequence: r.get(4)?,
            mixed: r.flag()?,
            w: r.ue()?,
            h: r.ue()?,
            ..Self::default()
        };
        if p.w == 0 || p.h == 0 || p.w.max(p.h) > 16888 || p.w * p.h > 1 << 26 {
            return None;
        }
        if r.flag()? {
            p.window = Some([r.ue()?, r.ue()?, r.ue()?, r.ue()?])
        }
        if r.flag()? {
            p.scaling_window = Some([r.se()?, r.se()?, r.se()?, r.se()?])
        }
        p.output = r.flag()?;
        let whole = r.flag()?;
        p.read_subpicture_ids(r, whole)?;
        if !whole {
            p.divide(r)?
        }
        p.prediction(r)?;
        p.quantizers(r)?;
        p.filters(r, whole)?;
        Some(p)
    }
    fn read_subpicture_ids(&mut self, r: &mut Bits, whole: bool) -> Option<()> {
        if r.flag()? {
            let count = if whole { 1 } else { r.ue()?.checked_add(1)? };
            let bits = r.ue()?.checked_add(1)?;
            if count > 1000 || bits > 16 {
                return None;
            }
            for _ in 0..count {
                self.subpicture_ids.push(r.get(bits)?)
            }
        }
        Some(())
    }
    fn prediction(&mut self, r: &mut Bits) -> Option<()> {
        self.init = r.flag()?;
        self.refs = [r.ue()?.checked_add(1)?, r.ue()?.checked_add(1)?];
        if self.refs.iter().any(|&n| n > 15) {
            return None;
        }
        self.second_index = r.flag()?;
        self.weight = [r.flag()?, r.flag()?];
        if r.flag()? {
            self.wrap = Some(r.ue()?)
        }
        Some(())
    }
    fn quantizers(&mut self, r: &mut Bits) -> Option<()> {
        self.qp = r.se()?.checked_add(26)?;
        self.qp_delta = r.flag()?;
        self.chroma_offsets = r.flag()?;
        if self.chroma_offsets {
            self.offset[0] = r.se()?;
            self.offset[1] = r.se()?;
            let joint = r.flag()?;
            if joint {
                self.offset[2] = r.se()?
            }
            self.slice_offsets = r.flag()?;
            self.read_offsets(r, joint)?;
            if self
                .offsets
                .iter()
                .chain([&self.offset])
                .flatten()
                .any(|v| v.abs() > 12)
            {
                return None;
            }
        }
        Some(())
    }
    fn read_offsets(&mut self, r: &mut Bits, joint: bool) -> Option<()> {
        if r.flag()? {
            let count = r.ue()?.checked_add(1)?;
            if count > 6 {
                return None;
            }
            for _ in 0..count {
                let list = [r.se()?, r.se()?, if joint { r.se()? } else { 0 }];
                self.offsets.push(list)
            }
        }
        Some(())
    }
    fn filters(&mut self, r: &mut Bits, whole: bool) -> Option<()> {
        if r.flag()? {
            self.override_filter = r.flag()?;
            self.deblock.off = r.flag()?;
            self.filter_in_picture = !whole && self.override_filter && r.flag()?;
            if !self.deblock.off {
                self.deblock.offsets(r, self.chroma_offsets)?
            }
        }
        if !whole {
            self.lists_in_picture = r.flag()?;
            self.sao_in_picture = r.flag()?;
            self.alf_in_picture = r.flag()?;
            self.weights_in_picture =
                (self.weight[0] || self.weight[1]) && self.lists_in_picture && r.flag()?;
            self.qp_in_picture = r.flag()?
        }
        self.picture_extension = r.flag()?;
        self.slice_extension = r.flag()?;
        Some(())
    }
    fn divide(&mut self, r: &mut Bits) -> Option<()> {
        self.ctb = r.get(2)? + 5;
        if self.ctb > 7 {
            return None;
        }
        let (width, height) = (
            self.w.div_ceil(1 << self.ctb),
            self.h.div_ceil(1 << self.ctb),
        );
        let count = [r.ue()?.checked_add(1)?, r.ue()?.checked_add(1)?];
        if count[0] > width || count[1] > height {
            return None;
        }
        let t = Self::tile_sizes(r, count, width, height)?;
        let cols = spread(width, &t.cols)?.len();
        let rows = spread(height, &t.rows)?;
        self.partition_slices(r, t, cols, &rows)
    }
    fn partition_slices(
        &mut self,
        r: &mut Bits,
        mut t: Partition,
        cols: usize,
        rows: &[usize],
    ) -> Option<()> {
        if cols * rows.len() > 1 {
            self.across_tiles = r.flag()?;
            t.rectangles = r.flag()?
        }
        if t.rectangles {
            t.single = r.flag()?
        }
        let count = if t.rectangles && !t.single {
            t.read_slices(r, cols, rows)?
        } else {
            1
        };
        if !t.rectangles || t.single || count > 1 {
            self.across_slices = r.flag()?
        }
        self.partition = Some(t);
        Some(())
    }
    fn tile_sizes(
        r: &mut Bits,
        count: [usize; 2],
        width: usize,
        height: usize,
    ) -> Option<Partition> {
        let mut sizes = |n: usize, total: usize| {
            let mut left = total;
            let mut list = vec![];
            for _ in 0..n {
                let size = r.ue()?.checked_add(1)?;
                left = left.checked_sub(size)?;
                list.push(size)
            }
            Some(list)
        };
        let t = Partition {
            cols: sizes(count[0], width)?,
            rows: sizes(count[1], height)?,
            rectangles: true,
            ..Default::default()
        };
        Some(t)
    }
    /// Cropped picture in luma samples: left, top, width and height.
    pub fn crop(&self, s: &Sequence) -> Option<[usize; 4]> {
        let same = (self.w, self.h) == (s.w, s.h);
        let [a, b, c, d] = self.window.unwrap_or(if same { s.window } else { [0; 4] });
        let (dx, dy) = s.sub();
        let (left, top) = (a.checked_mul(1 << dx)?, c.checked_mul(1 << dy)?);
        let w = self
            .w
            .checked_sub(left)?
            .checked_sub(b.checked_mul(1 << dx)?)?;
        let h = self
            .h
            .checked_sub(top)?
            .checked_sub(d.checked_mul(1 << dy)?)?;
        (w > 0 && h > 0).then_some([left, top, w, h])
    }
    /// Scaling window in luma samples: left, top, width and height.
    pub fn frame(&self, s: &Sequence) -> Option<[i32; 4]> {
        let Some(list) = self.scaling_window else {
            return self.crop(s).map(|v| v.map(|n| n as i32));
        };
        if list.iter().any(|v| v.abs() > 1 << 15) {
            return None;
        }
        let (dx, dy) = s.sub();
        let [a, b, c, d] = list;
        let w = self.w as i32 - ((a + b) << dx);
        let h = self.h as i32 - ((c + d) << dy);
        (w > 0 && h > 0).then_some([a << dx, c << dy, w, h])
    }
}

impl Partition {
    fn read_slices(&mut self, r: &mut Bits, cols: usize, rows: &[usize]) -> Option<usize> {
        let count = r.ue()?.checked_add(1)?;
        if count > 1000 {
            return None;
        }
        let delta = count > 2 && r.flag()?;
        let (mut tile, mut i, mut tall) = (0, 0, 1);
        while i < count {
            let last = i + 1 == count;
            let mut s = Rectangle::read(r, (cols, rows.len()), tile, (last, delta, tall))?;
            if last {
                self.slices.push(s);
                break;
            }
            tall = s.h;
            let y = tile / cols;
            let parts = s.split_rows(r, rows[y])?;
            i += parts;
            let (w, h) = (s.w, s.h);
            self.slices.push(s);
            if i > count {
                return None;
            }
            if i < count {
                tile = slice_step(r, tile, (w, h), (cols, delta))?;
            }
        }
        Some(count)
    }
}

fn slice_step(
    r: &mut Bits,
    mut tile: usize,
    (w, h): (usize, usize),
    (cols, delta): (usize, bool),
) -> Option<usize> {
    if delta {
        tile = tile.checked_add_signed(r.se()? as isize)?
    } else {
        tile += w;
        if tile.is_multiple_of(cols) {
            tile += (h - 1) * cols
        }
    }
    Some(tile)
}
impl Rectangle {
    fn read(
        r: &mut Bits,
        (cols, rows): (usize, usize),
        tile: usize,
        (last, delta, tall): (bool, bool, usize),
    ) -> Option<Self> {
        let (x, y) = (tile % cols, tile / cols);
        if y >= rows {
            return None;
        }
        let (w, h) = if last {
            (cols - x, rows - y)
        } else {
            Self::read_size(r, (cols, rows), (x, y), (delta, tall))?
        };
        if x + w > cols || y + h > rows {
            return None;
        }
        Some(Self {
            tile,
            w,
            h,
            heights: vec![],
        })
    }
    fn read_size(
        r: &mut Bits,
        (cols, rows): (usize, usize),
        (x, y): (usize, usize),
        (delta, tall): (bool, usize),
    ) -> Option<(usize, usize)> {
        let (mut w, mut h) = (1, 1);
        if x + 1 != cols {
            w = r.ue()?.checked_add(1)?
        }
        if y + 1 != rows {
            h = if delta || x == 0 {
                r.ue()?.checked_add(1)?
            } else {
                tall
            }
        }
        Some((w, h))
    }
    fn split_rows(&mut self, r: &mut Bits, height: usize) -> Option<usize> {
        let mut parts = 1;
        if self.w == 1 && self.h == 1 && height > 1 {
            let n = r.ue()?;
            let mut left = height;
            for _ in 0..n.min(height + 1) {
                let size = r.ue()?.checked_add(1)?;
                left = left.checked_sub(size)?;
                self.heights.push(size)
            }
            if n > 0 {
                self.heights = spread(height, &self.heights)?;
                parts = self.heights.len()
            }
        }
        Some(parts)
    }
}
