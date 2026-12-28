// Decoded frames with their motion data, picture order counts and the
// reference picture lists, ITU-T H.264 sections 8.2.1, 8.2.4 and 8.2.5.
use super::{
    header::{Header, Kind, Mark},
    params::Sps,
    sample::Samples,
};

// Macroblock properties.
pub const NXN: u16 = 1;
pub const WHOLE: u16 = 2;
pub const RAW: u16 = 4;
pub const INTRA: u16 = NXN | WHOLE | RAW;
pub const INTER: u16 = 8;
pub const SKIP: u16 = 16;
/// Direct prediction of the whole macroblock.
pub const DIRECT: u16 = 32;
pub const LARGE: u16 = 64;
pub const FIELD: u16 = 128;
/// Switching intra macroblock.
pub const SWITCH: u16 = 256;
/// Motion can change between 8x8 blocks, or within them.
pub const SPLIT: u16 = 512;
pub const FINE: u16 = 1024;

pub type Vector = [i16; 2];
/// Per macroblock data that direct prediction and the loop filter use. Field
/// pictures store their rows interleaved, like field macroblock pairs.
#[derive(Default)]
pub struct Motion {
    pub kind: Vec<u16>,
    /// One plus the slice index, zero for a missing macroblock.
    pub slice: Vec<u32>,
    pub vectors: [Vec<[Vector; 16]>; 2],
    pub refs: [Vec<[i8; 4]>; 2],
    /// Codes of the reference pictures of every slice.
    pub lists: Vec<[[u32; 32]; 2]>,
}
impl Motion {
    fn new(n: usize) -> Self {
        Self {
            kind: vec![0; n],
            slice: vec![0; n],
            vectors: [vec![[[0; 2]; 16]; n], vec![[[0; 2]; 16]; n]],
            refs: [vec![[-1; 4]; n], vec![[-1; 4]; n]],
            lists: vec![],
        }
    }
}
/// A frame, a complementary field pair, or a single field.
/// Field sets use 1 for the top and 2 for the bottom field.
pub struct Frame {
    pub samples: Samples,
    pub motion: Vec<Motion>,
    pub id: u32,
    pub poc: [i32; 2],
    pub number: i32,
    pub long_index: i32,
    pub short: u8,
    pub long: u8,
    pub coded: u8,
    /// Coded as two separate fields.
    pub paired: bool,
    /// Inferred for a gap in the frame numbers.
    pub missing: bool,
    pub damaged: bool,
}
impl Frame {
    pub fn new(sps: &Sps) -> Self {
        let n = sps.cols * sps.rows;
        let (sx, sy) = sps.shifts();
        let chroma = if sps.format == 0 {
            0
        } else {
            n * 256 >> (sx + sy)
        };
        Self {
            samples: Samples::new(n * 256, chroma, sps.depth != [8, 8]),
            motion: (0..if sps.separate { 3 } else { 1 })
                .map(|_| Motion::new(n))
                .collect(),
            ..Self::empty()
        }
    }
    /// A placeholder without samples.
    pub fn empty() -> Self {
        Self {
            samples: Samples::new(0, 0, false),
            motion: vec![],
            id: 0,
            poc: [i32::MAX; 2],
            number: 0,
            long_index: 0,
            short: 0,
            long: 0,
            coded: 0,
            paired: false,
            missing: false,
            damaged: false,
        }
    }
    /// Prepare a used buffer for another picture.
    pub fn restart(&mut self, id: u32) {
        for m in &mut self.motion {
            m.kind.fill(0);
            m.slice.fill(0);
            m.lists.clear()
        }
        *self = Self {
            samples: std::mem::replace(&mut self.samples, Samples::new(0, 0, false)),
            motion: std::mem::take(&mut self.motion),
            id,
            ..Self::empty()
        }
    }
    pub fn order(&self) -> i32 {
        self.poc[0].min(self.poc[1])
    }
    /// Picture order count of a field or of the frame.
    pub fn side(&self, side: u8) -> i32 {
        match side {
            1 => self.poc[0],
            2 => self.poc[1],
            _ => self.order(),
        }
    }
    pub fn used(&self) -> bool {
        self.short | self.long != 0
    }
}
/// A reference list entry: index into the stored frames, or None for the
/// first field of the current frame, and the fields it covers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entry {
    pub frame: Option<usize>,
    pub side: u8,
}

