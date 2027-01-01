// Slice headers, ITU-T H.264 section 7.3.3.
use super::{
    params::{Pps, Sps},
    read::Reader,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    P,
    B,
    I,
    Sp,
    Si,
}
impl Kind {
    fn read(r: &mut Reader) -> Option<Self> {
        Some(match r.ue() {
            0 | 5 => Kind::P,
            1 | 6 => Kind::B,
            2 | 7 => Kind::I,
            3 | 8 => Kind::Sp,
            4 | 9 => Kind::Si,
            _ => return None,
        })
    }

    fn weighted(self, pps: &Pps) -> bool {
        pps.weighted && matches!(self, Self::P | Self::Sp) || pps.bipred == 1 && self == Self::B
    }

    pub fn intra(self) -> bool {
        matches!(self, Self::I | Self::Si)
    }
}
/// Memory management control operations.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// Short-term picture with this difference of picture numbers.
    DropShort(i32),
    DropLong(i32),
    MakeLong(i32, i32),
    /// Number of long-term frame indices kept.
    Limit(i32),
    Reset,
    CurrentLong(i32),
}
/// Weight and offset for luma, Cb and Cr.
pub type Weight = [(i16, i16); 3];

#[derive(Clone, Debug, Default)]
pub struct Header {
    pub first: usize,
    pub kind: Kind,
    pub plane: usize,
    pub idr: bool,
    /// Value of nal_ref_idc.
    pub reference: u32,
    pub number: i32,
    /// Fields of this picture: 1 top, 2 bottom, 3 frame.
    pub side: u8,
    pub idr_id: u32,
    pub lsb: i32,
    pub delta_bottom: i32,
    pub delta: [i32; 2],
    pub redundant: u32,
    pub spatial: bool,
    pub active: [usize; 2],
    /// Reference list modifications as (operation, value).
    pub edits: [Vec<(u32, u32)>; 2],
    /// Denominator shifts for luma and chroma.
    pub shift: [u32; 2],
    pub weights: Option<Box<[[Weight; 32]; 2]>>,
    pub long: bool,
    /// None selects the sliding window.
    pub marks: Option<Vec<Mark>>,
    pub model: usize,
    pub qp: i32,
    pub qs: i32,
    /// SP slice decoded for switching.
    pub switching: bool,
    pub filter: u32,
    pub offsets: [i32; 2],
    pub cycle: usize,
    /// Coded in separate data partitions.
    pub partitioned: bool,
}
impl Header {
    pub fn field(&self) -> bool {
        self.side != 3
    }
    /// Read only the identifier of the picture parameter set.
    pub fn set(r: &Reader) -> usize {
        let mut r = *r;
        r.ue();
        r.ue();
        r.ue() as usize
    }
    /// The reader starts after the network abstraction layer header byte.
    /// A brief header may be cut after the picture order count.
    pub fn parse(r: &mut Reader, head: u8, (sps, pps): (&Sps, &Pps), brief: bool) -> Option<Self> {
        let mut h = Self::prefix(r, head, sps)?;
        h.order(r, sps, pps);
        h.redundant = if pps.redundant { r.ue() } else { 0 };
        h.spatial = h.kind == Kind::B && r.flag();
        h.references(r, pps, brief)?;
        if h.kind.weighted(pps) {
            h.prediction(r, sps.array() != 0, brief)?;
        }
        h.marking(r, brief)?;
        h.quantizers(r, pps, brief)?;
        h.deblocking(r, pps, brief)?;
        h.group_cycle(r, sps, pps);
        let bias = 6 * (sps.depth[0] as i32 - 8);
        if !brief && (r.over() || h.model > 3 || !(-bias..=51).contains(&h.qp)) {
            return None;
        }
        Some(h)
    }

    fn prefix(r: &mut Reader, head: u8, sps: &Sps) -> Option<Self> {
        let first = r.ue() as usize;
        let kind = Kind::read(r)?;
        r.ue(); // The parameter set is known already.
        let plane = if sps.separate { r.get(2) as usize } else { 0 };
        let number = r.get(sps.frame_bits) as i32;
        let side = if !sps.frame_only && r.flag() {
            1 + r.get(1) as u8
        } else {
            3
        };
        let idr = head & 31 == 5;
        Some(Self {
            first,
            kind,
            plane,
            number,
            side,
            idr,
            idr_id: if idr { r.ue() } else { 0 },
            reference: (head >> 5) as u32 & 3,
            partitioned: head & 31 == 2,
            ..Self::default()
        })
    }

    fn order(&mut self, r: &mut Reader, sps: &Sps, pps: &Pps) {
        let bottom = pps.bottom_delta && self.side == 3;
        if sps.poc_type == 0 {
            self.lsb = r.get(sps.poc_bits) as i32;
            if bottom {
                self.delta_bottom = r.se()
            }
        } else if sps.poc_type == 1 && !sps.delta_always_zero {
            self.delta[0] = r.se();
            if bottom {
                self.delta[1] = r.se()
            }
        }
    }

    fn references(&mut self, r: &mut Reader, pps: &Pps, brief: bool) -> Option<()> {
        if self.kind.intra() {
            return Some(());
        }
        self.active = pps.active;
        if r.flag() {
            self.active[0] = (r.ue() as usize).saturating_add(1);
            if self.kind == Kind::B {
                self.active[1] = (r.ue() as usize).saturating_add(1)
            }
        }
        if self.kind != Kind::B {
            self.active[1] = 0
        }
        let limit = if self.side == 3 { 16 } else { 32 };
        if self.active.iter().any(|&n| n > limit) {
            if !brief {
                return None;
            }
            self.active = [0; 2];
        }
        let count = self.active.iter().filter(|&&n| n > 0).count();
        for list in &mut self.edits[..count] {
            read_edits(r, list, brief)?;
        }
        Some(())
    }

