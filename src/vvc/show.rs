// Finished pictures: gaps, output and a description, and the packets that
// containers store.
use super::*;
impl Current {
    fn conceal_unit(side: &mut Side, pic: &mut Canvas, area: [usize; 4], log: u16) {
        let [x, y, _, _] = area;
        let id = side.cell(x, y);
        side.units[id] = Unit {
            x: x as u16,
            y: y as u16,
            w: log as u8,
            h: log as u8,
            ..Default::default()
        };
        let cols = side.cols;
        for tree in 0..2 {
            Side::fill(&mut side.owner[tree], cols, area, id as u32);
            Side::fill(&mut side.blocks[tree], cols, area, log | log << 4)
        }
        Side::fill(&mut side.edges, cols, area, 0);
        Side::fill(&mut pic.motion, cols, area, Motion::INTRA);
    }
    fn conceal_samples(
        pic: &mut Canvas,
        s: &Sequence,
        near: Option<&Reference>,
        [x, y, w, h]: [usize; 4],
    ) {
        let (sx, sy) = s.sub();
        for (c, plane) in pic.planes.iter_mut().enumerate() {
            let (dx, dy) = if c == 0 { (0, 0) } else { (sx, sy) };
            for j in y >> dy..(y + h) >> dy {
                let start = j * plane.stride;
                let range = start + (x >> dx)..start + ((x + w) >> dx);
                match near {
                    Some(r) => {
                        plane.data[range.clone()].copy_from_slice(&r.pic.planes[c].data[range])
                    }
                    None => plane.data[range].fill(1 << (s.depth - 1)),
                }
            }
        }
    }
    fn missing_slice(pic: &mut Canvas, p: &Parameters) -> u16 {
        let index = pic.slices.len() as u16;
        pic.slices.push(SliceInfo {
            deblock: Deblock {
                off: true,
                ..p.deblock
            },
            kind: I,
            ..Default::default()
        });
        index
    }
    /// Fill tree blocks that no slice covered from the nearest picture.
    pub fn conceal(&mut self, side: &mut Side, refs: &[Reference]) {
        let pic = &mut self.pic;
        let poc = pic.poc;
        let near = refs
            .iter()
            .filter(|r| r.pic.fits(pic))
            .min_by_key(|r| r.pic.poc.abs_diff(poc));
        let index = Self::missing_slice(pic, &self.p);
        let log = self.s.ctb as u16;
        let size = 1usize << log;
        for k in 0..pic.slice.len() {
            if pic.slice[k] != Canvas::NONE {
                continue;
            }
            pic.slice[k] = index;
            side.sao[k] = Default::default();
            side.filters[k] = Default::default();
            let (x, y) = (k % pic.ctbs * size, k / pic.ctbs * size);
            let (w, h) = (size.min(self.p.w - x), size.min(self.p.h - y));
            let area = [x, y, w, h];
            Self::conceal_unit(side, pic, area, log);
            Self::conceal_samples(pic, &self.s, near, area);
        }
    }
    pub fn output(&self, m: &mut Media) -> Option<()> {
        use crate::color::Chroma;
        let depth = self.s.depth;
        let area @ [_, _, w, h] = self.p.crop(&self.s)?;
        let mut signal = self.s.signal.unwrap_or(m.signal);
        let chroma = match self.s.format {
            0 => Chroma::Mono,
            1 => Chroma::C420,
            2 => Chroma::C422,
            _ if signal.matrix == usize::MAX => Chroma::Rgb,
            _ => Chroma::C444,
        };
        if signal.matrix == usize::MAX {
            signal.matrix = 0
        }
        let mut bytes = crate::planar::packed(chroma, depth, (w, h));

        self.write_crop(area, &mut bytes)?;
        m.picture_sized(bytes.into(), (depth, chroma), signal, (w, h))
    }
    fn write_crop(&self, [x, y, w, h]: [usize; 4], bytes: &mut [u8]) -> Option<()> {
        let (dx, dy) = self.s.sub();
        let depth = self.s.depth;
        let mut tail = bytes;
        for (c, plane) in self.pic.planes.iter().enumerate() {
            let (dx, dy) = if c == 0 { (0, 0) } else { (dx, dy) };
            let offset = (y >> dy) * plane.stride + (x >> dx);
            let visible = crate::planar::Plane {
                data: plane.data.get(offset..)?,
                stride: plane.stride,
                w: w >> dx,
                h: h >> dy,
            };
            tail = visible.write(tail, depth)?;
        }
        if !tail.is_empty() {
            return None;
        }
        Some(())
    }
    fn inspect_block(&self, side: &Side, cols: usize, i: usize) -> crate::inspection::BlockInfo {
        let pic = &self.pic;
        let (x, y) = (i % cols * 16 + 8, i / cols * 16 + 8);
        let at = pic.cell(x.min(self.p.w - 1), y.min(self.p.h - 1));
        let m = pic.motion[at];
        let u = side.unit(0, at);
        crate::inspection::BlockInfo {
            qp: u.qp as i16,
            // Quarter samples, as in other formats.
            motion: std::array::from_fn(|k| {
                (m.refs[k] >= 0).then(|| [m.v[k].x >> 2, m.v[k].y >> 2])
            }),
            large: u.w.max(u.h) >= 6,
        }
    }
    /// Describe the picture for the frame inspector, by 16x16 blocks.
    pub fn info(&self, side: &Side) -> Arc<crate::inspection::FrameInfo> {
        let pic = &self.pic;
        let (cols, rows) = (self.p.w.div_ceil(16), self.p.h.div_ceil(16));
        let blocks = (0..cols * rows)
            .map(|i| self.inspect_block(side, cols, i))
            .collect();
        let kind = pic.slices.iter().map(|s| s.kind).min().unwrap_or(I);
        let crop = self.p.crop(&self.s).unwrap_or_default();
        Arc::new(crate::inspection::FrameInfo {
            kind: match kind {
                B => "B",
                1 => "P",
                _ if IDR.contains(&self.ty) => "IDR",
                _ => "I",
            },
            bytes: 0,
            depth: self.s.depth,
            cols,
            crop: [crop[0], crop[1]],
            blocks,
        })
    }
}
fn profile(r: &mut Bits) -> Option<()> {
    // Output layer set, sublayers, rate, format and depth.
    r.skip(9)?;
    let layers = r.get(3)?;
    r.skip(2 + 2 + 3 + 5)?;
    // Profile, level and constraints.
    r.skip(2)?;
    let bytes = r.get(6)?;
    r.skip(8 + 8 + 8 * bytes)?;
    if layers > 1 {
        let present = r.get(8)?;
        r.skip(8 * present.count_ones() as usize)?
    }
    let count = r.get(8)?;
    r.skip(32 * count)?;
    // Largest size and mean rate.
    r.skip(16 * 3)
}
/// Read a decoder configuration record of ISO/IEC 14496-15: the width of the
/// length before every unit and the parameter sets.
pub(crate) fn record(b: &[u8]) -> Option<(usize, Vec<&[u8]>)> {
    let mut r = Bits::new(b);
    if r.get(5)? != 31 {
        return None;
    }
    let size = r.get(2)? + 1;
    if r.flag()? {
        profile(&mut r)?
    }
    let mut sets = vec![];
    for _ in 0..r.get(8)? {
        r.skip(3)?;
        // Units for a whole stream come without a count.
        let count = match r.get(5)? {
            12 | 13 => 1,
            _ => r.get(16)?,
        };
        for _ in 0..count {
            let n = r.get(16)?;
            let start = r.pos / 8;
            sets.push(b.get(start..start + n)?);
            r.skip(8 * n)?
        }
    }
    Some((size, sets))
}
impl Decoder {
    /// Take a decoder configuration record. Gives the width of the length
    /// before every unit.
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        let (size, sets) = record(b)?;
        for set in sets {
            self.nal(m, set)?
        }
        Some(size)
    }
    /// Take only the parameter sets of an access unit.
    pub fn prepare(&mut self, m: &mut Media, mut b: &[u8], size: usize) {
        let mut take = |unit: &[u8]| {
            if unit.get(1).is_some_and(|v| (15..=18).contains(&(v >> 3))) {
                self.nal(m, unit);
            }
        };
        if size == 0 {
            return units(b).for_each(take);
        }
        while b.len() > size {
            let len = b[..size].iter().fold(0usize, |a, &v| 256 * a + v as usize);
            let Some(unit) = b.get(size..size + len) else {
                return;
            };
            take(unit);
            b = &b[size + len..]
        }
    }

    fn packet_units(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let mut result = Some(());
        if size == 0 {
            for unit in units(b) {
                result = result.and(self.nal(m, unit))
            }
        } else {
            while b.len() > size {
                let len = b[..size].iter().fold(0usize, |a, &v| 256 * a + v as usize);
                let Some(unit) = b.get(size..size + len) else {
                    // Decode what there is of a truncated unit.
                    if m.recovery {
                        self.nal(m, &b[size..]);
                    }
                    self.damaged = true;
                    result = result.filter(|_| m.recovery);
                    break;
                };
                result = result.and(self.nal(m, unit));
                b = &b[size + len..];
            }
        }
        result
    }
    /// Decode one access unit. `size` is the width of length prefixes, or
    /// zero for start codes. At most one picture is added to the frames.
    pub fn packet(&mut self, m: &mut Media, b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        self.hidden = false;
        let mut result = self.packet_units(m, b, size);
        result = self.finish(m).and(result);
        if m.recovery && m.frames.len() > before {
            result = Some(())
        }
        // A repeated picture in one packet: keep the first.
        m.frames.truncate(before + 1);
        result.filter(|_| m.frames.len() == before + 1 || self.hidden)
    }
}
