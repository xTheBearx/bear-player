// Find packets inside elementary streams, and put pictures that only have
// decoding times into display order.
use super::*;
use crate::mpeg4::{Scan, Shot};
use crate::{aac, ac3, alac, avc, dts, ffv1, hevc, mp2, mp3, opus, theora, vp9, vvc};
mod audio;
mod mpeg;
mod nal;
mod ordering;
mod recovery;
pub use audio::{Splitter, length, sound, sync};
use ordering::refuse;
pub use ordering::{lead, order, reorder, unshown};
pub use recovery::{lengths, parameters, plausible, slice};
/// A coded picture found by its headers.
#[derive(Clone, Copy)]
struct Unit {
    packet: Packet,
    /// Display order inside a group whose counts are comparable.
    group: usize,
    order: i64,
}
enum Scanner {
    Avc(Box<avc::Decoder>),
    Hevc(Box<hevc::Decoder>),
    Vvc(Box<vvc::Decoder>),
    Mpeg,
    Part2(Box<Scan>),
    /// The pictures are known already. Why they cannot be decoded, if so.
    Done(Option<&'static str>),
}
/// Splits a byte stream into pictures while it passes by. Positions refer to
/// the joined stream. Only the beginning of each unit is kept.
pub struct Framer {
    scanner: Scanner,
    /// Bytes seen, and the last of them.
    pos: u64,
    tail: u32,
    /// Start code, start and leading bytes of the unit being read.
    unit: Option<(u64, u64, Vec<u8>)>,
    want: usize,
    /// First header that belongs to the next picture.
    open: Option<u64>,
    units: Vec<Unit>,
    group: usize,
    /// Times and gaps by position, not yet given to a picture.
    marks: std::collections::VecDeque<(u64, f64, bool)>,
    broken: bool,
    /// Parameter sets and the picture they precede.
    sets: Vec<(usize, Vec<u8>)>,
    pub fps: f64,
    pub size: [usize; 2],
    pub interlaced: bool,
    mpeg: Mpeg,
}
#[derive(Clone, Default)]
struct Mpeg {
    kind: usize,
    count: usize,
    field: usize,
    /// Reference picture whose place in the order is not known yet.
    pending: Option<usize>,
    closed: bool,
    /// Pictures displayed before the first key picture cannot be decoded.
    refs: usize,
    sequence: bool,
}
impl Framer {
    pub fn new(codec: &Codec) -> Option<Self> {
        Some(Self {
            scanner: match codec {
                Codec::Avc => Scanner::Avc(Box::default()),
                Codec::Hevc => Scanner::Hevc(Box::default()),
                Codec::Vvc => Scanner::Vvc(Box::default()),
                Codec::Mpeg => Scanner::Mpeg,
                Codec::Mpeg4(f @ Flavour::Mpeg4(_)) => Scanner::Part2(Box::new(Scan::new(*f, &[]))),
                _ => return None,
            },
            pos: 0,
            tail: !0,
            unit: None,
            want: 0,
            open: None,
            units: vec![],
            group: 0,
            marks: Default::default(),
            broken: false,
            sets: vec![],
            fps: 0.,
            size: [0; 2],
            interlaced: false,
            mpeg: Mpeg::default(),
        })
    }
    /// Nothing follows.
    pub fn flush(&mut self) -> Option<()> {
        self.close(self.pos)
    }
    /// The complete pictures so far. The last one of them may still grow.
    pub fn part(&self) -> Self {
        Self {
            scanner: Scanner::Done(match &self.scanner {
                Scanner::Part2(s) => s.refused(),
                Scanner::Done(name) => *name,
                _ => None,
            }),
            pos: self.pos,
            tail: self.tail,
            unit: None,
            want: 0,
            open: None,
            units: self.units.clone(),
            group: self.group,
            marks: Default::default(),
            broken: false,
            sets: self.sets.clone(),
            fps: self.fps,
            size: self.size,
            interlaced: self.interlaced,
            mpeg: self.mpeg.clone(),
        }
    }
    /// Learn parameter sets that are kept apart from the pictures. Returns the
    /// position where the stream goes on.
    pub fn prime(&mut self, sets: Vec<Vec<u8>>) -> Option<u64> {
        for set in sets {
            self.push(&[0, 0, 1])?;
            self.push(&set)?
        }
        self.close(self.pos)?;
        self.open = None;
        self.sets.clear();
        Some(self.pos)
    }
    /// One unit of `n` bytes behind a prefix of four, of which `head` holds
    /// the beginning.
    pub fn unit(&mut self, head: &[u8], n: u64) -> Option<()> {
        self.push(&[0, 0, 0, 1])?;
        self.push(head)?;
        self.pos += n - head.len() as u64;
        self.tail = !0;
        Some(())
    }
    /// A time stamp or a gap applies to the first picture that starts here.
    pub fn mark(&mut self, time: f64, broken: bool) {
        self.marks.push_back((self.pos, time, broken))
    }
    pub fn push(&mut self, data: &[u8]) -> Option<()> {
        let mut i = 0;
        // A start code may lie across two pieces.
        while i < data.len() {
            self.collect_head(data, i);
            let found = self.next_start(data, i);
            let Some(j) = found else {
                self.pos += (data.len() - i) as u64;
                break;
            };
            self.pos += (j - i) as u64;
            self.close(self.pos - 3)?;
            self.unit = Some((self.pos - 3, self.pos, Vec::with_capacity(64)));
            self.want = 1;
            self.tail = !0;
            i = j
        }
        Some(())
    }
    fn collect_head(&mut self, data: &[u8], i: usize) {
        // Bytes beyond the next start code, found below, are cut again.
        let mut k = i;
        while let Some((_, _, head)) = &mut self.unit
            && head.len() < self.want
            && k < data.len()
        {
            let n = (self.want - head.len()).min(data.len() - k);
            head.extend_from_slice(&data[k..k + n]);
            k += n;
            self.want = self.budget()
        }
    }
    fn next_start(&mut self, data: &[u8], i: usize) -> Option<usize> {
        let mut j = i;
        while j < data.len() {
            if j >= i + 2 && data[j] > 1 {
                j += 1;
                self.tail = !0;
                // Skip ahead while three bytes cannot hold a start code.
                while j + 2 < data.len() && data[j + 2] > 1 {
                    j += 3
                }
                if j >= 3 && j <= data.len() {
                    self.tail = u32::from_be_bytes([255, data[j - 3], data[j - 2], data[j - 1]]);
                }
                continue;
            }
            self.tail = self.tail << 8 | data[j] as u32;
            j += 1;
            if self.tail & 0xffffff == 1 {
                return Some(j);
            }
        }
        None
    }
    fn budget(&self) -> usize {
        let Some((_, _, b)) = &self.unit else {
            return 0;
        };
        let set = match (&self.scanner, b.first()) {
            (Scanner::Avc(_), Some(v)) => matches!(v & 31, 7 | 8 | 13 | 15),
            (Scanner::Hevc(_), Some(v)) => matches!(v >> 1 & 63, 32..=34),
            // Descriptions may contain matrices.
            (Scanner::Part2(_), Some(v)) => matches!(v, 0x20..=0x2f),
            // The type is in the second byte, and headers can be longer.
            (Scanner::Vvc(_), _) => match b.get(1) {
                Some(v) if !matches!(v >> 3, 14..=16) => return 1024,
                Some(_) => true,
                None => return 2,
            },
            _ => false,
        };
        if set { 1 << 16 } else { 128 }
    }
    fn close(&mut self, end: u64) -> Option<()> {
        let Some((from, start, mut head)) = self.unit.take() else {
            return Some(());
        };

        Self::trim(&mut head, end - start);
        if head.is_empty() {
            return Some(());
        }
        let result = match &mut self.scanner {
            Scanner::Avc(d) => nal::avc(d, &head),
            Scanner::Hevc(d) => nal::hevc(d, &head),
            Scanner::Vvc(d) => nal::vvc(d, &head),
            Scanner::Mpeg => return self.mpeg(from, end, &head),
            Scanner::Part2(_) => return self.part_2(from, end, &head),
            Scanner::Done(_) => return None,
        };
        if matches!(result, nal::Kind::Layer) {
            self.extend(end);
            return Some(());
        }
        self.read_shape();
        self.apply_nal(result, from..end, head)
    }