    fn prediction(&mut self, r: &mut Reader, chroma: bool, brief: bool) -> Option<()> {
        self.shift[0] = r.ue();
        if chroma {
            self.shift[1] = r.ue();
        }
        if self.shift[0] > 7 || self.shift[1] > 7 {
            if !brief {
                return None;
            }
            self.shift = [0; 2];
        }
        let [y, c] = self.shift;
        let unit = [1 << y, 1 << c, 1 << c].map(|w: i16| (w, 0));
        let mut table = Box::new([[unit; 32]; 2]);
        for (list, &n) in table.iter_mut().zip(&self.active) {
            for weight in &mut list[..n] {
                read_weight(r, weight, chroma, brief)?;
            }
        }
        self.weights = Some(table);
        Some(())
    }

    fn marking(&mut self, r: &mut Reader, brief: bool) -> Option<()> {
        if self.reference == 0 {
            return Some(());
        }
        if self.idr {
            r.flag();
            self.long = r.flag();
        } else if r.flag() {
            self.marks = Some(read_marks(r, brief)?);
        }
        Some(())
    }

    fn quantizers(&mut self, r: &mut Reader, pps: &Pps, brief: bool) -> Option<()> {
        if pps.cabac && !self.kind.intra() {
            self.model = 1 + r.ue().min(3) as usize;
        }
        self.qp = pps.qp + r.se();
        if matches!(self.kind, Kind::Sp | Kind::Si) {
            self.switching = self.kind == Kind::Sp && r.flag();
            self.qs = pps.qs + r.se();
            if !brief && !(0..=51).contains(&self.qs) {
                return None;
            }
        }
        Some(())
    }

    fn deblocking(&mut self, r: &mut Reader, pps: &Pps, brief: bool) -> Option<()> {
        if !pps.filter {
            return Some(());
        }
        self.filter = r.ue();
        if self.filter > 2 && !brief {
            return None;
        }
        if self.filter != 1 {
            let offsets = [r.se(), r.se()];
            if !brief && offsets.iter().any(|v| !(-6..=6).contains(v)) {
                return None;
            }
            self.offsets = offsets.map(|v| v * 2)
        }
        Some(())
    }

    fn group_cycle(&mut self, r: &mut Reader, sps: &Sps, pps: &Pps) {
        if let Some(g) = &pps.groups
            && matches!(g.kind, 3..=5)
        {
            let units = sps.cols * sps.rows / if sps.frame_only { 1 } else { 2 };
            self.cycle = r.get(units.div_ceil(g.rate).ilog2_ceil()) as usize
        }
    }

    /// Whether this slice starts another picture, section 7.4.1.2.4.
    pub fn starts(&self, old: &Self) -> bool {
        self.number != old.number
            || self.side != old.side
            || self.idr != old.idr
            || (self.reference == 0) != (old.reference == 0)
            || self.idr && self.idr_id != old.idr_id
            || self.lsb != old.lsb
            || self.delta_bottom != old.delta_bottom
            || self.delta != old.delta
    }
}
fn read_edits(r: &mut Reader, list: &mut Vec<(u32, u32)>, brief: bool) -> Option<()> {
    if !r.flag() {
        return Some(());
    }
    loop {
        let op = r.ue();
        if op == 3 || brief && r.over() {
            return Some(());
        }
        // Operations 4 and 5 belong to multiview streams.
        if op > 5 || list.len() > 66 || r.over() {
            return None;
        }
        list.push((op, r.ue()))
    }
}

fn read_weight(r: &mut Reader, w: &mut Weight, chroma: bool, brief: bool) -> Option<()> {
    if r.flag() {
        w[0] = (r.se() as i16, r.se() as i16)
    }
    if chroma && r.flag() {
        w[1] = (r.se() as i16, r.se() as i16);
        w[2] = (r.se() as i16, r.se() as i16)
    }
    let invalid = |&(w, o): &(i16, i16)| !(-128..=128).contains(&w) || !(-128..=127).contains(&o);
    if !brief && w.iter().any(invalid) {
        return None;
    }
    Some(())
}

fn read_marks(r: &mut Reader, brief: bool) -> Option<Vec<Mark>> {
    let mut list = vec![];
    loop {
        let op = r.ue();
        if op == 0 || brief && r.over() {
            return Some(list);
        }
        list.push(Mark::read(r, op)?);
        if list.len() > 66 || r.over() {
            return None;
        }
    }
}

impl Mark {
    fn read(r: &mut Reader, op: u32) -> Option<Self> {
        let mut value = || r.ue().min(1 << 20) as i32;
        Some(match op {
            1 => Self::DropShort(value() + 1),
            2 => Self::DropLong(value()),
            3 => Self::MakeLong(value() + 1, value()),
            4 => Self::Limit(value()),
            5 => Self::Reset,
            6 => Self::CurrentLong(value()),
            _ => return None,
        })
    }
}

trait Log {
    fn ilog2_ceil(self) -> usize;
}
impl Log for usize {
    // Bits for values from zero through this count, Ceil(Log2(n + 1)).
    fn ilog2_ceil(self) -> usize {
        (usize::BITS - self.leading_zeros()) as usize
    }
}

#[cfg(test)]
mod tests;
