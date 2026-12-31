// Slice headers, ITU-T H.264 section 7.3.3.
use super::{
    params::{Pps, Sps},
    read::Reader,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    P,
    B,
    I,
    Sp,
    Si,
}
impl Kind {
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

#[derive(Clone, Debug)]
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
    /// `r` starts after the header byte of a network abstraction layer unit.
    /// A brief header may be cut after the picture order count.
    pub fn parse(r: &mut Reader, head: u8, sps: &Sps, pps: &Pps, brief: bool) -> Option<Self> {
        let idr = head & 31 == 5;
        let reference = (head >> 5) as u32 & 3;
        let first = r.ue() as usize;
        let kind = match r.ue() {
            0 | 5 => Kind::P,
            1 | 6 => Kind::B,
            2 | 7 => Kind::I,
            3 | 8 => Kind::Sp,
            4 | 9 => Kind::Si,
            _ => return None,
        };
        // The parameter set is known already.
        r.ue();
        let plane = if sps.separate { r.get(2) as usize } else { 0 };
        let number = r.get(sps.frame_bits) as i32;
        let mut side = 3;
        if !sps.frame_only && r.flag() {
            side = 1 + r.get(1) as u8
        }
        let idr_id = if idr { r.ue() } else { 0 };
        let (mut lsb, mut delta_bottom, mut delta) = (0, 0, [0; 2]);
        if sps.poc_type == 0 {
            lsb = r.get(sps.poc_bits) as i32;
            if pps.bottom_delta && side == 3 {
                delta_bottom = r.se()
            }
        } else if sps.poc_type == 1 && !sps.delta_always_zero {
            delta[0] = r.se();
            if pps.bottom_delta && side == 3 {
                delta[1] = r.se()
            }
        }
        let redundant = if pps.redundant { r.ue() } else { 0 };
        let spatial = kind == Kind::B && r.flag();
        let mut active = [0; 2];
        if !kind.intra() {
            active = pps.active;
            if r.flag() {
                active[0] = (r.ue() as usize).saturating_add(1);
                if kind == Kind::B {
                    active[1] = (r.ue() as usize).saturating_add(1)
                }
            }
            if kind != Kind::B {
                active[1] = 0
            }
            let limit = if side == 3 { 16 } else { 32 };
            if active.iter().any(|&n| n > limit) {
                if !brief {
                    return None;
                }
                active = [0; 2]
            }
        }
        let mut edits = [vec![], vec![]];
        for list in &mut edits[..active.iter().filter(|&&n| n > 0).count()] {
            if r.flag() {
                loop {
                    let op = r.ue();
                    if op == 3 {
                        break;
                    }
                    if brief && r.over() {
                        break;
                    }
                    // Operations 4 and 5 belong to multiview streams.
                    if op > 5 || list.len() > 66 || r.over() {
                        return None;
                    }
                    list.push((op, r.ue()))
                }
            }
        }
        let mut shift = [0; 2];
        let mut weights = None;
        if pps.weighted && matches!(kind, Kind::P | Kind::Sp) || pps.bipred == 1 && kind == Kind::B
        {
            shift[0] = r.ue();
            if sps.array() != 0 {
                shift[1] = r.ue()
            }
            if shift[0] > 7 || shift[1] > 7 {
                if !brief {
                    return None;
                }
                shift = [0; 2]
            }
            let unit = [1 << shift[0], 1 << shift[1], 1 << shift[1]].map(|w: i16| (w, 0));
            let mut table = Box::new([[unit; 32]; 2]);
            for (list, &n) in table.iter_mut().zip(&active) {
                for w in &mut list[..n] {
                    if r.flag() {
                        w[0] = (r.se() as i16, r.se() as i16)
                    }
                    if sps.array() != 0 && r.flag() {
                        w[1] = (r.se() as i16, r.se() as i16);
                        w[2] = (r.se() as i16, r.se() as i16)
                    }
                    if !brief
                        && w.iter()
                            .any(|&(w, o)| !(-128..=128).contains(&w) || !(-128..=127).contains(&o))
                    {
                        return None;
                    }
                }
            }
            weights = Some(table)
        }
        let (mut long, mut marks) = (false, None);
        if reference != 0 {
            if idr {
                r.flag();
                long = r.flag()
            } else if r.flag() {
                let mut list = vec![];
                loop {
                    let op = r.ue();
                    if brief && r.over() {
                        break;
                    }
                    let mut value = || r.ue().min(1 << 20) as i32;
                    list.push(match op {
                        0 => break,
                        1 => Mark::DropShort(value() + 1),
                        2 => Mark::DropLong(value()),
                        3 => Mark::MakeLong(value() + 1, value()),
                        4 => Mark::Limit(value()),
                        5 => Mark::Reset,
                        6 => Mark::CurrentLong(value()),
                        _ => return None,
                    });
                    if list.len() > 66 || r.over() {
                        return None;
                    }
                }
                marks = Some(list)
            }
        }
        let model = if pps.cabac && !kind.intra() {
            1 + r.ue().min(3) as usize
        } else {
            0
        };
        let qp = pps.qp + r.se();
        let (mut switching, mut qs) = (false, 0);
        if matches!(kind, Kind::Sp | Kind::Si) {
            switching = kind == Kind::Sp && r.flag();
            qs = pps.qs + r.se();
            if !brief && !(0..=51).contains(&qs) {
                return None;
            }
        }
        let (mut filter, mut offsets) = (0, [0; 2]);
        if pps.filter {
            filter = r.ue();
            if filter > 2 && !brief {
                return None;
            }
            if filter != 1 {
                offsets = [r.se(), r.se()];
                if !brief && offsets.iter().any(|v| !(-6..=6).contains(v)) {
                    return None;
                }
                offsets = offsets.map(|v| v * 2)
            }
        }
        let mut cycle = 0;
        if let Some(g) = &pps.groups
            && matches!(g.kind, 3..=5)
        {
            let units = sps.cols * sps.rows / if sps.frame_only { 1 } else { 2 };
            cycle = r.get(units.div_ceil(g.rate).ilog2_ceil()) as usize
        }
        let bias = 6 * (sps.depth[0] as i32 - 8);
        if !brief && (r.over() || model > 3) || !brief && !(-bias..=51).contains(&qp) {
            return None;
        }
        Some(Self {
            first,
            kind,
            plane,
            idr,
            reference,
            number,
            side,
            idr_id,
            lsb,
            delta_bottom,
            delta,
            redundant,
            spatial,
            active,
            edits,
            shift,
            weights,
            long,
            marks,
            model,
            qp,
            qs,
            switching,
            filter,
            offsets,
            cycle,
            partitioned: head & 31 == 2,
        })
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