    fn trim(head: &mut Vec<u8>, len: u64) {
        head.truncate(len as usize);
        // Zeros before a start code belong to it.
        while head.len() as u64 == len && head.last() == Some(&0) && head.len() > 1 {
            head.pop();
        }
    }
    fn read_shape(&mut self) {
        if self.size[0] == 0 {
            let shape = match &self.scanner {
                Scanner::Avc(d) => d.shape(),
                Scanner::Hevc(d) => d.shape(),
                Scanner::Vvc(d) => d.shape(),
                _ => None,
            };
            if let Some((size, fps)) = shape {
                self.size = size;
                self.fps = fps.unwrap_or(0.)
            }
        }
    }

    fn apply_nal(&mut self, kind: nal::Kind, range: Range<u64>, head: Vec<u8>) -> Option<()> {
        use nal::Kind;
        let Range { start: from, end } = range;
        match kind {
            Kind::Parameters => {
                self.open.get_or_insert(from);
                self.sets.push((self.units.len(), head));
            }
            Kind::Header => {
                self.open.get_or_insert(from);
            }
            Kind::Picture(key, fresh, order, hidden) => {
                if fresh {
                    self.group += 1;
                }
                let start = self.open.take().unwrap_or(from);
                self.add(start..end, key, hidden, order)?;
            }
            Kind::Continuation => {
                // Headers between two fields belong to the picture.
                self.open = None;
                self.extend(end)
            }
            Kind::Other | Kind::Layer => self.extend(end),
        }
        Some(())
    }
    fn add(&mut self, range: Range<u64>, key: bool, hidden: bool, order: i64) -> Option<()> {
        let Range { start, end } = range;
        let mut packet = Packet::new(start, (end - start).try_into().ok()?, f64::NAN);
        packet.key = key;
        packet.hidden = hidden;
        while let Some(&(pos, time, broken)) = self.marks.front()
            && pos <= start
        {
            // Only the last piece before the picture carries its time.
            packet.time = time;
            packet.broken |= broken;
            self.marks.pop_front();
        }
        packet.broken |= std::mem::take(&mut self.broken);
        if packet.broken {
            // Counts on both sides of a gap cannot be compared.
            self.group += 1
        }
        if self.units.len() >= COUNT {
            return None;
        }
        self.units.push(Unit {
            packet,
            group: self.group,
            order,
        });
        Some(())
    }
    fn extend(&mut self, end: u64) {
        if let Some(u) = self.units.last_mut()
            && self.open.is_none()
        {
            u.packet.size = (end - u.packet.pos).min(u32::MAX as u64) as u32;
            // Damage in the middle of a picture.
            while let Some(&(pos, time, broken)) = self.marks.front()
                && pos < end
                && time.is_nan()
            {
                self.broken |= broken;
                self.marks.pop_front();
            }
        }
    }
    /// The pictures with display times. Those without a time stamp get one
    /// from their place in the display order.
    pub fn finish(mut self, t: &mut Track, fps: f64) -> Option<()> {
        self.close(self.pos)?;
        if self.units.is_empty() {
            return None;
        }
        if t.fps == 0. {
            t.fps = if self.fps > 0. { self.fps } else { fps }
        }
        if t.size[0] == 0 {
            t.size = self.size
        }
        t.interlaced |= self.interlaced;
        match &self.scanner {
            Scanner::Part2(s) => refuse(t, s.refused()),
            Scanner::Done(name) => refuse(t, *name),
            _ => (),
        }
        settle(&mut self.units, t.fps);
        changes(t, self.sets);
        t.packets = self.units.into_iter().map(|u| u.packet).collect();
        Some(())
    }
}
fn changes(t: &mut Track, sets: Vec<(usize, Vec<u8>)>) {
    // Repeated parameter sets need no change.
    let mut latest: Vec<(u8, Vec<u8>)> = vec![];
    for (at, set) in sets {
        let key = (set[0], set.get(1..4).unwrap_or(&set[1..]).to_vec());
        let id = latest
            .iter_mut()
            .find(|(k, v)| *k == key.0 && v.get(..4.min(v.len())) == set.get(..4.min(set.len())));
        match id {
            Some((_, old)) if *old == set => continue,
            Some((_, old)) => *old = set.clone(),
            None => latest.push((key.0, set.clone())),
        }
        if t.changes.len() < 65536 {
            t.changes.push((at, set))
        }
    }
}
fn settle(units: &mut [Unit], fps: f64) {
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by_key(|&i| (units[i].group, units[i].order, i));
    let step = 1. / fps.max(0.01);
    let known = order.iter().filter(|&&i| units[i].packet.time.is_finite());
    let mut known: Vec<f64> = known.map(|&i| units[i].packet.time).collect();
    if reversed(units, &order, &mut known) {
        return;
    }
    let first = order.iter().position(|&i| units[i].packet.time.is_finite());
    let mut time = match first {
        Some(k) => units[order[k]].packet.time - k as f64 * step,
        None => 0.,
    };
    for &i in &order {
        let p = &mut units[i].packet;
        if p.time.is_finite() {
            time = p.time
        } else {
            p.time = time;
            // Without a clock, pictures not shown take no time.
            if p.hidden && known.is_empty() {
                continue;
            }
        }
        time += step
    }
    distinct(units, &order, step)
}
fn reversed(units: &mut [Unit], order: &[usize], known: &mut [f64]) -> bool {
    // Time stamps which run against the order are decoding times. Sort them.
    // Clocks may also change between groups.
    let group = |i: &usize| units[*i].group;
    let times = order.iter().map(|i| (group(i), units[*i].packet.time));
    let times: Vec<_> = times.filter(|v| v.1.is_finite()).collect();
    let back = |w: &&[(_, f64)]| w[0].0 == w[1].0 && w[0].1 > w[1].1;
    let sorted = times.windows(2).filter(back).count();
    if sorted * 20 > known.len() && known.len() == units.len() {
        known.sort_by(f64::total_cmp);
        for (&i, t) in order.iter().zip(known.iter()) {
            units[i].packet.time = *t
        }
        return true;
    }

    false
}
fn distinct(units: &mut [Unit], order: &[usize], step: f64) {
    // Equal times would leave the order to chance.
    let mut last = f64::MIN;
    for &i in order {
        if units[i].packet.hidden {
            continue;
        }
        let t = &mut units[i].packet.time;
        if *t <= last && last - *t < step / 2. {
            *t = last + 1e-5
        }
        last = *t
    }
}
/// Length of the size before each unit, zero for start codes.
pub fn nal_size(t: &Track) -> usize {
    match (&t.codec, t.private.first()) {
        (Codec::Avc, Some(1)) => t.private.get(4).map_or(4, |v| (v & 3) as usize + 1),
        (Codec::Hevc, Some(0 | 1)) if !t.private.starts_with(&[0, 0]) && t.private.len() > 22 => {
            (t.private[21] & 3) as usize + 1
        }
        (Codec::Vvc, Some(v)) if v >> 3 == 31 => (v >> 1 & 3) as usize + 1,
        _ => t.nal,
    }
}
#[test]
fn durations_from_headers() {
    let t = Track::new(Codec::Opus, "");
    assert_eq!(length(&t, &[0x78]), Some(0.02));
    assert_eq!(length(&t, &[0xfc]), Some(0.02));
    assert_eq!(length(&t, &[3, 4]), Some(0.04));
}
#[test]
fn start_codes_across_pieces() {
    // Two MPEG pictures, the second split at every possible place.
    let data = [
        &[0, 0, 1, 0xb3, 2, 0, 0x10, 0x13, 0, 0, 0, 0][..],
        &[0, 0, 1, 0, 0, 8, 0, 0, 0, 0, 1, 1, 9, 9, 9],
        &[0, 0, 1, 0, 0, 80, 0, 0, 0, 0, 1, 1, 7, 7, 7, 7],
    ]
    .concat();
    for cut in 1..data.len() {
        let mut f = Framer::new(&Codec::Mpeg).unwrap();
        f.push(&data[..cut]).unwrap();
        f.push(&data[cut..]).unwrap();
        let mut t = Track::new(Codec::Mpeg, "");
        f.finish(&mut t, 25.).unwrap();
        let v: Vec<_> = t.packets.iter().map(|p| (p.pos, p.size, p.key)).collect();
        assert_eq!(v, [(0, 27, true), (27, 16, false)], "{cut}");
        assert_eq!(t.size, [32, 16]);
        assert_eq!(t.fps, 25.);
    }
}
