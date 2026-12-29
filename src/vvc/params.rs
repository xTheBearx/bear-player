// Sequence and picture parameter sets, H.266 7.3.2.4 and 7.3.2.5.
use super::*;
/// Smallest quadtree leaf, deepest multi-type tree and largest blocks for
/// binary and ternary splits, as powers of two.
#[derive(Default, Clone, Copy, Debug)]
pub struct Splits {
    pub min_qt: usize,
    pub depth: usize,
    pub max_bt: usize,
    pub max_tt: usize,
}
impl Splits {
    pub fn parse(r: &mut Bits, s: &Sequence) -> Option<Self> {
        let min_qt = s.min.checked_add(r.ue()?)?;
        let depth = r.ue()?;
        let mut v = Self {
            min_qt,
            depth,
            max_bt: min_qt,
            max_tt: min_qt,
        };
        if depth != 0 {
            v.max_bt = min_qt.checked_add(r.ue()?)?;
            v.max_tt = min_qt.checked_add(r.ue()?)?;
        }
        (min_qt <= s.ctb.min(6)
            && depth <= 2 * (s.ctb - s.min)
            && v.max_bt <= s.ctb
            && v.max_tt <= s.ctb.min(6))
        .then_some(v)
    }
}
/// A rectangle of tree blocks: left, top, width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Subpicture {
    pub area: [usize; 4],
    /// References are padded at its edges as at those of a picture.
    pub alone: bool,
    pub across: bool,
}
/// One entry of a reference picture list structure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    /// Distance from the previous short-term entry.
    Short(i32),
    /// Low bits of the count, unless the header has them.
    Long(Option<i32>),
    Layer,
}
#[derive(Default, Clone)]
pub struct Sequence {
    pub id: usize,
    pub profile: usize,
    pub level: usize,
    pub high: bool,
    pub format: usize,
    pub ctb: usize,
    pub min: usize,
    pub resampling: bool,
    pub w: usize,
    pub h: usize,
    /// Cropping in chroma units: left, right, top and bottom.
    pub window: [usize; 4],
    pub subpictures: Vec<Subpicture>,
    pub independent: bool,
    pub has_subpictures: bool,
    pub subpicture_bits: usize,
    pub explicit_ids: bool,
    pub subpicture_ids: Vec<usize>,
    pub depth: usize,
    pub sync: bool,
    pub entries: bool,
    pub bits: usize,
    /// Length of the most significant part of picture counts, if sent.
    pub cycle: Option<usize>,
    pub extra_picture: usize,
    pub extra_slice: usize,
    pub override_splits: bool,
    pub intra: Splits,
    pub chroma: Option<Splits>,
    pub inter: Splits,
    pub max_t: usize,
    pub skip: bool,
    pub max_skip: usize,
    pub bdpcm: bool,
    pub mts: bool,
    pub mts_intra: bool,
    pub mts_inter: bool,
    pub lfnst: bool,
    pub joint: bool,
    /// Chroma quantiser for luma quantisers from -48 on.
    pub qp_tables: [Vec<i8>; 3],
    pub sao: bool,
    pub alf: bool,
    pub ccalf: bool,
    pub lmcs: bool,
    pub weight: [bool; 2],
    pub long: bool,
    pub layered: bool,
    pub idr_lists: bool,
    pub lists: [Vec<List>; 2],
    pub wrap: bool,
    pub temporal: bool,
    pub sbtmvp: bool,
    pub amvr: bool,
    pub bdof: bool,
    pub bdof_control: bool,
    pub smvd: bool,
    pub dmvr: bool,
    pub dmvr_control: bool,
    pub mmvd: bool,
    pub mmvd_whole: bool,
    pub merge: usize,
    pub sbt: bool,
    pub affine: bool,
    pub subblock_merge: usize,
    pub affine6: bool,
    pub affine_amvr: bool,
    pub prof: bool,
    pub prof_control: bool,
    pub bcw: bool,
    pub ciip: bool,
    pub gpm: bool,
    pub gpm_merge: usize,
    pub parallel: usize,
    pub isp: bool,
    pub mrl: bool,
    pub mip: bool,
    pub cclm: bool,
    /// Chroma samples lie on luma samples across and down.
    pub collocated: [bool; 2],
    pub palette: bool,
    pub act: bool,
    pub min_skip_qp: i32,
    pub ibc: bool,
    pub ibc_merge: usize,
    /// Offsets by luma level: smallest level and offset.
    pub ladf: Vec<(i32, i32)>,
    pub scaling: bool,
    pub scaling_lfnst: bool,
    pub scaling_act: bool,
    pub scaling_colour: bool,
    pub dependent: bool,
    pub hide: bool,
    pub boundaries: bool,
    /// Virtual boundaries across and down, in luma samples.
    pub boundary: Option<[Vec<usize>; 2]>,
    pub field: bool,
    pub fps: Option<f64>,
    pub signal: Option<crate::color::Signal>,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub extended: bool,
    pub skip_rice: bool,
    pub rice: bool,
    pub persistent: bool,
    pub reverse_last: bool,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub struct List {
    pub entries: Vec<Entry>,
    /// Low bits of long-term counts follow in the header.
    pub header: bool,
}
impl List {
    pub fn parse(r: &mut Bits, s: &Sequence, sps: bool) -> Option<Self> {
        let count = r.ue()?;
        if count > 29 {
            return None;
        }
        let mut l = Self {
            entries: Vec::with_capacity(count),
            header: s.long,
        };
        if s.long && sps && count > 0 {
            l.header = r.flag()?
        }
        for i in 0..count {
            let entry = if s.layered && r.flag()? {
                r.ue()?;
                Entry::Layer
            } else if !s.long || r.flag()? {
                let size = r.ue()?;
                if size >= 1 << 15 {
                    return None;
                }
                let size = size as i32 + i32::from(!(i != 0 && (s.weight[0] || s.weight[1])));
                Entry::Short(if size > 0 && r.flag()? { -size } else { size })
            } else if l.header {
                Entry::Long(None)
            } else {
                Entry::Long(Some(r.get(s.bits)? as i32))
            };
            l.entries.push(entry)
        }
        Some(l)
    }
}
/// Bits needed for `n` values.
pub fn width(n: usize) -> usize {
    n.next_power_of_two().trailing_zeros() as usize
}
fn align(r: &mut Bits) -> Option<()> {
    r.skip(r.pos.wrapping_neg() % 8)
}
/// Profile, tier and level of a sequence, H.266 7.3.3.1.
fn profile(r: &mut Bits, layers: usize) -> Option<(usize, bool, usize)> {
    let profile = r.get(7)?;
    let high = r.flag()?;
    let level = r.get(8)?;
    r.skip(2)?;
    if r.flag()? {
        r.skip(71)?;
        let more = r.get(8)?;
        r.skip(more)?
    }
    align(r)?;
    let mut count = 0;
    for _ in 1..layers {
        count += r.get(1)?
    }
    align(r)?;
    r.skip(8 * count)?;
    let count = r.get(8)?;
    r.skip(32 * count)?;
    Some((profile, high, level))
}
fn decoding_buffer(r: &mut Bits, layers: usize, all: bool) -> Option<()> {
    for _ in if all { 0 } else { layers - 1 }..layers {
        r.ue()?;
        r.ue()?;
        r.ue()?;
    }
    Some(())
}
/// Picture rate from timing parameters. The rest is only skipped.
fn timing(r: &mut Bits, layers: usize) -> Option<Option<f64>> {
    let units = r.get(32)?;
    let scale = r.get(32)?;
    let [nal, vcl] = [r.flag()?, r.flag()?];
    let (mut sub, mut count) = (false, 1);
    if nal || vcl {
        r.skip(1)?;
        sub = r.flag()?;
        if sub {
            r.skip(8)?
        }
        r.skip(8)?;
        if sub {
            r.skip(4)?
        }
        count = r.ue()?.checked_add(1)?;
        if count > 32 {
            return None;
        }
    }
    let first = if layers > 1 && r.flag()? {
        0
    } else {
        layers - 1
    };
    let mut step = 1;
    for _ in first..layers {
        let fixed = r.flag()? || r.flag()?;
        if fixed {
            step = r.ue()?.checked_add(1)?
        } else if (nal || vcl) && count == 1 {
            r.skip(1)?
        }
        for _ in 0..(nal as usize + vcl as usize) * count {
            for _ in 0..if sub { 4 } else { 2 } {
                r.ue()?;
            }
            r.skip(1)?
        }
    }
    let fps = scale as f64 / (units as f64 * step as f64);
    Some((0.001..=1000.).contains(&fps).then_some(fps))
}
/// One chroma quantiser mapping table, H.266 (57).
fn qp_table(r: &mut Bits, depth: usize) -> Option<Vec<i8>> {
    let low = -6 * (depth as i32 - 8);
    let start = r.se()?.checked_add(26)?;
    let count = r.ue()?.checked_add(1)?;
    if !(low..=63).contains(&start) || count > 112 {
        return None;
    }
    let mut points = vec![(start, start)];
    let (mut from, mut to) = (start, start);
    for _ in 0..count {
        let step = r.ue()?;
        let diff = r.ue()?;
        if step > 127 || diff > 255 {
            return None;
        }
        from += step as i32 + 1;
        to += (step ^ diff) as i32;
        points.push((from, to))
    }
    if from > 63 || !(low..=63).contains(&to) {
        return None;
    }
    let mut table = vec![0; 112];
    let at = |k: i32| (k + 48) as usize;
    let mut set = |k: i32, v: i32| table[at(k)] = v as i8;
    let mut v = start;
    set(start, v);
    for k in (-48..start).rev() {
        v = (v - 1).clamp(low, 63);
        set(k, v)
    }
    for pair in points.windows(2) {
        let [(a, x), (b, y)] = [pair[0], pair[1]];
        for k in a + 1..=b {
            set(k, x + ((y - x) * (k - a) + ((b - a) >> 1)) / (b - a))
        }
    }
    v = to;
    for k in from + 1..64 {
        v = (v + 1).clamp(low, 63);
        set(k, v)
    }
    Some(table)
}
/// Positions of virtual boundaries of one direction.
pub fn boundaries(r: &mut Bits, size: usize) -> Option<Vec<usize>> {
    let count = r.ue()?;
    if count > 3 {
        return None;
    }
    let mut list = vec![];
    for _ in 0..count {
        let at = r.ue()?.checked_add(1)?.checked_mul(8)?;
        if at >= size.next_multiple_of(8) || list.last().is_some_and(|&v| at <= v) {
            return None;
        }
        list.push(at)
    }
    Some(list)
}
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
        r.skip(1)?;
        s.resampling = r.flag()?;
        if s.resampling {
            r.skip(1)?
        }
        s.w = r.ue()?;
        s.h = r.ue()?;
        if s.w == 0 || s.h == 0 || s.w.max(s.h) > 16888 || s.w * s.h > 1 << 26 {
            return None;
        }
        if r.flag()? {
            s.window = [r.ue()?, r.ue()?, r.ue()?, r.ue()?]
        }
        s.has_subpictures = r.flag()?;
        s.subpictures(r)?;
        s.depth = r.ue()?.checked_add(8)?;
        if s.depth > 12 {
            return None;
        }
        s.sync = r.flag()?;
        s.entries = r.flag()?;
        s.bits = r.get(4)? + 4;
        if s.bits > 16 {
            return None;
        }
        if r.flag()? {
            let n = r.ue()?.checked_add(1)?;
            if n > 32 - s.bits {
                return None;
            }
            s.cycle = Some(n)
        }
        let mut extra = || {
            let n = r.get(2)? * 8;
            Some(r.get(n)?.count_ones() as usize)
        };
        s.extra_picture = extra()?;
        s.extra_slice = extra()?;
        if described {
            let all = layers > 1 && r.flag()?;
            decoding_buffer(r, layers, all)?
        }
        s.min = r.ue()?.checked_add(2)?;
        if s.min > s.ctb.min(6)
            || !s.w.is_multiple_of(1 << s.min.max(3))
            || !s.h.is_multiple_of(1 << s.min.max(3))
        {
            return None;
        }
        s.override_splits = r.flag()?;
        s.intra = Splits::parse(r, &s)?;
        if s.format != 0 && r.flag()? {
            s.chroma = Some(Splits::parse(r, &s)?)
        }
        s.inter = Splits::parse(r, &s)?;
        s.max_t = 5 + (s.ctb > 5 && r.flag()?) as usize;
        s.skip = r.flag()?;
        if s.skip {
            s.max_skip = r.ue()?.checked_add(2)?;
            s.bdpcm = r.flag()?;
            if s.max_skip > 5 {
                return None;
            }
        }
        s.mts = r.flag()?;
        if s.mts {
            s.mts_intra = r.flag()?;
            s.mts_inter = r.flag()?
        }
        s.lfnst = r.flag()?;
        if s.format != 0 {
            s.joint = r.flag()?;
            let same = r.flag()?;
            let count = if same { 1 } else { 2 + s.joint as usize };
            for i in 0..count {
                s.qp_tables[i] = qp_table(r, s.depth)?
            }
            for i in count..3 {
                s.qp_tables[i] = s.qp_tables[0].clone()
            }
        }
        s.sao = r.flag()?;
        s.alf = r.flag()?;
        s.ccalf = s.alf && s.format != 0 && r.flag()?;
        s.lmcs = r.flag()?;
        s.weight = [r.flag()?, r.flag()?];
        s.long = r.flag()?;
        s.layered = video > 0 && r.flag()?;
        s.idr_lists = r.flag()?;
        let same = r.flag()?;
        for i in 0..if same { 1 } else { 2 } {
            let count = r.ue()?;
            if count > 64 {
                return None;
            }
            for _ in 0..count {
                let list = List::parse(r, &s, true)?;
                s.lists[i].push(list)
            }
        }
        if same {
            s.lists[1] = s.lists[0].clone()
        }
        s.tools(r)?;
        if described && r.flag()? {
            s.fps = timing(r, layers)?
        }
        s.field = r.flag()?;
        // Damaged usability information does not prevent decoding.
        if r.flag()? {
            let size = r.ue()?.checked_add(1)?;
            align(r)?;
            let end = r.pos.checked_add(size.checked_mul(8)?)?;
            let mut part = r.clone();
            part.end = end.min(r.end);
            s.usability(&mut part);
            r.pos = end.min(r.end)
        }
        if r.flag().unwrap_or(false) {
            let range = r.flag()?;
            r.skip(7)?;
            if range {
                s.extended = r.flag()?;
                s.skip_rice = s.skip && r.flag()?;
                s.rice = r.flag()?;
                s.persistent = r.flag()?;
                s.reverse_last = r.flag()?;
            }
        }
        Some(s)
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
            self.independent = r.flag()?;
            let same = r.flag()?;
            self.subpictures.clear();
            for i in 0..count {
                let mut p = whole;
                if i == 0 || !same {
                    let [x, y] = [width(cols), width(rows)];
                    let mut field =
                        |on: bool, n: usize, other: usize| Some(if on { r.get(n)? } else { other });
                    let (wide, tall) = (cols > 1, rows > 1);
                    let left = field(i > 0 && wide, x, 0)?;
                    let top = field(i > 0 && tall, y, 0)?;
                    let last = i + 1 == count;
                    let w = field(!last && wide, x, cols.checked_sub(left + 1)?)? + 1;
                    let h = field(!last && tall, y, rows.checked_sub(top + 1)?)? + 1;
                    p.area = [left, top, w, h]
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
        }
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
    /// From reference wraparound to virtual boundaries.
    fn tools(&mut self, r: &mut Bits) -> Option<()> {
        let s = self;
        s.wrap = r.flag()?;
        s.temporal = r.flag()?;
        s.sbtmvp = s.temporal && r.flag()?;
        s.amvr = r.flag()?;
        s.bdof = r.flag()?;
        s.bdof_control = s.bdof && r.flag()?;
        s.smvd = r.flag()?;
        s.dmvr = r.flag()?;
        s.dmvr_control = s.dmvr && r.flag()?;
        s.mmvd = r.flag()?;
        s.mmvd_whole = s.mmvd && r.flag()?;
        s.merge = 6usize.checked_sub(r.ue()?)?;
        if s.merge == 0 {
            return None;
        }
        s.sbt = r.flag()?;
        s.affine = r.flag()?;
        if s.affine {
            s.subblock_merge = 5usize.checked_sub(r.ue()?)?;
            s.affine6 = r.flag()?;
            s.affine_amvr = s.amvr && r.flag()?;
            s.prof = r.flag()?;
            s.prof_control = s.prof && r.flag()?
        }
        s.bcw = r.flag()?;
        s.ciip = r.flag()?;
        if s.merge >= 2 {
            s.gpm = r.flag()?;
            if s.gpm {
                s.gpm_merge = if s.merge >= 3 {
                    s.merge.checked_sub(r.ue()?)?
                } else {
                    2
                };
                if s.gpm_merge < 2 {
                    return None;
                }
            }
        }
        s.parallel = r.ue()?.checked_add(2)?;
        if s.parallel > s.ctb {
            return None;
        }
        s.isp = r.flag()?;
        s.mrl = r.flag()?;
        s.mip = r.flag()?;
        s.cclm = s.format != 0 && r.flag()?;
        s.collocated = [true; 2];
        if s.format == 1 {
            s.collocated = [r.flag()?, r.flag()?]
        }
        s.palette = r.flag()?;
        s.act = s.format == 3 && s.max_t < 6 && r.flag()?;
        if s.skip || s.palette {
            s.min_skip_qp = 4 + 6 * r.ue()?.min(8) as i32
        }
        s.ibc = r.flag()?;
        if s.ibc {
            s.ibc_merge = 6usize.checked_sub(r.ue()?)?;
            if s.ibc_merge == 0 {
                return None;
            }
        }
        if r.flag()? {
            let count = r.get(2)? + 1;
            let mut level = 0;
            s.ladf.push((0, r.se()?));
            for _ in 0..count {
                let offset = r.se()?;
                level += r.ue()?.min(1 << 16) as i32 + 1;
                s.ladf.push((level, offset))
            }
        }
        s.scaling = r.flag()?;
        s.scaling_lfnst = !(s.lfnst && s.scaling && r.flag()?);
        let disabled = s.act && s.scaling && r.flag()?;
        s.scaling_act = !disabled;
        s.scaling_colour = disabled && r.flag()?;
        s.dependent = r.flag()?;
        s.hide = r.flag()?;
        s.boundaries = r.flag()?;
        if s.boundaries && r.flag()? {
            s.boundary = Some([boundaries(r, s.w)?, boundaries(r, s.h)?])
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
        if r.flag()? {
            for _ in 0..if progressive && !interlaced { 1 } else { 2 } {
                r.ue()?;
            }
        }
        Some(())
    }
}
/// Offsets of the deblocking thresholds of each component, already doubled.
#[derive(Default, Clone, Copy, Debug)]
pub struct Deblock {
    pub off: bool,
    pub beta: [i32; 3],
    pub tc: [i32; 3],
}
impl Deblock {
    /// Offsets as pairs of beta and tC. Chroma may follow luma.
    pub fn offsets(&mut self, r: &mut Bits, chroma: bool) -> Option<()> {
        for i in 0..if chroma { 3 } else { 1 } {
            let [beta, tc] = [r.se()?, r.se()?];
            if beta.abs() > 12 || tc.abs() > 12 {
                return None;
            }
            self.beta[i] = 2 * beta;
            self.tc[i] = 2 * tc
        }
        if !chroma {
            self.beta = [self.beta[0]; 3];
            self.tc = [self.tc[0]; 3]
        }
        Some(())
    }
}
/// What the picture parameter set tells about tiles and slices.
#[derive(Default, Clone, Debug)]
pub struct Partition {
    /// Explicit sizes of columns and rows. The last one repeats.
    pub cols: Vec<usize>,
    pub rows: Vec<usize>,
    pub rectangles: bool,
    pub single: bool,
    /// Top left tile, size in tiles and explicit heights in tree blocks.
    pub slices: Vec<Rectangle>,
}
#[derive(Default, Clone, Debug)]
pub struct Rectangle {
    pub tile: usize,
    pub w: usize,
    pub h: usize,
    pub heights: Vec<usize>,
}
#[derive(Default, Clone)]
pub struct Parameters {
    pub id: usize,
    pub sequence: usize,
    pub mixed: bool,
    pub w: usize,
    pub h: usize,
    pub window: Option<[usize; 4]>,
    /// Scaling window offsets in chroma units.
    pub scaling_window: Option<[i32; 4]>,
    pub output: bool,
    pub subpicture_ids: Vec<usize>,
    pub ctb: usize,
    pub partition: Option<Partition>,
    pub across_tiles: bool,
    pub across_slices: bool,
    pub init: bool,
    pub refs: [usize; 2],
    pub second_index: bool,
    pub weight: [bool; 2],
    /// Distance of the wraparound short of the picture width.
    pub wrap: Option<usize>,
    pub qp: i32,
    pub qp_delta: bool,
    pub chroma_offsets: bool,
    /// Offsets for Cb, Cr and joint residuals.
    pub offset: [i32; 3],
    pub slice_offsets: bool,
    pub offsets: Vec<[i32; 3]>,
    pub override_filter: bool,
    pub deblock: Deblock,
    pub filter_in_picture: bool,
    pub lists_in_picture: bool,
    pub sao_in_picture: bool,
    pub alf_in_picture: bool,
    pub weights_in_picture: bool,
    pub qp_in_picture: bool,
    pub picture_extension: bool,
    pub slice_extension: bool,
}
/// Sizes of tile columns or rows, H.266 (14).
pub fn spread(total: usize, explicit: &[usize]) -> Option<Vec<usize>> {
    let mut list = explicit.to_vec();
    let mut rest = total.checked_sub(explicit.iter().sum())?;
    let last = *explicit.last()?;
    while rest > 0 {
        let n = last.min(rest);
        list.push(n);
        rest -= n
    }
    Some(list)
}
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
        if r.flag()? {
            let count = if whole { 1 } else { r.ue()?.checked_add(1)? };
            let bits = r.ue()?.checked_add(1)?;
            if count > 1000 || bits > 16 {
                return None;
            }
            for _ in 0..count {
                p.subpicture_ids.push(r.get(bits)?)
            }
        }
        if !whole {
            p.divide(r)?
        }
        p.init = r.flag()?;
        p.refs = [r.ue()?.checked_add(1)?, r.ue()?.checked_add(1)?];
        if p.refs.iter().any(|&n| n > 15) {
            return None;
        }
        p.second_index = r.flag()?;
        p.weight = [r.flag()?, r.flag()?];
        if r.flag()? {
            p.wrap = Some(r.ue()?)
        }
        p.qp = r.se()?.checked_add(26)?;
        p.qp_delta = r.flag()?;
        p.chroma_offsets = r.flag()?;
        if p.chroma_offsets {
            p.offset[0] = r.se()?;
            p.offset[1] = r.se()?;
            let joint = r.flag()?;
            if joint {
                p.offset[2] = r.se()?
            }
            p.slice_offsets = r.flag()?;
            if r.flag()? {
                let count = r.ue()?.checked_add(1)?;
                if count > 6 {
                    return None;
                }
                for _ in 0..count {
                    let list = [r.se()?, r.se()?, if joint { r.se()? } else { 0 }];
                    p.offsets.push(list)
                }
            }
            if p.offsets
                .iter()
                .chain([&p.offset])
                .flatten()
                .any(|v| v.abs() > 12)
            {
                return None;
            }
        }
        if r.flag()? {
            p.override_filter = r.flag()?;
            p.deblock.off = r.flag()?;
            p.filter_in_picture = !whole && p.override_filter && r.flag()?;
            if !p.deblock.off {
                p.deblock.offsets(r, p.chroma_offsets)?
            }
        }
        if !whole {
            p.lists_in_picture = r.flag()?;
            p.sao_in_picture = r.flag()?;
            p.alf_in_picture = r.flag()?;
            p.weights_in_picture =
                (p.weight[0] || p.weight[1]) && p.lists_in_picture && r.flag()?;
            p.qp_in_picture = r.flag()?
        }
        p.picture_extension = r.flag()?;
        p.slice_extension = r.flag()?;
        Some(p)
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
        let mut t = Partition {
            cols: sizes(count[0], width)?,
            rows: sizes(count[1], height)?,
            rectangles: true,
            ..Default::default()
        };
        let cols = spread(width, &t.cols)?.len();
        let rows = spread(height, &t.rows)?;
        if cols * rows.len() > 1 {
            self.across_tiles = r.flag()?;
            t.rectangles = r.flag()?
        }
        if t.rectangles {
            t.single = r.flag()?
        }
        let mut count = 1;
        if t.rectangles && !t.single {
            count = r.ue()?.checked_add(1)?;
            if count > 1000 {
                return None;
            }
            let delta = count > 2 && r.flag()?;
            let (mut tile, mut i, mut tall) = (0, 0, 1);
            while i < count {
                let (x, y) = (tile % cols, tile / cols);
                if y >= rows.len() {
                    return None;
                }
                let mut s = Rectangle {
                    tile,
                    w: 1,
                    h: 1,
                    heights: vec![],
                };
                if i + 1 == count {
                    s.w = cols - x;
                    s.h = rows.len() - y;
                    t.slices.push(s);
                    break;
                }
                if x + 1 != cols {
                    s.w = r.ue()?.checked_add(1)?
                }
                if y + 1 != rows.len() {
                    s.h = if delta || x == 0 {
                        r.ue()?.checked_add(1)?
                    } else {
                        tall
                    }
                }
                tall = s.h;
                if x + s.w > cols || y + s.h > rows.len() {
                    return None;
                }
                let mut parts = 1;
                if s.w == 1 && s.h == 1 && rows[y] > 1 {
                    let n = r.ue()?;
                    let mut left = rows[y];
                    for _ in 0..n.min(rows[y] + 1) {
                        let size = r.ue()?.checked_add(1)?;
                        left = left.checked_sub(size)?;
                        s.heights.push(size)
                    }
                    if n > 0 {
                        s.heights = spread(rows[y], &s.heights)?;
                        parts = s.heights.len()
                    }
                }
                i += parts;
                let (w, h) = (s.w, s.h);
                t.slices.push(s);
                if i > count {
                    return None;
                }
                if i < count {
                    if delta {
                        tile = tile.checked_add_signed(r.se()? as isize)?
                    } else {
                        tile += w;
                        if tile % cols == 0 {
                            tile += (h - 1) * cols
                        }
                    }
                }
            }
        }
        if !t.rectangles || t.single || count > 1 {
            self.across_slices = r.flag()?
        }
        self.partition = Some(t);
        Some(())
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
/// Tiles, slices and subpictures of a picture in tree blocks.
#[derive(Default, Clone, Debug)]
pub struct Layout {
    pub cols: usize,
    pub rows: usize,
    /// First tree block column or row of the tile of each column or row, with
    /// one more entry past the end.
    pub left: Vec<usize>,
    pub top: Vec<usize>,
    /// Boundaries of tiles, including the size of the picture.
    pub col_edges: Vec<usize>,
    pub row_edges: Vec<usize>,
    /// Tree blocks of every rectangular slice.
    pub slices: Vec<Vec<u32>>,
    /// Slices of every subpicture.
    pub inside: Vec<Vec<usize>>,
    pub rectangles: bool,
}
fn edges(sizes: &[usize]) -> Vec<usize> {
    let mut at = 0;
    let mut list = vec![0];
    for n in sizes {
        at += n;
        list.push(at)
    }
    list
}
impl Layout {
    pub fn new(s: &Sequence, p: &Parameters) -> Option<Self> {
        let (cols, rows) = (p.w.div_ceil(1 << s.ctb), p.h.div_ceil(1 << s.ctb));
        if p.partition.is_some() && p.ctb != s.ctb {
            return None;
        }
        let whole = Partition {
            cols: vec![cols],
            rows: vec![rows],
            rectangles: true,
            single: true,
            slices: vec![],
        };
        let t = p.partition.as_ref().unwrap_or(&whole);
        let col_edges = edges(&spread(cols, &t.cols)?);
        let row_edges = edges(&spread(rows, &t.rows)?);
        let starts = |list: &[usize], n: usize| -> Vec<usize> {
            (0..=n)
                .map(|i| *list.iter().rfind(|&&v| v <= i).unwrap_or(&0))
                .collect()
        };
        let mut l = Self {
            cols,
            rows,
            left: starts(&col_edges, cols),
            top: starts(&row_edges, rows),
            col_edges,
            row_edges,
            rectangles: t.rectangles,
            ..Default::default()
        };
        let area = |list: &mut Vec<u32>, x: [usize; 2], y: [usize; 2]| {
            for j in y[0]..y[1] {
                list.extend((x[0]..x[1]).map(|i| (j * cols + i) as u32))
            }
        };
        let (cx, cy) = (&l.col_edges, &l.row_edges);
        let (tiles_x, tiles_y) = (cx.len() - 1, cy.len() - 1);
        if t.rectangles && t.single {
            for sub in &s.subpictures {
                let mut list = vec![];
                let [x, y, w, h] = sub.area;
                if s.subpictures.len() == 1 {
                    for j in 0..tiles_y {
                        for i in 0..tiles_x {
                            area(&mut list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
                        }
                    }
                } else {
                    if x + w > cols || y + h > rows {
                        return None;
                    }
                    let row = cy.iter().rposition(|&v| v <= y)?;
                    if y + h <= cy[row + 1] && h < cy[row + 1] - cy[row] {
                        // Rows of a single tile.
                        area(&mut list, [x, x + w], [y, y + h])
                    } else {
                        for j in (0..tiles_y).filter(|&j| cy[j] >= y && cy[j] < y + h) {
                            for i in (0..tiles_x).filter(|&i| cx[i] >= x && cx[i] < x + w) {
                                area(&mut list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
                            }
                        }
                    }
                }
                l.slices.push(list)
            }
        } else if t.rectangles {
            for r in &t.slices {
                let (x, y) = (r.tile % tiles_x, r.tile / tiles_x);
                if x + r.w > tiles_x || y + r.h > tiles_y {
                    return None;
                }
                if r.heights.is_empty() {
                    let mut list = vec![];
                    for j in y..y + r.h {
                        for i in x..x + r.w {
                            area(&mut list, [cx[i], cx[i + 1]], [cy[j], cy[j + 1]])
                        }
                    }
                    l.slices.push(list);
                    continue;
                }
                let mut at = cy[y];
                for h in &r.heights {
                    let mut list = vec![];
                    area(&mut list, [cx[x], cx[x + 1]], [at, at + h]);
                    at += h;
                    l.slices.push(list)
                }
            }
        }
        // Every tree block belongs to one slice.
        if t.rectangles {
            let mut seen = vec![false; cols * rows];
            for &a in l.slices.iter().flatten() {
                if std::mem::replace(&mut seen[a as usize], true) {
                    return None;
                }
            }
            if l.slices.iter().any(|v| v.is_empty()) {
                return None;
            }
        }
        l.inside = s
            .subpictures
            .iter()
            .map(|sub| {
                let [x, y, w, h] = sub.area;
                let holds = |list: &Vec<u32>| {
                    let (i, j) = (list[0] as usize % cols, list[0] as usize / cols);
                    (x..x + w).contains(&i) && (y..y + h).contains(&j)
                };
                (0..l.slices.len())
                    .filter(|&i| holds(&l.slices[i]))
                    .collect()
            })
            .collect();
        Some(l)
    }
    pub fn tiles(&self) -> usize {
        (self.col_edges.len() - 1) * (self.row_edges.len() - 1)
    }
    /// Tree blocks of some tiles in raster order.
    pub fn raster(&self, first: usize, count: usize) -> Option<Vec<u32>> {
        let n = self.col_edges.len() - 1;
        if first.checked_add(count)? > self.tiles() {
            return None;
        }
        let mut list = vec![];
        for t in first..first + count {
            for y in self.row_edges[t / n]..self.row_edges[t / n + 1] {
                for x in self.col_edges[t % n]..self.col_edges[t % n + 1] {
                    list.push((y * self.cols + x) as u32)
                }
            }
        }
        Some(list)
    }
}
