//! AVC decoded picture buffer and reference list management.
use super::*;

/// Frames available for reference.
#[derive(Default, Clone)]
pub struct Store {
    pub frames: Vec<Frame>,
}

type Available<'a> = (Option<usize>, &'a Frame);

// Alternate between fields of the same and the opposite parity.
fn split(list: &[Available], long: bool, out: &mut Vec<Entry>, h: &Header) {
    let set = |f: &Frame| if long { f.long } else { f.short };
    if !h.field() {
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
}

fn b_lists(short: &mut [Available], long: &[Available], h: &Header, order: i32) -> [Vec<Entry>; 2] {
    let mut out = [vec![], vec![]];
    let field = h.field();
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
        split(short, false, out, h);
        split(long, true, out, h)
    }
    if out[1].len() > 1 && out[0] == out[1] {
        out[1].swap(0, 1)
    }
    out
}

struct Edits<'a> {
    store: &'a Store,
    h: &'a Header,
    current: Option<&'a Frame>,
    size: i32,
    pred: i32,
}
impl Edits<'_> {
    fn resolve(&mut self, op: u32, value: u32) -> Option<Entry> {
        let h = self.h;
        if op == 2 {
            return self
                .store
                .find_long(value.min(1 << 20) as i32, h.side, self.current);
        }
        let field = h.field() as i32;
        let limit = self.size << field;
        let diff = (value & (limit as u32 - 1)) as i32 + 1;
        let pred = self.pred;
        self.pred = if op == 0 { pred - diff } else { pred + diff } & (limit - 1);
        let number = h.number << field | field;
        let wanted = if self.pred > number {
            self.pred - limit
        } else {
            self.pred
        };
        self.store
            .find_short(wanted, (h.number, self.size), h.side, self.current)
    }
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

    fn available<'a>(&'a self, current: Option<&'a Frame>) -> impl Iterator<Item = Available<'a>> {
        self.frames
            .iter()
            .enumerate()
            .map(|(i, f)| (Some(i), f))
            .chain(current.map(|f| (None, f)))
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
        let all = || self.available(current);
        let field = h.field();
        let fit = |set: u8| if field { set != 0 } else { set == 3 };
        let mut long: Vec<_> = all().filter(|(_, f)| fit(f.long)).collect();
        long.sort_by_key(|(_, f)| f.long_index);
        let mut short: Vec<_> = all().filter(|(_, f)| fit(f.short)).collect();
        if h.kind != Kind::B {
            let mut out = [vec![], vec![]];
            short.sort_by_key(|(_, f)| -Self::wrap(f, h.number, size));
            split(&short, false, &mut out[0], h);
            split(&long, true, &mut out[0], h);
            return out;
        }
        // Inferred frames have no order count unless it follows the number.
        if sps.poc_type == 0 {
            short.retain(|(_, f)| !f.missing)
        }

        b_lists(&mut short, &long, h, order)
    }

    fn conceal(&self, out: Vec<Option<Entry>>, list: &mut Vec<Entry>, side: u8) -> bool {
        // Conceal missing entries with the nearest picture.
        let spare = out.iter().flatten().next().copied().or_else(|| {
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
        let good = out.iter().all(|e| e.is_some());
        list.clear();
        list.extend(out.into_iter().filter_map(|e| e.or(spare)));
        good
    }

    fn edits<'a>(&'a self, h: &'a Header, sps: &Sps, current: Option<&'a Frame>) -> Edits<'a> {
        let field = h.field() as i32;
        Edits {
            store: self,
            h,
            current,
            size: 1 << sps.frame_bits,
            pred: h.number << field | field,
        }
    }
    /// Apply the modifications of a slice header and fit the list length.
    pub fn modify(
        &self,
        h: &Header,
        sps: &Sps,
        current: Option<&Frame>,
        (list, k): (&mut Vec<Entry>, usize),
    ) -> bool {
        let n = h.active[k];
        let mut edits = self.edits(h, sps, current);
        let mut out: Vec<Option<Entry>> = list.iter().map(|&e| Some(e)).collect();
        out.resize(n, None);
        let mut good = true;

        for (at, &(op, value)) in h.edits[k].iter().take(n).enumerate() {
            let found = edits.resolve(op, value);
            good &= found.is_some();
            let Some(e) = found else {
                continue;
            };
            out.insert(at, Some(e));
            let tail = at + 1;
            if let Some(i) = out[tail..].iter().position(|v| *v == Some(e)) {
                out.remove(tail + i);
            }
        }
        out.truncate(n);
        self.conceal(out, list, h.side) && good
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
        (now, size): (i32, i32),
        side: u8,
        current: Option<&Frame>,
    ) -> Option<Entry> {
        let (number, side) = Self::side(number, side);
        let ok = |f: &Frame| f.short & side == side && Self::wrap(f, now, size) == number;
        if current.is_some_and(ok) {
            return Some(Entry { frame: None, side });
        }
        let i = self.frames.iter().position(ok)?;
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
        let i = self.frames.iter().position(ok)?;
        Some(Entry {
            frame: Some(i),
            side,
        })
    }
    /// Remove frames that no longer serve as references.
    pub fn sweep(&mut self) {
        self.frames.retain(Frame::used)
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
}