/// State for picture order counts, section 8.2.1.
#[derive(Default, Clone, Debug)]
pub struct Order {
    msb: i32,
    lsb: i32,
    offset: i32,
    number: i32,
}
impl Order {
    /// Top and bottom counts of a picture. Absent fields hold i32::MAX.
    pub fn next(&mut self, sps: &Sps, h: &Header) -> [i32; 2] {
        if h.idr {
            *self = Self::default()
        }
        let mut poc = [0; 2];
        if sps.poc_type == 0 {
            let size = 1 << sps.poc_bits;
            let mut msb = self.msb;
            if h.lsb < self.lsb && self.lsb - h.lsb >= size / 2 {
                msb = msb.wrapping_add(size)
            } else if h.lsb > self.lsb && h.lsb - self.lsb > size / 2 {
                msb = msb.wrapping_sub(size)
            }
            let base = msb.wrapping_add(h.lsb);
            poc = [base, base.wrapping_add(h.delta_bottom)];
            if h.reference != 0 {
                self.msb = msb;
                self.lsb = h.lsb
            }
        } else {
            if self.number > h.number {
                self.offset = self.offset.wrapping_add(1 << sps.frame_bits)
            }
            let mut count = self.offset.wrapping_add(h.number);
            if sps.poc_type == 2 {
                let v = count.wrapping_mul(2) - (h.reference == 0) as i32;
                poc = [if h.idr { 0 } else { v }; 2]
            } else {
                let n = sps.cycle.len() as i32;
                if n == 0 {
                    count = 0
                }
                if h.reference == 0 && count > 0 {
                    count -= 1
                }
                let mut v = 0i32;
                if count > 0 {
                    let sum: i32 = sps.cycle.iter().fold(0, |a, &b| a.wrapping_add(b));
                    v = ((count - 1) / n).wrapping_mul(sum);
                    for &d in &sps.cycle[..=((count - 1) % n) as usize] {
                        v = v.wrapping_add(d)
                    }
                }
                if h.reference == 0 {
                    v = v.wrapping_add(sps.offset_non_ref)
                }
                let top = v.wrapping_add(h.delta[0]);
                // A single bottom field only has the first difference.
                poc = [
                    top,
                    top.wrapping_add(sps.offset_bottom).wrapping_add(h.delta[1]),
                ];
            }
        }
        self.number = h.number;
        match h.side {
            1 => poc[1] = i32::MAX,
            2 => poc[0] = i32::MAX,
            _ => (),
        }
        poc
    }
    /// Memory management operation five restarts the counts. `top` is the
    /// top count after the reset, or zero for a bottom field.
    pub fn reset(&mut self, top: i32) {
        *self = Self {
            lsb: top,
            ..Self::default()
        }
    }
    /// Skip an inferred frame of a gap in the frame numbers.
    pub fn gap(&mut self, sps: &Sps, number: i32) -> [i32; 2] {
        if sps.poc_type == 0 {
            // Such frames have no order count. They never enter B lists.
            return [i32::MIN / 2; 2];
        }
        if self.number > number {
            self.offset = self.offset.wrapping_add(1 << sps.frame_bits)
        }
        self.number = number;
        let mut h = self.offset.wrapping_add(number).wrapping_mul(2);
        if sps.poc_type == 1 {
            let n = sps.cycle.len() as i32;
            let count = self.offset.wrapping_add(number);
            h = 0;
            if n > 0 && count > 0 {
                let sum: i32 = sps.cycle.iter().fold(0, |a, &b| a.wrapping_add(b));
                h = ((count - 1) / n).wrapping_mul(sum);
                for &d in &sps.cycle[..=((count - 1) % n) as usize] {
                    h = h.wrapping_add(d)
                }
            }
        }
        [h; 2]
    }
}

