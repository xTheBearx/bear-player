mod bidir;
pub(crate) mod cabac;
mod filter;
mod tables;
// Planar 4:2:0 AVC. Keep reference pictures in YCbCr.
mod pairs;
mod plane;
mod references;
mod residual;
use super::{Media, bits::Bits};
use plane::Plane;
impl Bits<'_> {
    pub(crate) fn ue(&mut self) -> Option<usize> {
        let mut n = 0;
        while !self.flag()? {
            n += 1;
            if n > 24 {
                return None;
            }
        }
        Some((1 << n) - 1 + self.get(n)?)
    }
    pub(crate) fn se(&mut self) -> Option<i32> {
        let n = self.ue()? as i32;
        Some(if n % 2 == 0 { -n / 2 } else { (n + 1) / 2 })
    }
}
type Weights = [[[(i32, i32, usize); 3]; 32]; 2];
struct Picture {
    next: usize,
    number: usize,
    poc: i32,
    kind: (bool, bool, bool, bool),
    filter: usize,
    offset: [i32; 2],
    planes: [Plane; 3],
    large: Vec<bool>,
    qps: Vec<[usize; 2]>,
    vectors: Vec<bidir::Vector>,
    diffs: Vec<[i32; 2]>,
    bi: Option<bidir::Motion>,
    boundaries: Vec<usize>,
    flags: Vec<bool>,
    list: Vec<usize>,
}
#[derive(Default)]
pub struct Decoder {
    pending: Option<Picture>,
    parity: Option<usize>,
    unpaired: Option<(usize, usize, i32, Vec<u8>)>,
    ref_parities: Vec<Option<usize>>,
    frame_maps: Vec<references::FrameMap>,
    interlaced: bool,
    mbaff: bool,
    bottom_delta: bool,
    depth: usize,
    w: usize,
    h: usize,
    crop_x: usize,
    crop_y: usize,
    width: usize,
    height: usize,
    frame_bits: usize,
    poc_bits: usize,
    qp: i32,
    chroma: i32,
    filter: bool,
    pps: bool,
    cabac: bool,
    high: bool,
    transform: bool,
    wp: bool,
    wb: usize,
    numbers: Vec<usize>,
    back: usize,
    orders: Vec<i32>,
    temporal: bool,
    field_order: [i32; 2],
    layouts: Vec<(Vec<bool>, [i32; 2])>,
    colocated: Vec<Vec<Option<(i32, bool, [i32; 2])>>>,
    near_zero: Vec<Vec<bool>>,
    last_ref: i32,
    pub poc: i32,
    pub sorted: Vec<i32>,
    refs: Vec<[Plane; 3]>,
    capacity: usize,
    active: usize,
    fps: Option<f64>,
    signal: Option<crate::color::Signal>,
}
const INTRA: [usize; 48] = [
    47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26, 28,
    35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20, 24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
];
const INTER: [usize; 48] = [
    0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33, 34,
    36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
];
fn block(i: usize) -> (usize, usize) {
    ((i & 1) * 4 + (i & 4) * 2, (i & 2) * 2 + (i & 8))
}
impl Decoder {
    fn sps(&mut self, r: &mut Bits) -> Option<()> {
        let profile = r.get(8)?;
        self.high = matches!(profile, 100 | 110 | 122 | 244);
        if !matches!(profile, 66 | 77 | 100 | 110 | 122 | 244) {
            return None;
        }
        r.skip(16)?;
        if r.ue()? != 0 {
            return None;
        }
        self.depth = 0;
        if self.high {
            if r.ue()? != 1 {
                return None;
            }
            self.depth = r.ue()?;
            if self.depth > 4 || r.ue()? != self.depth || r.get(2)? != 0 {
                return None;
            }
        }
        self.frame_bits = r.ue()? + 4;
        self.poc_bits = match r.ue()? {
            0 => r.ue()? + 4,
            2 => 0,
            _ => return None,
        };
        self.capacity = r.ue()?.max(1);
        if self.capacity > 16 {
            return None;
        }
        r.skip(1)?;
        self.w = (r.ue()? + 1) * 16;
        self.h = (r.ue()? + 1) * 16;
        self.interlaced = !r.flag()?;
        self.mbaff = self.interlaced && r.flag()?;
        let step = if self.interlaced {
            self.h *= 2;
            4
        } else {
            2
        };
        if self.w > 8192 || self.h > 8192 || self.w * self.h * self.capacity > 100_000_000 {
            return None;
        }
        r.skip(1)?;
        let (l, t, right, bottom) = if r.flag()? {
            let x = r.ue()? * 2;
            let a = r.ue()? * 2;
            let y = r.ue()? * step;
            (x, y, a, r.ue()? * step)
        } else {
            (0, 0, 0, 0)
        };
        self.signal = None;
        self.crop_x = l;
        self.crop_y = t;
        self.width = self.w.checked_sub(l + right)?;
        self.height = self.h.checked_sub(t + bottom)?;
        if r.flag()? {
            if r.flag()? && r.get(8)? == 255 {
                r.skip(32)?
            }
            if r.flag()? {
                r.skip(1)?
            }
            if r.flag()? {
                r.skip(3)?;
                let mut signal = crate::color::Signal {
                    full: r.flag()?,
                    ..Default::default()
                };
                if r.flag()? {
                    signal.primaries = r.get(8)?;
                    signal.transfer = r.get(8)?;
                    signal.matrix = r.get(8)?;
                }
                self.signal = Some(signal);
            }
            if r.flag()? {
                r.ue()?;
                r.ue()?;
            }
            if r.flag()? {
                let tick = r.get(32)?;
                let clock = r.get(32)?;
                if tick != 0 {
                    self.fps = Some(clock as f64 / (tick * 2) as f64)
                }
            }
        }
        Some(())
    }
    fn pps(&mut self, r: &mut Bits) -> Option<()> {
        if r.ue()? != 0 || r.ue()? != 0 {
            return None;
        }
        self.cabac = r.flag()?;
        self.bottom_delta = r.flag()?;
        if r.ue()? != 0 {
            return None;
        }
        self.active = r.ue()? + 1;
        self.back = r.ue()? + 1;
        self.wp = r.flag()?;
        self.wb = r.get(2)?;
        self.qp = 26 + r.se()?;
        r.se()?;
        self.chroma = r.se()?;
        self.filter = r.flag()?;
        if r.get(2)? != 0 {
            return None;
        }
        self.transform = false;
        let mut trail = r.clone();
        if !trail.flag()?
            || (trail.pos..trail.end).any(|i| trail.data[i / 8] & (128 >> (i % 8)) != 0)
        {
            self.transform = r.flag()?;
            if r.flag()? || r.se()? != self.chroma {
                return None;
            }
        }
        self.pps = true;
        Some(())
    }
    pub fn nal(&mut self, m: &mut Media, nal: &[u8]) -> Option<()> {
        let head = *nal.first()?;
        let kind = head & 31;
        if head & 128 != 0 || (self.pending.is_some() && matches!(kind, 7 | 8)) {
            return None;
        }
        if !matches!(kind, 1 | 5 | 7 | 8) {
            return Some(());
        }
        let mut data = vec![];
        let mut zeros = 0;
        for &v in &nal[1..] {
            if zeros == 2 && v == 3 {
                zeros = 0;
                continue;
            }
            data.push(v);
            zeros = if v == 0 { zeros + 1 } else { 0 }
        }
        let mut r = Bits::new(&data);
        match kind {
            7 => self.sps(&mut r),
            8 => self.pps(&mut r),
            _ => self.slice(m, &mut r, kind == 5, head & 96 != 0),
        }
    }
    // Field pictures have half as many macroblock rows. Their reference
    // lists contain fields; MBAFF instead switches coordinates per pair.
    pub fn field_header(&self, data: &[u8]) -> Option<Option<usize>> {
        if !self.interlaced {
            return Some(None);
        }
        let mut r = Bits::new(data);
        r.ue()?;
        r.ue()?;
        r.ue()?;
        r.skip(self.frame_bits)?;
        Some(if r.flag()? { Some(r.get(1)?) } else { None })
    }
    fn slice(&mut self, m: &mut Media, r: &mut Bits, idr: bool, reference: bool) -> Option<()> {
        let parity = self.field_header(r.data)?;
        if self.pending.is_some() && self.parity != parity {
            return None;
        }
        self.parity = parity;
        if parity.is_none() {
            if self.unpaired.is_some() {
                return None;
            }
            return self.picture(m, r, idr, reference);
        }
        let mbaff = self.mbaff;
        self.mbaff = false;
        self.h /= 2;
        self.capacity *= 2;
        let result = self.picture(m, r, idr, reference);
        self.capacity /= 2;
        self.h *= 2;
        self.mbaff = mbaff;
        result
    }
    fn chroma_motion(&self, k: usize, chroma: bool, mut mv: [i32; 2]) -> [i32; 2] {
        if chroma && let (Some(a), Some(b)) = (self.parity, self.ref_parities[k]) {
            mv[1] += 2 * (a as i32 - b as i32)
        }
        mv
    }
    fn alternate(&self, list: &mut Vec<usize>) {
        let Some(side) = self.parity else { return };
        let mut same = list
            .iter()
            .copied()
            .filter(|&i| self.ref_parities[i] == Some(side));
        let mut other = list
            .iter()
            .copied()
            .filter(|&i| self.ref_parities[i] != Some(side));
        let mut ids = Vec::new();
        while ids.len() < list.len() {
            ids.extend(same.next());
            ids.extend(other.next());
        }
        *list = ids;
    }
    // For a field picture odd PicNum identifies a same-parity field.
    fn short_term(&self, num: usize) -> Option<usize> {
        self.numbers
            .iter()
            .enumerate()
            .position(|(i, &n)| match self.parity {
                None => n == num,
                Some(_) => 2 * n + usize::from(self.parity == self.ref_parities[i]) == num,
            })
    }
    fn reorder(
        &self,
        r: &mut Bits,
        list: &mut Vec<usize>,
        active: usize,
        number: usize,
        wrap: usize,
    ) -> Option<()> {
        if !r.flag()? {
            return Some(());
        }
        let mut pred = number;
        for pos in 0..=active {
            let op = r.ue()?;
            if op == 3 {
                return Some(());
            }
            if op > 1 || pos == active || pos > list.len() {
                return None;
            }
            let diff = (r.ue()? + 1) % wrap;
            pred = (pred + if op == 0 { wrap - diff } else { diff }) % wrap;
            let item = self.short_term(pred)?;
            list.insert(pos, item);
            if let Some(old) = list[pos + 1..].iter().position(|&k| k == item) {
                list.remove(old + pos + 1);
            }
        }
        None
    }
    fn picture(&mut self, m: &mut Media, r: &mut Bits, idr: bool, reference: bool) -> Option<()> {
        let first = r.ue()? << self.mbaff as usize;
        if !self.pps
            || self.w == 0
            || (self.mbaff && first % (self.w / 8) != 0)
            || first >= self.w / 16 * (self.h / 16)
            || (first == 0) != self.pending.is_none()
        {
            return None;
        }
        let slice = r.ue()?;
        let b = matches!(slice, 1 | 6);
        let p = match slice {
            0 | 5 | 1 | 6 => true,
            2 | 7 => false,
            _ => return None,
        };
        if r.ue()? != 0 {
            return None;
        }
        if self.frame_bits > 16 {
            return None;
        }
        let number = r.get(self.frame_bits)?;
        if self.interlaced && r.flag()? {
            r.skip(1)?;
        }
        let is_field = self.parity.is_some() as usize;
        let wrap = 1usize << (self.frame_bits + is_field);
        let pic_num = (number << is_field) + is_field;
        if idr {
            r.ue()?;
        }
        if idr && first == 0 {
            self.numbers.clear();
            self.refs.clear();
            self.ref_parities.clear();
            self.frame_maps.clear();
            self.orders.clear();
            self.colocated.clear();
            self.layouts.clear();
            self.near_zero.clear();
            self.last_ref = 0;
            self.sorted.clear()
        }
        self.reference_view()?;
        if self.poc_bits > 16 {
            return None;
        }
        let lsb = r.get(self.poc_bits)? as i32;
        let bottom = if self.parity.is_none() && self.poc_bits > 0 && self.bottom_delta {
            r.se()?
        } else {
            0
        };
        let delta = bottom;
        let bottom = bottom.min(0);
        let limit = 1 << self.poc_bits;
        let old = self.last_ref.rem_euclid(limit);
        self.poc = if let Some(ref pic) = self.pending {
            pic.poc
        } else if self.poc_bits == 0 {
            if idr { 0 } else { self.last_ref + 2 }
        } else {
            self.last_ref - old
                + lsb
                + if lsb < old && old - lsb >= limit / 2 {
                    limit
                } else if lsb - old > limit / 2 {
                    -limit
                } else {
                    0
                }
        };
        if first == 0 {
            self.field_order = [self.poc, self.poc + delta];
            self.poc += bottom;
        }
        if reference && first == 0 {
            self.last_ref = self.poc - bottom
        }
        self.temporal = b && !r.flag()?;
        if b && (self
            .refs
            .iter()
            .any(|p| p[0].w != self.w || p[0].data.len() != self.w * self.h))
        {
            return None;
        }
        let mut back = self.back;
        let mut active = self.active;
        let mut list: Vec<usize> = (0..self.refs.len()).collect();
        self.alternate(&mut list);
        let mut weights: Weights = [[[(1, 0, 0); 3]; 32]; 2];
        let mut b_lists = None;
        if p {
            if r.flag()? {
                active = r.ue()? + 1;
                if b {
                    back = r.ue()? + 1
                }
            }
            if active > 32 || back > 32 {
                return None;
            }
            if b {
                let mut lists = bidir::Motion::references(self, self.poc);
                self.reorder(r, &mut lists[0], active, pic_num, wrap)?;
                self.reorder(r, &mut lists[1], back, pic_num, wrap)?;
                b_lists = Some(lists);
            } else {
                self.reorder(r, &mut list, active, pic_num, wrap)?;
            }
            if (!b && self.wp) || (b && self.wb == 1) {
                let y = r.ue()?;
                let uv = r.ue()?;
                if y > 7 || uv > 7 {
                    return None;
                }
                for l in 0..=b as usize {
                    for ws in &mut weights[l][..if l == 0 { active } else { back }] {
                        for (range, bits) in [(0..1, y), (1..3, uv)] {
                            let custom = r.flag()?;
                            for j in range {
                                if custom {
                                    let w = r.se()?;
                                    let off = r.se()?;
                                    if w.abs() > 128 || off.abs() > 128 {
                                        return None;
                                    }
                                    ws[j] = (w, off, bits)
                                } else {
                                    ws[j] = (1 << bits, 0, bits)
                                }
                            }
                        }
                    }
                }
            }
        }
        let mut discard = vec![];
        if reference {
            if idr {
                r.skip(2)?
            } else if r.flag()? {
                loop {
                    match r.ue()? {
                        0 => break,
                        1 => {
                            if discard.len() > 16 {
                                return None;
                            }
                            discard.push((pic_num + wrap - (r.ue()? + 1) % wrap) % wrap)
                        }
                        _ => return None,
                    }
                }
            }
        }
        let model = if p && self.cabac { 1 + r.ue()? } else { 0 };
        let bias_q = 6 * self.depth as i32;
        let mut qp = self.qp + r.se()? + bias_q;
        if !(0..=51 + bias_q).contains(&qp) {
            return None;
        }
        let filter = if self.filter { r.ue()? } else { 0 };
        let offset = if filter != 1 && self.filter {
            [r.se()? * 2, r.se()? * 2]
        } else {
            [0, 0]
        };
        if m.frames.is_empty() {
            m.dimensions(
                self.width,
                self.height,
                if m.fps == 1. {
                    self.fps.unwrap_or(25.)
                } else {
                    m.fps
                },
            )?
        }
        if (m.w, m.h) != (self.width, self.height) {
            return None;
        }
        let mut cab = if self.cabac {
            Some(cabac::Reader::new(r.clone(), (qp - bias_q).max(0), model)?)
        } else {
            None
        };
        let cols = self.w / 16;
        let total = cols * (self.h / 16);
        let kind = (p, b, idr, reference);
        let (
            mut planes,
            mut large,
            mut qps,
            mut vectors,
            mut diffs,
            mut bi,
            mut boundaries,
            mut flags,
        ) = if let Some(pic) = self.pending.take() {
            if pic.next != first
                || pic.number != number
                || pic.kind != kind
                || pic.filter != filter
                || pic.offset != offset
                || pic.list != list
                || (self.poc_bits > 0 && (pic.poc - bottom).rem_euclid(limit) != lsb)
            {
                return None;
            }
            (
                pic.planes,
                pic.large,
                pic.qps,
                pic.vectors,
                pic.diffs,
                pic.bi,
                pic.boundaries,
                pic.flags,
            )
        } else {
            (
                [
                    Plane::new(self.w, self.h, self.depth),
                    Plane::new(self.w / 2, self.h / 2, self.depth),
                    Plane::new(self.w / 2, self.h / 2, self.depth),
                ],
                vec![false; total],
                vec![[0; 2]; total],
                vec![None; total * 16],
                vec![
                    [0i32; 2];
                    if (self.cabac || self.mbaff) && p && !b {
                        total * 16
                    } else {
                        0
                    }
                ],
                b_lists
                    .take()
                    .map(|lists| bidir::Motion::new(self, self.poc, [active, back], lists)),
                vec![],
                vec![false; total / 2],
            )
        };
        let row = first / cols;
        for (j, pl) in planes.iter_mut().enumerate() {
            pl.mbaff = self.mbaff;
            pl.first = first;
            pl.unit = if j == 0 { 16 } else { 8 };
            pl.start = row * pl.unit
        }
        if let Some(ref mut motion) = bi {
            if let Some(lists) = b_lists
                && lists != motion.lists
            {
                return None;
            }
            motion.mbaff = self.mbaff;
            motion.start = first;
            motion.active = [active, back]
        }
        if filter == 2 {
            boundaries.push(first)
        }
        // Find rbsp_stop_one_bit once for CAVLC slice termination.
        let stop = r.data.iter().rposition(|&x| x != 0)?;
        let end = stop * 8 + 7 - r.data[stop].trailing_zeros() as usize;
        let mut skip = 0;
        let mut read_run = true;

        let mut following = None;
        for addr in first..total {
            let mb = if self.mbaff {
                addr / (2 * cols) * 2 * cols + addr / 2 % cols + addr % 2 * cols
            } else {
                addr
            };
            if addr > first
                && (!self.mbaff || addr % 2 == 0)
                && match &mut cab {
                    Some(c) => c.terminate()?,
                    None => skip == 0 && r.pos == end,
                }
            {
                if self.mbaff && mb % cols != 0 {
                    return None;
                }
                self.pending = Some(Picture {
                    next: mb,
                    number,
                    poc: self.poc,
                    kind,
                    filter,
                    offset,
                    planes,
                    large,
                    qps,
                    vectors,
                    diffs,
                    bi,
                    boundaries,
                    flags,
                    list,
                });
                return Some(());
            }
            if self.mbaff && addr % 2 == 0 {
                let pair = addr / 2;
                flags[pair] = if pair % cols != 0 {
                    flags[pair - 1]
                } else {
                    pair >= first / 2 + cols && flags[pair - cols]
                };
            }
            let mut meta = cabac::Mb::default();
            if let Some(c) = &mut cab {
                c.begin(addr - first, cols, self.mbaff, first)?;
                if self.mbaff && p {
                    pairs::context(c, &flags[first / 2..], addr - first, cols);
                }
                if p {
                    skip = if let Some(saved) = following.take() {
                        saved
                    } else {
                        c.skip(b)? as usize
                    };
                    if skip != 0 && self.mbaff && addr % 2 == 0 {
                        // If the first MB is skipped, pair coding may be signalled
                        // after the second skip flag and affects both predictions.
                        c.history.push(cabac::Mb {
                            skipped: true,
                            direct: b,
                            ..Default::default()
                        });
                        c.begin(addr + 1 - first, cols, true, first)?;
                        pairs::context(c, &flags[first / 2..], addr + 1 - first, cols);
                        following = Some(c.skip(b)? as usize);
                        c.history.pop()?;
                    }
                }
            }

            if p && read_run && !self.cabac {
                skip = r.ue()?;
                if skip > total - addr {
                    return None;
                }
            }
            let skipped = skip > 0;
            // A CAVLC skip run ending on the first MB also places
            // mb_field_decoding_flag before the second MB's type.
            if self.mbaff
                && addr % 2 == 0
                && (!skipped || following == Some(0) || !self.cabac && skip == 1)
            {
                let pair = addr / 2;
                let ctx = usize::from(pair % cols != 0 && flags[pair - 1])
                    + usize::from(pair >= first / 2 + cols && flags[pair - cols]);
                let field = if let Some(c) = &mut cab {
                    c.bin(70 + ctx)? != 0
                } else {
                    r.flag()?
                };

                flags[pair] = field;
            }
            let fields = self.mbaff && flags[addr / 2];
            let field_scan = fields || self.parity.is_some();
            if let Some(c) = &mut cab {
                c.field = field_scan;
            }
            let mut borders = vec![];
            if self.mbaff {
                // Skip decoding used an inferred field flag. Rebuild both neighbors
                // before applying the signalled layout, even for a frame pair.
                if let Some(c) = &mut cab {
                    c.begin(addr - first, cols, true, first)?;
                    pairs::context(c, &flags[first / 2..], addr - first, cols);
                }
                for (j, pl) in planes.iter_mut().enumerate() {
                    borders.push(pairs::prepare(
                        pl,
                        if j == 0 { 16 } else { 8 },
                        &flags,
                        addr,
                    ))
                }
            }
            let (mx, my) = (mb % cols, mb / cols);
            let active = active << fields as usize;
            let above = if fields {
                my >= row + 2
            } else {
                mb >= first + cols
            };
            let up = if fields { 5 } else { 1 };

            let code = if skipped {
                skip -= 1;
                read_run = false;
                0
            } else {
                read_run = true;
                if let Some(c) = &mut cab {
                    c.kind(p, b)?
                } else {
                    r.ue()?
                }
            };
            meta.skipped = skipped;
            let inter = p && code < if b { 23 } else { 5 };
            meta.direct = b && code == 0;
            let ty = if inter {
                0
            } else if p {
                code - if b { 23 } else { 5 }
            } else {
                code
            };
            if ty > 25 {
                return None;
            }
            if ty == 25 {
                r.skip((8 - r.pos % 8) % 8)?;
                for (j, plane) in planes.iter_mut().enumerate() {
                    let n = if j == 0 { 16 } else { 8 };
                    for y in my * n..my * n + n {
                        if self.depth == 0 {
                            let start = r.pos / 8;
                            r.skip(n * 8)?;
                            let dst = y * plane.w + mx * n;
                            for (v, &sample) in plane.data[dst..dst + n]
                                .iter_mut()
                                .zip(&r.data[start..start + n])
                            {
                                *v = sample as u16;
                            }
                            if y % 4 == 0 {
                                let i = plane.index(mx * n, y);
                                plane.counts[i..i + n / 4].fill(16);
                            }
                            continue;
                        }
                        for x in mx * n..mx * n + n {
                            plane.data[y * plane.w + x] = r.get(8 + self.depth)? as u16;
                            let i = plane.index(x, y);
                            plane.counts[i] = 16
                        }
                    }
                }
                for (pl, saved) in planes.iter_mut().zip(borders) {
                    saved.restore(pl)
                }
                continue;
            }
            let (x, y) = (16 * mx, 16 * my);
            let mut cm = 0;
            let mut allow8 = self.transform;
            if inter {
                if let Some(motion) = &mut bi {
                    allow8 &= motion.decode(
                        self,
                        &mut planes,
                        r,
                        &mut cab,
                        code,
                        mx,
                        my,
                        &flags,
                        addr,
                        &weights,
                    )?;
                } else {
                    let diagonal = if self.mbaff {
                        pairs::diagonal(&vectors, &flags, addr, cols)
                    } else {
                        [None; 4]
                    };
                    let border = if self.mbaff {
                        Some(pairs::MotionBorder::prepare(
                            &mut vectors,
                            &mut diffs,
                            &flags,
                            addr,
                            cols,
                            None,
                        ))
                    } else {
                        None
                    };
                    let mut parts = vec![];
                    match code {
                        0 => parts.push((0, 0, 4, 4)),
                        1 => parts.extend([(0, 0, 4, 2), (0, 2, 4, 2)]),
                        2 => parts.extend([(0, 0, 2, 4), (2, 0, 2, 4)]),
                        _ => {
                            for k in 0..4 {
                                let (w, h) = *[(2, 2), (2, 1), (1, 2), (1, 1)].get(
                                    if let Some(c) = &mut cab {
                                        c.sub()?
                                    } else {
                                        r.ue()?
                                    },
                                )?;
                                allow8 &= w == 2 && h == 2;
                                for dy in (0..2).step_by(h) {
                                    for dx in (0..2).step_by(w) {
                                        parts.push((2 * (k % 2) + dx, 2 * (k / 2) + dy, w, h))
                                    }
                                }
                            }
                        }
                    }
                    let mut ids = [0usize; 4];
                    if !skipped && code != 4 && active > 1 {
                        let count = match code {
                            0 => 1,
                            1 | 2 => 2,
                            _ => 4,
                        };
                        for k in 0..count {
                            let dx = if code == 1 { 0 } else { (k % 2) * 2 };
                            let dy = if code == 1 { k * 2 } else { k / 2 * 2 };
                            let old = |x: usize, y: usize| -> bool {
                                if x >= 4 || y >= 4 {
                                    return false;
                                }
                                ids[if code == 1 {
                                    y / 2
                                } else if code == 2 {
                                    x / 2
                                } else {
                                    y / 2 * 2 + x / 2
                                }] > 0
                            };
                            let left = if dx > 0 {
                                old(dx - 1, dy)
                            } else {
                                mx > 0
                                    && mb > first
                                    && vectors[(my * 4 + dy) * cols * 4 + mx * 4 - 1]
                                        .is_some_and(|v: (usize, [i32; 2])| v.0 > 0)
                            };
                            let top = if dy > 0 {
                                old(dx, dy - 1)
                            } else {
                                above
                                    && vectors[(my * 4 - up) * cols * 4 + mx * 4 + dx]
                                        .is_some_and(|v| v.0 > 0)
                            };
                            let id = &mut ids[k];
                            *id = if let Some(c) = &mut cab {
                                c.ref_id(left as usize + top as usize * 2)?
                            } else if active == 2 {
                                1 - r.get(1)?
                            } else {
                                r.ue()?
                            };
                            if *id >= active {
                                return None;
                            }
                        }
                    }
                    for (dx, dy, w, h) in parts {
                        let id = ids[match code {
                            0 => 0,
                            1 => dy / 2,
                            2 => dx / 2,
                            _ => dy / 2 * 2 + dx / 2,
                        }];
                        let frame_id = id >> fields as usize;
                        let prev = self.refs.get(*list.get(frame_id)?)?;
                        if prev[0].w != self.w || prev[0].data.len() != self.w * self.h {
                            return None;
                        }
                        let (gx, gy) = (mx * 4 + dx, my * 4 + dy);
                        let stride = cols * 4;
                        let pos = gy * stride + gx;
                        let valid = |x: usize, y: usize| y / 4 * cols + x / 4 >= first;
                        let left = gx > 0 && valid(gx - 1, gy);
                        let top = dy > 0 || above;
                        let top_step = if dy == 0 { up * stride } else { stride };
                        let a = if left { vectors[pos - 1] } else { None };
                        let b = if top { vectors[pos - top_step] } else { None };
                        // An undecoded top-right partition uses the top-left candidate.
                        let c = if gy == 0 || fields && !top {
                            None
                        } else if gx + w < stride
                            && valid(gx + w, gy - 1)
                            && !(self.mbaff && !fields && my % 2 == 1 && dx + w >= 4)
                            && (dy == 0 || dx + w < 4 && vectors[pos - top_step + w].is_some())
                        {
                            vectors[pos - top_step + w]
                        } else if gx > 0 && valid(gx - 1, gy - 1) {
                            if dx == 0 {
                                diagonal[dy].unwrap_or(vectors[pos - top_step - 1])
                            } else {
                                vectors[pos - top_step - 1]
                            }
                        } else {
                            None
                        };
                        let matching =
                            |v: Option<(usize, [i32; 2])>| v.filter(|v| v.0 == id).map(|v| v.1);
                        let priority = match code {
                            1 if dy == 0 => b,
                            1 => a,
                            2 if dx == 0 => a,
                            2 => c,
                            _ => None,
                        };
                        let mut mv = [0i32; 2];
                        if !skipped
                            || left && top && a != Some((0, [0, 0])) && b != Some((0, [0, 0]))
                        {
                            let valid: Vec<[i32; 2]> =
                                [a, b, c].into_iter().filter_map(matching).collect();
                            if let Some(chosen) = matching(priority) {
                                mv = chosen
                            } else if !top && c.is_none() {
                                mv = a.unwrap_or_default().1
                            } else if valid.len() == 1 {
                                mv = valid[0]
                            } else {
                                for j in 0..2 {
                                    let mut z = [a, b, c].map(|v| v.unwrap_or_default().1[j]);
                                    z.sort();
                                    mv[j] = z[1]
                                }
                            }
                            if !skipped {
                                for (axis, v) in mv.iter_mut().enumerate() {
                                    let delta = if let Some(c) = &mut cab {
                                        let left = if !left { 0 } else { diffs[pos - 1][axis] };
                                        let top =
                                            if !top { 0 } else { diffs[pos - top_step][axis] };
                                        let d = c.mvd(axis, left + top)?;
                                        for row in 0..h {
                                            for col in 0..w {
                                                diffs[pos + row * stride + col][axis] = d.abs()
                                            }
                                        }
                                        d
                                    } else {
                                        r.se()?
                                    };
                                    *v = v.checked_add(delta)?;
                                    if v.unsigned_abs() > 32768 {
                                        return None;
                                    }
                                }
                            }
                        }
                        for line in 0..h {
                            vectors[pos + line * stride..pos + line * stride + w]
                                .fill(Some((id, mv)))
                        }
                        for j in 0..3 {
                            let scale = if j == 0 { 4 } else { 2 };
                            planes[j].motion(
                                &prev[j],
                                gx * scale,
                                gy * scale,
                                w * scale,
                                h * scale,
                                j != 0,
                                self.chroma_motion(*list.get(frame_id)?, j != 0, mv),
                                fields.then_some((my % 2, my % 2 ^ (id % 2))),
                            );
                            let (gain, off, shift) = weights[0][frame_id][j];
                            if (gain, off, shift) != (1, 0, 0) {
                                let pl = &mut planes[j];
                                let bias = (1 << shift) >> 1;
                                for row in gy * scale..(gy + h) * scale {
                                    for col in gx * scale..(gx + w) * scale {
                                        let pixel = &mut pl.data[row * pl.w + col];
                                        *pixel = ((((gain * *pixel as i32 + bias) >> shift)
                                            + (off << self.depth))
                                            .clamp(0, pl.max))
                                            as u16
                                    }
                                }
                            }
                        }
                    }
                    if let Some(border) = border {
                        border.restore(&mut vectors, &mut diffs, None)
                    }
                }
                if skipped {
                    if let Some(c) = &mut cab {
                        c.last_delta = false;
                        c.history.push(meta)
                    }
                    for (pl, saved) in planes.iter_mut().zip(borders) {
                        saved.restore(pl)
                    }
                    qps[mb] = [qp as usize, chroma_qp(qp + self.chroma, bias_q)];
                    continue;
                }
            } else {
                if ty == 0 {
                    if allow8 {
                        meta.big = if let Some(c) = &mut cab {
                            c.big()?
                        } else {
                            r.flag()?
                        }
                    }
                    for i in (0..16).step_by(if meta.big { 4 } else { 1 }) {
                        let (dx, dy) = block(i);
                        let pl = &mut planes[0];
                        let pred = pl.neighbors(x + dx, y + dy, true);
                        let mode = if let Some(c) = &mut cab {
                            c.mode(pred)?
                        } else if r.flag()? {
                            pred
                        } else {
                            let v = r.get(3)?;
                            v + usize::from(v >= pred)
                        };
                        let index = pl.index(x + dx, y + dy);
                        pl.modes[index] = mode;
                        if meta.big {
                            for j in [1, pl.w / 4, pl.w / 4 + 1] {
                                pl.modes[index + j] = mode
                            }
                        }
                    }
                } else {
                    planes[0].predict(x, y, 16, (ty - 1) % 4)?
                }
                cm = if let Some(c) = &mut cab {
                    c.chroma()?
                } else {
                    r.ue()?
                };
                meta.chroma = cm;
                if cm > 3 {
                    return None;
                }
            }
            let cbp = if ty > 0 {
                ((ty - 1) / 4 % 3) * 16 + if ty > 12 { 15 } else { 0 }
            } else {
                if let Some(c) = &mut cab {
                    c.cbp()?
                } else {
                    *(if inter { &INTER } else { &INTRA }).get(r.ue()?)?
                }
            };
            if inter && allow8 && cbp & 15 != 0 {
                meta.big = if let Some(c) = &mut cab {
                    c.big()?
                } else {
                    r.flag()?
                }
            }
            large[mb] = meta.big;
            meta.cbp = cbp;
            meta.i16 = ty > 0;
            if cbp != 0 || ty > 0 {
                let delta = if let Some(c) = &mut cab {
                    c.delta()?
                } else {
                    r.se()?
                };
                qp = (qp + delta).rem_euclid(52 + bias_q)
            } else if let Some(c) = &mut cab {
                c.last_delta = false
            }
            let q = qp as usize;
            let pl = &mut planes[0];
            let dc = if ty > 0 {
                Some(residual::dc(
                    if let Some(c) = &mut cab {
                        let (v, n) = c.block(0, pl, x, y, true, 0)?;
                        meta.dc[0] = n > 0;
                        v
                    } else {
                        residual::read(r, pl.neighbors(x, y, false), 16, field_scan)?.0
                    },
                    q,
                    false,
                ))
            } else {
                None
            };
            if meta.big {
                for k in 0..4 {
                    let (a, b) = (x + k % 2 * 8, y + k / 2 * 8);
                    let pos = pl.index(a, b);
                    if !inter {
                        pl.predict_block(a, b, 8, pl.modes[pos], true)?
                    }
                    if cbp & (1 << k) == 0 {
                        continue;
                    }
                    let mut matrix = [0; 64];
                    if let Some(c) = &mut cab {
                        let values = c.coeff(5, 0)?;
                        for i in [0, 1, pl.w / 4, pl.w / 4 + 1] {
                            pl.counts[pos + i] = values.len()
                        }
                        for (i, v) in values {
                            matrix[if field_scan {
                                tables::FIELD_ZIG[i]
                            } else {
                                residual::ZIG[i]
                            }] = v
                        }
                    } else {
                        for j in 0..4 {
                            let (u, v) = (a + j % 2 * 4, b + j / 2 * 4);
                            let idx = pl.index(u, v);
                            let (block, n) =
                                residual::read(r, pl.neighbors(u, v, false), 16, false)?;
                            pl.counts[idx] = n;
                            for i in 0..16 {
                                matrix[(if field_scan {
                                    tables::FIELD_ZIG
                                } else {
                                    residual::ZIG
                                })[4 * i + j]] = block[residual::SCAN[i]]
                            }
                        }
                    }
                    for (i, v) in residual::eight(matrix, q).into_iter().enumerate() {
                        let pixel = &mut pl.data[(b + i / 8) * pl.w + a + i % 8];
                        *pixel = (*pixel as i32 + v).clamp(0, pl.max) as u16
                    }
                }
            } else {
                for i in 0..16 {
                    let (dx, dy) = block(i);
                    let (a, b) = (x + dx, y + dy);
                    let pos = pl.index(a, b);
                    if ty == 0 && !inter {
                        pl.predict(a, b, 4, pl.modes[pos])?
                    }
                    let mut coeff = [0; 16];
                    if cbp & (1 << (i / 4)) != 0 {
                        (coeff, pl.counts[pos]) = if let Some(c) = &mut cab {
                            c.block(if ty > 0 { 1 } else { 2 }, pl, a, b, !inter, 0)?
                        } else {
                            residual::read(
                                r,
                                pl.neighbors(a, b, false),
                                if ty > 0 { 15 } else { 16 },
                                field_scan,
                            )?
                        }
                    }
                    pl.add(
                        a,
                        b,
                        residual::inverse(coeff, q, dc.map(|v| v[dy + dx / 4])),
                    )
                }
            }
            let cq = chroma_qp(qp + self.chroma, bias_q);
            qps[mb] = [q, cq];
            let mut chroma = [[0; 16]; 2];
            if cbp >= 16 {
                for (j, d) in chroma.iter_mut().enumerate() {
                    *d = residual::dc(
                        if let Some(c) = &mut cab {
                            let (v, n) = c.block(3, &planes[j + 1], 0, 0, !inter, j + 1)?;
                            meta.dc[j + 1] = n > 0;
                            v
                        } else {
                            residual::read(r, 0, 4, false)?.0
                        },
                        cq,
                        true,
                    )
                }
            }
            for j in 0..2 {
                let pl = &mut planes[j + 1];
                if !inter {
                    pl.predict(mx * 8, my * 8, 8, cm)?
                }
                for i in 0..4 {
                    let (a, b) = (mx * 8 + i % 2 * 4, my * 8 + i / 2 * 4);
                    let pos = pl.index(a, b);
                    let mut coeff = [0; 16];
                    if cbp >= 32 {
                        (coeff, pl.counts[pos]) = if let Some(c) = &mut cab {
                            c.block(4, pl, a, b, !inter, j + 1)?
                        } else {
                            residual::read(r, pl.neighbors(a, b, false), 15, field_scan)?
                        }
                    }
                    pl.add(a, b, residual::inverse(coeff, cq, Some(chroma[j][i])))
                }
            }
            for (pl, saved) in planes.iter_mut().zip(borders) {
                saved.restore(pl)
            }
            if let Some(c) = &mut cab {
                c.history.push(meta)
            }
        }
        if let Some(c) = &mut cab {
            if !c.terminate()? {
                return None;
            }
        }
        // Colocated direct mode uses the coded reference index, whereas the
        // deblocking filter compares the underlying picture after list remapping.
        let near = (0..if reference { vectors.len() } else { 0 })
            .map(|i| {
                let mv = if let Some(motion) = &bi {
                    motion.v[0][i].or(motion.v[1][i])
                } else {
                    vectors[i]
                };
                mv.is_some_and(|(id, v)| id == 0 && v[0].abs() <= 1 && v[1].abs() <= 1)
            })
            .collect();
        // Save the reference POC, which remains stable as the DPB slides.
        let mut col = Vec::new();
        if reference {
            for i in 0..vectors.len() {
                let pair = i / (cols * 4 * 8) * cols + i % (cols * 4) / 4;
                let field = self.mbaff && flags[pair];
                let pair = if let Some(ref motion) = bi {
                    let l = usize::from(motion.v[0][i].is_none());
                    motion.v[l][i].map(|(id, v)| {
                        (
                            motion.lists[l].get(id >> field as usize),
                            field && id % 2 != 0,
                            v,
                        )
                    })
                } else {
                    vectors[i]
                        .map(|(id, v)| (list.get(id >> field as usize), field && id % 2 != 0, v))
                };
                col.push(match pair {
                    None => None,
                    Some((index, opposite, v)) => Some((*self.orders.get(*index?)?, opposite, v)),
                });
            }
        }
        if m.capture_info {
            // Report the motion at the central 4x4 partition of each macroblock.
            // Separate fields and MBAFF have different spatial grids.
            let blocks = if self.parity.is_none() && !self.mbaff {
                qps.iter()
                    .enumerate()
                    .map(|(mb, q)| {
                        let k = (mb / cols * 4 + 2) * cols * 4 + (mb % cols) * 4 + 2;
                        let motion = if let Some(bi) = &bi {
                            [bi.v[0][k].map(|v| v.1), bi.v[1][k].map(|v| v.1)]
                        } else {
                            [vectors[k].map(|v| v.1), None]
                        };
                        crate::BlockInfo {
                            qp: q[0] as i16 - bias_q as i16,
                            motion,
                            large: large[mb],
                        }
                    })
                    .collect()
            } else {
                vec![]
            };
            m.info = Some(std::sync::Arc::new(crate::FrameInfo {
                kind: if idr {
                    "IDR"
                } else if b {
                    "B"
                } else if p {
                    "P"
                } else {
                    "I"
                },
                bytes: 0,
                depth: 8 + self.depth,
                cols,
                crop: [self.crop_x, self.crop_y],
                blocks,
            }));
        }
        let field_picture = flags.contains(&true);
        if field_picture {
            pairs::weave(&mut planes, &flags)
        }
        // In CAVLC the four interleaved coefficient counts are independent
        // during parsing. Deblocking uses the whole transform's nonzero flag.
        if !self.cabac {
            let stride = cols * 4;
            for (mb, &big) in large.iter().enumerate() {
                if !big {
                    continue;
                }
                let base = mb / cols * 4 * stride + mb % cols * 4;
                for start in [base, base + 2, base + stride * 2, base + stride * 2 + 2] {
                    let ids = [start, start + 1, start + stride, start + stride + 1];
                    if ids.iter().any(|&i| planes[0].counts[i] != 0) {
                        for i in ids {
                            planes[0].counts[i] = 1
                        }
                    }
                }
            }
        }
        if filter != 1 && field_picture {
            filter::pairs(
                &mut planes,
                &qps,
                offset,
                &large,
                &flags,
                &vectors,
                bi.as_ref(),
                &boundaries,
            )
        } else if filter != 1 {
            if p && !b {
                for v in vectors.iter_mut().flatten() {
                    v.0 = *list.get(v.0)?
                }
            }
            filter::deblock(
                &mut planes,
                &qps,
                &vectors,
                offset,
                &large,
                bi.as_ref(),
                &boundaries,
                self.parity.is_some(),
            );
        }
        let divisor = if self.parity.is_some() { 2 } else { 1 };
        let signal = self.signal.unwrap_or(m.signal);
        let shift = if signal.custom() { self.depth } else { 0 };
        let wide = shift > 0;
        let mut raw = vec![];
        for (i, pl) in planes.iter().enumerate() {
            let sub = if i == 0 { 1 } else { 2 };
            let x = self.crop_x / sub;
            for row in pl
                .data
                .chunks_exact(pl.w)
                .skip(self.crop_y / sub / divisor)
                .take(m.h / sub / divisor)
            {
                if wide {
                    raw.extend(row[x..x + m.w / sub].iter().flat_map(|v| v.to_le_bytes()));
                    continue;
                }
                raw.extend(
                    row[x..x + m.w / sub]
                        .iter()
                        .map(|v| (v >> self.depth) as u8),
                )
            }
        }
        let mut display = self.poc;
        let complete = if let Some(side) = self.parity {
            if let Some((prev, num, order, old)) = self.unpaired.take() {
                if side == prev || number != num || old.len() != raw.len() {
                    return None;
                }
                let mut woven = Vec::with_capacity(raw.len() * 2);
                let mut offset = 0;
                for sub in [1, 2, 2] {
                    let width = m.w / sub * if wide { 2 } else { 1 };
                    for _ in 0..m.h / sub / 2 {
                        for plane in if side == 0 {
                            [&raw, &old]
                        } else {
                            [&old, &raw]
                        } {
                            woven.extend_from_slice(plane.get(offset..offset + width)?);
                        }
                        offset += width;
                    }
                }
                m.first_field = Some(if order <= self.poc { prev } else { side });
                m.planar(&woven, signal, shift)?;
                display = display.min(order);
                true
            } else {
                self.unpaired = Some((side, number, self.poc, raw));
                false
            }
        } else {
            m.first_field = self
                .interlaced
                .then_some(usize::from(self.field_order[1] < self.field_order[0]));
            m.planar(&raw, signal, shift)?;
            true
        };
        if complete && self.poc_bits != 0 {
            if m.frames.len() == 1 {
                self.sorted.clear()
            }
            let rank = self.sorted.partition_point(|&v| v <= display);
            let dest = m.frames.len().checked_sub(self.sorted.len() + 1)? + rank;
            self.sorted.insert(rank, display);
            let last = m.frames.pop()?;
            m.frames.insert(dest, last);
        }
        if reference {
            for k in discard {
                let i = self.short_term(k)?;
                self.refs.remove(i);
                self.ref_parities.remove(i);
                self.orders.remove(i);
                self.numbers.remove(i);
                self.colocated.remove(i);
                self.layouts.remove(i);
                self.near_zero.remove(i);
            }
            self.numbers.insert(0, number);
            self.numbers.truncate(self.capacity);
            self.layouts.insert(0, (flags, self.field_order));
            self.layouts.truncate(self.capacity);
            self.colocated.insert(0, col);
            self.colocated.truncate(self.capacity);
            self.near_zero.insert(0, near);
            self.near_zero.truncate(self.capacity);
            self.orders.insert(0, self.poc);
            self.orders.truncate(self.capacity);
            for pl in &mut planes {
                pl.modes = vec![];
                pl.counts = vec![]
            }
            self.ref_parities.insert(0, self.parity);
            self.ref_parities.truncate(self.capacity);
            self.refs.insert(0, planes);
            self.refs.truncate(self.capacity);
            self.frame_maps.retain(|map| {
                self.numbers
                    .iter()
                    .zip(&self.orders)
                    .any(|(&n, poc)| n == map.number && map.order.contains(poc))
            });
        }
        self.poc = display;
        Some(())
    }
}
pub fn annex(m: &mut Media, b: &[u8]) -> Option<()> {
    let mut d = Decoder::default();
    let mut start = None;
    for (i, v) in b.windows(3).enumerate() {
        if v == [0, 0, 1] {
            if let Some(p) = start {
                d.nal(m, b.get(p..i)?)?
            }
            start = Some(i + 3)
        }
    }
    d.nal(m, b.get(start?..)?)?;
    (d.pending.is_none() && d.unpaired.is_none()).then_some(())
}
fn chroma_qp(q: i32, bias: i32) -> usize {
    if q <= bias {
        q.max(0) as usize
    } else {
        bias as usize + map_chroma(q - bias)
    }
}
fn map_chroma(q: i32) -> usize {
    let c = q.clamp(0, 51) as usize;
    if c < 30 {
        c
    } else {
        [
            29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39,
        ][c - 30]
    }
}
impl Decoder {
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if *b.first()? != 1 {
            return None;
        }
        let size = (*b.get(4)? as usize & 3) + 1;
        let mut count = (*b.get(5)? & 31) as usize;
        let mut p = 6;
        for group in 0..2 {
            if group == 1 {
                count = *b.get(p)? as usize;
                p += 1
            }
            for _ in 0..count {
                let n = u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize;
                p += 2;
                self.nal(m, b.get(p..p + n)?)?;
                p += n
            }
        }
        Some(size)
    }
    pub fn packet(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        while !b.is_empty() {
            let n = b
                .get(..size)?
                .iter()
                .fold(0usize, |a, &x| a * 256 + x as usize);
            self.nal(m, b.get(size..size + n)?)?;
            b = &b[size + n..]
        }
        (self.pending.is_none() && self.unpaired.is_none() && m.frames.len() == before + 1)
            .then_some(())
    }
}