impl Store {
    /// Apply explicit marking operations for the current picture. Returns
    /// false when an operation names an unknown picture.
    pub fn mark(&mut self, marks: &[Mark], h: &Header, sps: &Sps, current: &mut Frame) -> bool {
        let field = h.field() as i32;
        let size = 1 << sps.frame_bits;
        let number = h.number << field | field;
        let mut good = true;
        for &op in marks {
            good &= self.apply_mark(op, h, (number, size), current).is_some();
        }
        good
    }

    fn apply_mark(
        &mut self,
        op: Mark,
        h: &Header,
        (number, size): (i32, i32),
        current: &mut Frame,
    ) -> Option<()> {
        let range = (h.number, size);
        match op {
            Mark::DropShort(diff) => {
                let e = self.find_short(number - diff, range, h.side, Some(current))?;
                self.pick(e, current).short &= !e.side;
            }
            Mark::DropLong(n) => {
                let e = self.find_long(n, h.side, Some(current))?;
                self.pick(e, current).long &= !e.side;
            }
            Mark::MakeLong(diff, index) => {
                let e = self.find_short(number - diff, range, h.side, Some(current))?;
                self.make_long(e, current, index)
            }

            Mark::Limit(n) => self.limit(n, current),
            Mark::Reset => self.clear(current),
            Mark::CurrentLong(index) => self.current_long(index, current, h.side),
        }
        Some(())
    }

    fn make_long(&mut self, e: Entry, current: &mut Frame, index: i32) {
        let id = self.pick(e, current).id;
        self.free(index, Some(id), current);
        let f = self.pick(e, current);
        f.short &= !e.side;
        f.long |= e.side;
        f.long_index = index
    }
    fn limit(&mut self, n: i32, current: &mut Frame) {
        for f in self.frames.iter_mut().chain([&mut *current]) {
            if f.long_index >= n {
                f.long = 0
            }
        }
    }
    fn clear(&mut self, current: &mut Frame) {
        for f in &mut self.frames {
            (f.short, f.long) = (0, 0)
        }
        (current.short, current.long) = (0, 0)
    }
    fn current_long(&mut self, index: i32, current: &mut Frame, side: u8) {
        self.free(index, Some(current.id), current);
        if current.long != 0 && current.long_index != index {
            current.long = 0
        }
        current.long |= side;
        current.long_index = index
    }
    fn pick<'a>(&'a mut self, e: Entry, current: &'a mut Frame) -> &'a mut Frame {
        match e.frame {
            Some(i) => &mut self.frames[i],
            None => current,
        }
    }
    /// Release a long-term index held by another frame.
    fn free(&mut self, index: i32, keep: Option<u32>, current: &mut Frame) {
        for f in self.frames.iter_mut().chain([current]) {
            if f.long != 0 && f.long_index == index && Some(f.id) != keep {
                f.long = 0
            }
        }
    }
}