/// Frames available for reference.
#[derive(Default)]
pub struct Store {
    pub frames: Vec<Box<Frame>>,
}
impl Store {
    /// Number of a frame relative to the current one, negative after a wrap.
    fn wrap(f: &Frame, number: i32, size: i32) -> i32 {
        if f.number > number {
            f.number - size
        } else {
            f.number
        }
    }
    /// Initial reference lists. `current` is the first field of the frame
    /// being decoded when that can be referenced.
    pub fn lists(
        &self,
        h: &Header,
        sps: &Sps,
        current: Option<&Frame>,
        order: i32,
    ) -> [Vec<Entry>; 2] {
        let size = 1 << sps.frame_bits;
        let all = || {
            self.frames
                .iter()
                .enumerate()
                .map(|(i, f)| (Some(i), &**f))
                .chain(current.map(|f| (None, f)))
        };
        let field = h.field();
        let fit = |set: u8| if field { set != 0 } else { set == 3 };
        let mut long: Vec<_> = all().filter(|(_, f)| fit(f.long)).collect();
        long.sort_by_key(|(_, f)| f.long_index);
        let mut short: Vec<_> = all().filter(|(_, f)| fit(f.short)).collect();
        let mut out = [vec![], vec![]];
        // Alternate between fields of the same and the opposite parity.
        let split = |list: &[(Option<usize>, &Frame)], long: bool, out: &mut Vec<Entry>| {
            let set = |f: &Frame| if long { f.long } else { f.short };
            if !field {
                out.extend(list.iter().map(|&(frame, _)| Entry { frame, side: 3 }));
                return;
            }
            let of = |side: u8| {
                list.iter()
                    .filter(move |(_, f)| set(f) & side != 0)
                    .map(move |&(frame, _)| Entry { frame, side })
            };
            let (mut same, mut other) = (of(h.side), of(3 - h.side));
            loop {
                let Some(e) = same.next() else {
                    out.extend(other);
                    break;
                };
                out.push(e);
                let Some(e) = other.next() else {
                    out.extend(same);
                    break;
                };
                out.push(e)
            }
        };
        if h.kind != Kind::B {
            short.sort_by_key(|(_, f)| -Self::wrap(f, h.number, size));
            split(&short, false, &mut out[0]);
            split(&long, true, &mut out[0]);
            return out;
        }
        // Inferred frames have no order count unless it follows the number.
        if sps.poc_type == 0 {
            short.retain(|(_, f)| !f.missing)
        }
        let past = |f: &Frame| {
            if field {
                f.order() <= order
            } else {
                f.order() < order
            }
        };
        for (k, out) in out.iter_mut().enumerate() {
            short.sort_by_key(|(_, f)| {
                let v = f.order() as i64;
                let before = past(f);
                (before == (k == 1), if before { -v } else { v })
            });
            split(&short, false, out);
            split(&long, true, out)
        }
        if out[1].len() > 1 && out[0] == out[1] {
            out[1].swap(0, 1)
        }
        out
    }
    /// Apply the modifications of a slice header and fit the list length.
    pub fn modify(
        &self,
        h: &Header,
        sps: &Sps,
        current: Option<&Frame>,
        list: &mut Vec<Entry>,
        k: usize,
    ) -> bool {
        let n = h.active[k];
        let field = h.field() as i32;
        let size = 1 << sps.frame_bits;
        let limit = size << field;
        let mut pred = h.number << field | field;
        let mut out: Vec<Option<Entry>> = list.iter().map(|&e| Some(e)).collect();
        out.resize(n, None);
        let mut good = true;
        let mut at = 0;
        for &(op, value) in &h.edits[k] {
            if at >= n {
                break;
            }
            let found = if op == 2 {
                self.find_long(value.min(1 << 20) as i32, h.side, current)
            } else {
                let diff = (value & (limit as u32 - 1)) as i32 + 1;
                pred = if op == 0 { pred - diff } else { pred + diff } & (limit - 1);
                let number = h.number << field | field;
                let wanted = if pred > number { pred - limit } else { pred };
                self.find_short(wanted, h.number, size, h.side, current)
            };
            // An unknown picture keeps its position in the list.
            good &= found.is_some();
            let Some(e) = found else {
                at += 1;
                continue;
            };
            out.insert(at, Some(e));
            at += 1;
            if let Some(i) = out[at..].iter().position(|v| *v == Some(e)) {
                out.remove(at + i);
            }
        }
        out.truncate(n);
        // Conceal missing entries with the nearest picture.
        let spare = out.iter().flatten().next().copied().or_else(|| {
            let side = h.side;
            let last = self.frames.iter().enumerate().max_by_key(|(_, f)| f.id);
            last.map(|(i, f)| Entry {
                frame: Some(i),
                side: if side == 3 || f.coded & side != 0 {
                    side
                } else {
                    3 - side
                },
            })
        });
        good &= out.iter().all(|e| e.is_some());
        list.clear();
        list.extend(out.into_iter().filter_map(|e| e.or(spare)));
        good
    }
    /// Fields named by a picture number: the frame, or one of its fields.
    fn side(number: i32, side: u8) -> (i32, u8) {
        match side {
            3 => (number, 3),
            _ if number & 1 != 0 => (number >> 1, side),
            _ => (number >> 1, 3 - side),
        }
    }
    fn find_short(
        &self,
        number: i32,
        now: i32,
        size: i32,
        side: u8,
        current: Option<&Frame>,
    ) -> Option<Entry> {
        let (number, side) = Self::side(number, side);
        let ok = |f: &Frame| f.short & side == side && Self::wrap(f, now, size) == number;
        if current.is_some_and(ok) {
            return Some(Entry { frame: None, side });
        }
        let i = self.frames.iter().position(|f| ok(f))?;
        Some(Entry {
            frame: Some(i),
            side,
        })
    }
    fn find_long(&self, number: i32, side: u8, current: Option<&Frame>) -> Option<Entry> {
        let (number, side) = Self::side(number, side);
        let ok = |f: &Frame| f.long & side == side && f.long_index == number;
        if current.is_some_and(ok) {
            return Some(Entry { frame: None, side });
        }
        let i = self.frames.iter().position(|f| ok(f))?;
        Some(Entry {
            frame: Some(i),
            side,
        })
    }
    /// Remove frames that no longer serve as references.
    pub fn sweep(&mut self) -> Vec<Box<Frame>> {
        let mut out = vec![];
        let mut i = 0;
        while i < self.frames.len() {
            if self.frames[i].used() {
                i += 1
            } else {
                out.push(self.frames.remove(i))
            }
        }
        out
    }
    /// Make room for one more frame by dropping the oldest short-term one.
    pub fn slide(&mut self, limit: usize, number: i32, size: i32) {
        while self.frames.iter().filter(|f| f.used()).count() >= limit.max(1) {
            let oldest = self
                .frames
                .iter_mut()
                .filter(|f| f.short != 0)
                .min_by_key(|f| Self::wrap(f, number, size));
            match oldest {
                Some(f) => {
                    f.short = 0;
                    // The other field may still be a long-term reference.
                    if f.long != 0 {
                        break;
                    }
                }
                None => match self
                    .frames
                    .iter_mut()
                    .filter(|f| f.long != 0)
                    .min_by_key(|f| f.id)
                {
                    // Only damaged streams keep too many long-term frames.
                    Some(f) => f.long = 0,
                    None => break,
                },
            }
        }
    }
    /// Apply explicit marking operations for the current picture. Returns
    /// false when an operation names an unknown picture.
    pub fn mark(&mut self, marks: &[Mark], h: &Header, sps: &Sps, current: &mut Frame) -> bool {
        let field = h.field() as i32;
        let size = 1 << sps.frame_bits;
        let number = h.number << field | field;
        let mut good = true;
        for &op in marks {
            match op {
                Mark::DropShort(diff) => {
                    let e = self.find_short(number - diff, h.number, size, h.side, Some(current));
                    match e {
                        Some(e) => self.pick(e, current).short &= !e.side,
                        None => good = false,
                    }
                }
                Mark::DropLong(n) => match self.find_long(n, h.side, Some(current)) {
                    Some(e) => self.pick(e, current).long &= !e.side,
                    None => good = false,
                },
                Mark::MakeLong(diff, index) => {
                    let Some(e) =
                        self.find_short(number - diff, h.number, size, h.side, Some(current))
                    else {
                        good = false;
                        continue;
                    };
                    let id = self.pick(e, current).id;
                    self.free(index, Some(id), current);
                    let f = self.pick(e, current);
                    f.short &= !e.side;
                    f.long |= e.side;
                    f.long_index = index
                }
                Mark::Limit(n) => {
                    for f in self
                        .frames
                        .iter_mut()
                        .map(|f| &mut **f)
                        .chain([&mut *current])
                    {
                        if f.long_index >= n {
                            f.long = 0
                        }
                    }
                }
                Mark::Reset => {
                    for f in &mut self.frames {
                        (f.short, f.long) = (0, 0)
                    }
                    (current.short, current.long) = (0, 0)
                }
                Mark::CurrentLong(index) => {
                    self.free(index, Some(current.id), current);
                    if current.long != 0 && current.long_index != index {
                        current.long = 0
                    }
                    current.long |= h.side;
                    current.long_index = index
                }
            }
        }
        good
    }
    fn pick<'a>(&'a mut self, e: Entry, current: &'a mut Frame) -> &'a mut Frame {
        match e.frame {
            Some(i) => &mut self.frames[i],
            None => current,
        }
    }
    /// Release a long-term index held by another frame.
    fn free(&mut self, index: i32, keep: Option<u32>, current: &mut Frame) {
        for f in self.frames.iter_mut().map(|f| &mut **f).chain([current]) {
            if f.long != 0 && f.long_index == index && Some(f.id) != keep {
                f.long = 0
            }
        }
    }
}
