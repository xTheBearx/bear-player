// Finds pictures and their display order without decoding samples.
use super::{
    Decoder,
    frame::Order,
    header::{Header, Mark},
    messages,
    params::Sps,
    read::{Reader, unescape},
    recovery,
};
use std::sync::Arc;

/// Position of a picture found without decoding it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Position {
    /// First slice of a frame. The second field of a pair belongs to the
    /// same access unit as the first one here.
    pub start: bool,
    /// Decoding can begin here and gives correct pictures at once.
    pub key: bool,
    /// Counts restart at this picture.
    pub fresh: bool,
    pub poc: i32,
    pub hidden: bool,
    /// Frames until pictures are correct when decoding begins here, for
    /// streams that refresh gradually.
    #[allow(dead_code)]
    pub refresh: Option<i32>,
}
/// Hides pictures after a start without an instantaneous refresh, until the
/// first one that is certainly correct.
#[derive(Default, Clone)]
pub struct Gate {
    open: bool,
    /// Frame number that ends a gradual refresh.
    wanted: Option<i32>,
    /// Pictures shown before this order used earlier references.
    floor: Option<i32>,
}
impl Gate {
    /// Whether to hide a picture. `point` is the distance announced by a
    /// recovery point, `size` the count of frame numbers.
    pub fn hides(&mut self, h: &Header, poc: i32, point: Option<i32>, size: i32) -> bool {
        if h.idr {
            *self = Self {
                open: true,
                ..Self::default()
            }
        }
        if !self.open {
            if let Some(n) = point
                && self.wanted.is_none()
            {
                self.wanted = Some((h.number + n) % size)
            }
            self.open = match self.wanted {
                Some(n) => n == h.number && h.reference != 0,
                None => h.kind.intra(),
            };
            self.floor = Some(poc)
        }
        !self.open || self.floor.is_some_and(|v| poc < v)
    }
    /// Order counts start again.
    pub fn restart(&mut self) {
        self.floor = None
    }
}
#[derive(Default)]
pub struct Scan {
    gate: Gate,
    order: Order,
    last: Option<(Header, Arc<Sps>, i32)>,
    /// The last picture is a field without its partner.
    open: bool,
    recovery: Option<i32>,
}
impl Decoder {
    /// Follow parameter sets and slice headers. A slice needs its first 64
    /// bytes, or more when long weight tables precede the reference marking.
    pub fn scan(&mut self, nal: &[u8]) -> Option<Position> {
        let head = *nal.first()?;
        if head & 128 != 0 {
            return None;
        }
        let s = &mut self.scan;
        match head & 31 {
            1 | 2 | 5 => (),
            6 => {
                s.messages(nal);
                return None;
            }
            7 | 8 => {
                Arc::make_mut(&mut self.sets).add(nal);
                return None;
            }
            _ => return None,
        }
        let mut data = vec![];
        unescape(&nal[1..nal.len().min(1024)], &mut data);
        let mut r = Reader::new(&data);
        let (sps, pps) = Arc::make_mut(&mut self.sets).get(Header::set(&r))?;
        let h = Header::parse(&mut r, head, (&sps, &pps), true)?;
        s.track(h, sps)
    }
}

impl Scan {
    fn messages(&mut self, nal: &[u8]) {
        let mut data = vec![];
        unescape(&nal[1..], &mut data);
        for (kind, body) in messages(&data) {
            if kind == 6 {
                self.recovery = recovery(body)
            }
        }
    }

    fn count_picture(
        &mut self,
        h: &Header,
        sps: &Sps,
        second: bool,
    ) -> Option<(i32, bool, bool, Option<i32>)> {
        let size = 1 << sps.frame_bits;
        let mut poc = self.order.next(sps, h);
        let mut order = poc[0].min(poc[1]);
        let point = self.recovery.take();
        let hidden = !second && self.gate.hides(h, order, point, size);
        let reset = h.resets();
        if reset {
            let base = order;
            poc = poc.map(|v| v.wrapping_sub(base));
            self.order.reset(if h.side == 2 { 0 } else { poc[0] });
            self.gate.restart();
            order = 0
        }
        if second && !reset {
            order = order.min(self.last.as_ref()?.2)
        }
        let recovery = point.filter(|_| !h.idr);

        Some((order, hidden, reset, recovery))
    }

    fn track(&mut self, h: Header, sps: Arc<Sps>) -> Option<Position> {
        let same = h.redundant > 0 || self.last.as_ref().is_some_and(|(p, ..)| !h.starts(p));
        if same {
            return Some(Position {
                start: false,
                key: false,
                fresh: false,
                poc: self.last.as_ref().map_or(0, |p| p.2),
                hidden: false,
                refresh: None,
            });
        }
        let second = self.open
            && self
                .last
                .as_ref()
                .is_some_and(|(p, old, _)| Arc::ptr_eq(old, &sps) && h.completes(p));
        let (order, hidden, reset, recovery) = self.count_picture(&h, &sps, second)?;
        self.open = h.field() && !second;
        let intra = sps.intra();
        self.last = Some((h.clone(), sps, order));
        Some(Position {
            start: !second,
            key: !second && (h.idr || recovery == Some(0) || intra),
            fresh: !second && (h.idr || reset),
            poc: order,
            hidden,
            refresh: recovery.filter(|_| !second),
        })
    }
}
impl Header {
    /// Whether this field and an earlier one form a frame.
    pub fn completes(&self, first: &Self) -> bool {
        let number = if first.resets() { 0 } else { first.number };
        first.field()
            && self.side == 3 - first.side
            && self.number == number
            && (first.reference != 0 || self.reference == 0)
            && (!self.idr || first.idr)
    }
    /// Memory management operation five.
    pub fn resets(&self) -> bool {
        self.marks
            .as_ref()
            .is_some_and(|m| m.contains(&Mark::Reset))
    }
}
