// Find packets inside elementary streams, and put pictures that only have
// decoding times into display order.
use super::*;
use crate::mpeg4::{Scan, Shot};
use crate::{aac, ac3, alac, avc, dts, ffv1, hevc, mp2, mp3, opus, theora, vp9, vvc};
/// Duration in seconds of a sound packet of `n` bytes from its first bytes.
/// Codecs whose packets all have one length are left to the decoder.
pub fn length(t: &Track, b: &[u8]) -> Option<f64> {
    match t.codec {
        Codec::Opus => {
            let toc = *b.first()? as usize;
            let frame = match toc >> 3 {
                c @ 0..12 => [480, 960, 1920, 2880][c & 3],
                c @ 12..16 => 480 << (c & 1),
                c => 120 << (c & 3),
            };
            let n = match toc & 3 {
                0 => 1,
                1 | 2 => 2,
                _ => *b.get(1)? as usize & 63,
            };
            Some((frame * n) as f64 / 48000.)
        }
        Codec::Alac => {
            // Short packets tell their length in bits 23 to 54.
            let short = b.get(2)? & 16 != 0;
            let n = if short {
                (number(b.get(2..7)?) >> 1) as u32 as usize
            } else {
                number(alac::cookie(&t.private)?.get(..4)?) as usize
            };
            Some(n as f64 / t.rate.max(1) as f64)
        }
        Codec::Dts => {
            let i = dts::sync(b).filter(|i| i.rate > 0)?;
            Some(i.samples as f64 / i.rate as f64)
        }
        Codec::Flac => {
            let code = *b.get(2)? >> 4;
            // The coded number before the block size has variable length.
            let extra = b.get(4)?.leading_ones().max(1) as usize;
            let n = match code {
                1 => 192,
                2..=5 => 576 << (code - 2),
                6 => *b.get(4 + extra)? as usize + 1,
                7 => number(b.get(4 + extra..6 + extra)?) as usize + 1,
                8.. => 256 << (code - 8),
                _ => return None,
            };
            Some(n as f64 / t.rate.max(1) as f64)
        }
        _ => None,
    }
}
/// Header and packet size of Opus in a transport stream, and the samples to
/// drop at the start.
fn opus(b: &[u8]) -> Option<(usize, usize, usize)> {
    if b.len() < 4 || b[0] != 0x7f || b[1] & 0xe0 != 0xe0 {
        return None;
    }
    let mut at = 2;
    let mut size = 0;
    loop {
        let v = *b.get(at)?;
        at += 1;
        size += v as usize;
        if v < 255 {
            break;
        }
    }
    let mut trim = 0;
    if b[1] & 16 != 0 {
        trim = number(b.get(at..at + 2)?) as usize & 0x1fff;
        at += 2
    }
    if b[1] & 8 != 0 {
        at += 2
    }
    if b[1] & 4 != 0 {
        at += 1 + *b.get(at)? as usize
    }
    (size > 0).then_some((at, size, trim))
}
/// Rate, bytes and samples of a self-contained sound frame.
pub fn sync(
    codec: &Codec,
    latm: &mut Option<aac::Latm>,
    b: &[u8],
) -> Option<(usize, usize, usize)> {
    match codec {
        Codec::Aac if aac::loas(b).is_some() => {
            let n = aac::loas(b)?;
            // Not every packet describes the stream.
            if let Some((l, _)) = b.get(..n).and_then(|b| aac::Latm::read(b, *latm)) {
                *latm = Some(l)
            }
            if latm.is_none() && b.len() < n {
                // The description may follow when all of it has been read.
                return Some((48000, n, 1024));
            }
            let l = (*latm)?;
            Some((aac::RATES[l.idx], n, 1024 * l.blocks))
        }
        Codec::Opus => {
            let (head, size, _) = opus(b)?;
            let unit = opus::duration(b.get(head..)?)?;
            Some((48000, head + size, unit))
        }
        Codec::Aac => {
            let (i, _, _, len) = aac::header(b)?;
            Some((aac::RATES[i], len, 1024 * aac::blocks(b)))
        }
        Codec::Mpa => {
            if let Some((rate, len, table)) = mp2::header(b) {
                return Some((rate, len, if table == 5 { 384 } else { 1152 }));
            }
            let (rate, len) = mp3::header(b)?;
            Some((rate, len, if rate >= 32000 { 1152 } else { 576 }))
        }
        Codec::Dolby => {
            let (rate, len) = ac3::header(b)?;
            Some((rate, len, ac3::unit(b)?))
        }
        Codec::Dts => dts::sync(b).map(|i| (i.rate, i.size, i.samples)),
        _ => None,
    }
}
/// Splits joined sound data into frames while it passes by. Positions refer
/// to the joined stream.
#[derive(Clone)]
pub struct Splitter {
    codec: Codec,
    /// In a stream of constant rate only the first time counts.
    constant: bool,
    buffer: Vec<u8>,
    base: u64,
    marks: std::collections::VecDeque<(u64, f64, bool)>,
    packets: Vec<Packet>,
    format: Option<(usize, usize)>,
    channels: usize,
    latm: Option<aac::Latm>,
    /// Samples to drop at the start.
    trim: usize,
    broken: bool,
    /// Frames since the last gap.
    run: usize,
    /// Bytes that belong to no frame since the last one.
    stray: usize,
}
impl Splitter {
    pub fn new(codec: &Codec, constant: bool) -> Self {
        Self {
            codec: codec.clone(),
            constant,
            buffer: vec![],
            base: 0,
            marks: Default::default(),
            packets: vec![],
            format: None,
            channels: 0,
            latm: None,
            trim: 0,
            broken: false,
            run: 0,
            stray: 0,
        }
    }
    /// Applies to the first frame that starts in the data after it.
    pub fn mark(&mut self, time: f64, broken: bool) {
        let end = self.base + self.buffer.len() as u64;
        if broken {
            // What is left of a frame cannot be continued.
            self.split(true);
            self.buffer.clear();
            self.base = end;
            self.broken = true;
            self.run = 0
        }
        self.marks.push_back((end, time, broken))
    }
    pub fn push(&mut self, data: &[u8]) -> Option<()> {
        self.buffer.extend_from_slice(data);
        self.split(false);
        (self.packets.len() <= COUNT).then_some(())
    }
    fn split(&mut self, last: bool) {
        let mut at = 0;
        let padded = matches!(self.codec, Codec::Dts | Codec::Dolby);
        // Bytes that identify the next frame.
        let look = if self.codec == Codec::Dts {
            dts::HEAD
        } else {
            8
        };
        while let Some(b) = self.buffer.get(at..)
            && b.len() >= if last { 8 } else { look }
        {
            let frame = sync(&self.codec, &mut self.latm, b).filter(|f| f.1 > 0);
            if let Some((_, n, _)) = frame
                && b.len() < n + look
                && !last
            {
                break;
            }
            // The next frame confirms the first ones and any after damage.
            let frame = frame.filter(|f| {
                let same = self.format == Some((f.0, f.2));
                let sure = self.run > 4 && same;
                let mut next = |at: usize| {
                    b.get(at..).is_none_or(|n| {
                        n.len() < look || sync(&self.codec, &mut self.latm, n).is_some()
                    })
                };
                // Extensions of DTS are aligned. Padding follows both kinds in
                // the place of samples.
                sure || next(f.1)
                    || self.codec == Codec::Dts && next(f.1.next_multiple_of(4))
                    || padded && b[f.1..f.1 + 8] == [0; 8]
            });
            // Not every frame of DTS without a core describes the stream.
            let frame = frame.and_then(|f| match f.0 {
                0 => self.format.map(|(rate, unit)| (rate, f.1, unit)),
                _ => Some(f),
            });
            let Some((rate, mut size, unit)) = frame else {
                at += 1;
                // Headers and padding between bursts are no damage.
                self.stray += usize::from(b[0] != 0);
                self.broken |= !padded || self.stray > 8;
                continue;
            };
            self.stray = 0;
            if self.codec == Codec::Dts && !dts::cored(b) && b.get(size..).is_some_and(dts::cored) {
                // What is left of a frame whose core is missing.
                at += size;
                self.broken = true;
                continue;
            }
            if self.codec == Codec::Dts {
                let core = size;
                size = dts::whole(b).unwrap_or(core);
                if last && b.len() < size {
                    size = core
                } else if b.len() < size + look && !last {
                    break;
                }
            }
            if self.codec == Codec::Dolby {
                let mut id = 0;
                while let Some(n) = b
                    .get(size..size + 8)
                    .and_then(|b| ac3::extension_size(b, id, rate, unit))
                {
                    size += n;
                    id += 1
                }
                if b.len() < size + 8 && !last {
                    break;
                }
            }
            if b.len() < size {
                break;
            }
            if self.format.is_none() {
                self.channels = match self.latm {
                    Some(l) => aac::speakers(l.channels),
                    None => channels(&self.codec, b),
                };
                self.trim = opus(b)
                    .filter(|_| self.codec == Codec::Opus)
                    .map_or(0, |o| o.2)
            }
            self.format = Some((rate, unit));
            let start = self.base + at as u64;
            let mut p = Packet::new(start, size, f64::NAN);
            if self.codec == Codec::Opus {
                let (head, size, _) = opus(b).unwrap_or_default();
                p = Packet::new(start + head as u64, size, f64::NAN)
            }
            p.key = true;
            p.length = unit as f32 / rate as f32;
            p.broken = self.broken && !self.packets.is_empty();
            while let Some(&(pos, time, gap)) = self.marks.front()
                && pos <= start
            {
                if !self.constant || self.packets.is_empty() || gap || p.broken {
                    p.time = time
                }
                p.broken |= gap;
                self.marks.pop_front();
            }
            self.broken = false;
            self.run += 1;
            self.packets.push(p);
            at += size
        }
        let at = at.min(self.buffer.len());
        self.buffer.drain(..at);
        self.base += at as u64
    }
    /// Nothing follows.
    pub fn flush(&mut self) {
        self.split(true)
    }
    pub fn finish(mut self, t: &mut Track) -> Option<()> {
        self.split(true);
        let (rate, _) = self.format?;
        t.rate = rate;
        if t.codec != Codec::Opus {
            t.channels = self.channels
        }
        if self.trim > 0 {
            t.skip = self.trim as f64 / rate as f64
        }
        t.packets = self.packets;
        Some(())
    }
}
fn channels(codec: &Codec, b: &[u8]) -> usize {
    match codec {
        Codec::Dts => dts::about(b).map_or(0, |a| a.channels),
        Codec::Mpa if b[3] >> 6 == 3 => 1,
        Codec::Mpa => 2,
        Codec::Aac => match (b[2] & 1) << 2 | b[3] >> 6 {
            7 => 8,
            n => n as usize,
        },
        _ => {
            // Mode and low frequency channel follow different fields.
            let (mode, low) = if b[5] >> 3 > 10 {
                (b[4] >> 1 & 7, b[4] & 1)
            } else {
                let mode = b[6] >> 5;
                let mut skip = 3;
                if mode & 1 != 0 && mode != 1 {
                    skip += 2
                }
                if mode & 4 != 0 {
                    skip += 2
                }
                if mode == 2 {
                    skip += 2
                }
                (mode, b[6] >> (7 - skip) & 1)
            };
            [2, 1, 2, 3, 3, 4, 4, 5][mode as usize] + low as usize
        }
    }
}
/// Frames of sound in the chunks of an AVI file.
pub fn sound(
    input: &mut Input,
    t: &mut Track,
    times: &[(f64, bool)],
    constant: bool,
) -> Option<()> {
    let joined = t.joined.take()?;
    let mut splitter = Splitter::new(&t.codec, constant);
    for (i, &(_, pos, size)) in joined.entries().iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }
        let (time, broken) = times.get(i).copied().unwrap_or((f64::NAN, false));
        splitter.mark(time, broken);
        let data = input.peek(pos, size as usize).to_vec();
        splitter.push(&data)?
    }
    if splitter.finish(t).is_none() {
        t.packets.clear()
    }
    t.joined = Some(joined);
    Some(())
}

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
            let mut found = None;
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
                        self.tail =
                            u32::from_be_bytes([255, data[j - 3], data[j - 2], data[j - 1]]);
                    }
                    continue;
                }
                self.tail = self.tail << 8 | data[j] as u32;
                j += 1;
                if self.tail & 0xffffff == 1 {
                    found = Some(j);
                    break;
                }
            }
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
                v => v.is_some() || return 2,
            },
            _ => false,
        };
        if set { 1 << 16 } else { 128 }
    }
    fn close(&mut self, end: u64) -> Option<()> {
        let Some((from, start, mut head)) = self.unit.take() else {
            return Some(());
        };
        head.truncate((end - start) as usize);
        // Zeros before a start code belong to it.
        while head.len() as u64 == end - start && head.last() == Some(&0) && head.len() > 1 {
            head.pop();
        }
        if head.is_empty() {
            return Some(());
        }
        let (mut set, mut header, mut picture) = (false, false, None);
        // Any slice, also one that continues the picture before it.
        let mut slice = false;
        match &mut self.scanner {
            Scanner::Avc(d) => match head[0] & 31 {
                7 | 8 | 13 | 15 => {
                    d.scan(&head);
                    set = true
                }
                6 => {
                    // May announce a recovery point.
                    d.scan(&head);
                    header = true
                }
                9 | 14 => header = true,
                1 | 5 | 2 => {
                    slice = true;
                    picture = d.scan(&head).filter(|p| p.start).map(|p| {
                        // Gradual refresh ends in correct pictures too.
                        let key = p.key || p.refresh.is_some();
                        (key, p.fresh, p.poc as i64, p.hidden)
                    })
                }
                10 | 11 => {
                    d.scan(&head);
                }
                _ => (),
            },
            Scanner::Hevc(d) => {
                if head.len() < 2 || head[0] & 1 != 0 || head[1] >> 3 != 0 {
                    // Another layer: part of the same picture.
                    self.extend(end);
                    return Some(());
                }
                match head[0] >> 1 & 63 {
                    32..=34 => {
                        d.scan(&head);
                        set = true
                    }
                    35 | 39 | 41..=44 | 48..=55 => header = true,
                    36 | 37 => {
                        d.scan(&head);
                    }
                    0..=9 | 16..=21 => {
                        slice = true;
                        picture = d
                            .scan(&head)
                            .filter(|p| p.start)
                            .map(|p| (p.key, p.fresh, p.poc as i64, p.hidden))
                    }
                    _ => (),
                }
            }
            Scanner::Vvc(d) => {
                if head.len() < 2 || head[0] != 0 {
                    self.extend(end);
                    return Some(());
                }
                match head[1] >> 3 {
                    14..=16 => {
                        d.scan(&head);
                        set = true
                    }
                    12 | 13 | 17 | 20 | 23 | 26 | 28 | 29 => header = true,
                    19 => {
                        d.scan(&head);
                        header = true
                    }
                    21 | 22 => {
                        d.scan(&head);
                    }
                    0..=10 => {
                        slice = true;
                        picture = d
                            .scan(&head)
                            .filter(|p| p.start)
                            .map(|p| (p.key, p.fresh, p.poc as i64, p.hidden))
                    }
                    _ => (),
                }
            }
            Scanner::Mpeg => return self.mpeg(from, end, &head),
            Scanner::Part2(_) => return self.part_2(from, end, &head),
            Scanner::Done(_) => return None,
        }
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
        if set {
            self.open.get_or_insert(from);
            self.sets.push((self.units.len(), head))
        } else if header {
            self.open.get_or_insert(from);
        } else if let Some((key, fresh, order, hidden)) = picture {
            if fresh {
                self.group += 1
            }
            let start = self.open.take().unwrap_or(from);
            self.add(start, end, key, hidden, order)?
        } else {
            if slice {
                // Headers between two fields belong to the picture.
                self.open = None
            }
            self.extend(end)
        }
        Some(())
    }
    fn add(&mut self, start: u64, end: u64, key: bool, hidden: bool, order: i64) -> Option<()> {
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
    fn part_2(&mut self, from: u64, end: u64, b: &[u8]) -> Option<()> {
        let Scanner::Part2(scan) = &mut self.scanner else {
            return None;
        };
        let shot = scan.read(&[&[0, 0, 1], b].concat());
        if b[0] != 0xb6 {
            if matches!(b[0], 0..=0x2f | 0xb0 | 0xb2 | 0xb3 | 0xb5) {
                self.open.get_or_insert(from);
                self.size = scan.stream.size;
                self.fps = scan.fps();
                self.interlaced |= scan.stream.interlaced;
            }
            return Some(());
        }
        let index = self.units.len();
        let start = self.open.take().unwrap_or(from);
        let s = shot.unwrap_or(Shot {
            key: false,
            reference: false,
            empty: true,
        });
        let m = &mut self.mpeg;
        if self.broken || self.marks.iter().any(|m| m.2) {
            m.refs = 0
        }
        let hidden = s.empty || !s.reference && m.refs < 2;
        if s.reference {
            m.refs += 1;
            if let Some(p) = m.pending.replace(index)
                && let Some(u) = self.units.get_mut(p)
            {
                u.order = 2 * index as i64 - 1
            }
        }
        self.add(start, end, s.key, hidden, 2 * index as i64)?;
        if s.reference {
            self.units[index].order = i64::MAX
        }
        Some(())
    }
    fn mpeg(&mut self, from: u64, end: u64, b: &[u8]) -> Option<()> {
        match b[0] {
            0xb3 if b.len() >= 8 => {
                self.open.get_or_insert(from);
                self.size = [
                    (number(&b[1..3]) >> 4) as usize,
                    (number(&b[2..4]) & 4095) as usize,
                ];
                let rates = [
                    0.,
                    24000. / 1001.,
                    24.,
                    25.,
                    30000. / 1001.,
                    30.,
                    50.,
                    60000. / 1001.,
                    60.,
                ];
                self.fps = rates.get(b[4] as usize & 15).copied().unwrap_or(0.);
                self.mpeg.sequence = true
            }
            0xb8 => {
                self.open.get_or_insert(from);
                self.mpeg.closed = b.get(4).is_some_and(|v| v & 64 != 0)
            }
            0xb5 if b.get(1).is_some_and(|v| v >> 4 == 1) && b.len() >= 7 => {
                self.interlaced |= b[2] & 8 == 0;
                self.fps *= ((b[6] >> 5 & 3) + 1) as f64 / ((b[6] & 31) + 1) as f64;
                if self.open.is_none() {
                    self.extend(end)
                }
            }
            0xb5 if b.get(1).is_some_and(|v| v >> 4 == 8) => {
                // Coding extension: one field or a whole frame.
                let structure = b.get(3).map_or(3, |v| v & 3) as usize;
                self.mpeg.field = if structure == 3 {
                    0
                } else if self.mpeg.field > 0 && self.mpeg.field != structure {
                    3
                } else {
                    structure
                };
                self.extend(end)
            }
            0 if b.len() >= 3 => {
                let kind = (b[2] >> 3 & 7) as usize;
                let count = (number(&b[1..3]) >> 6) as usize;
                let m = &mut self.mpeg;
                let second = matches!(m.field, 1 | 2)
                    && count == m.count
                    && (kind == m.kind || m.kind == 1 && kind == 2)
                    && !self.units.is_empty();
                if second {
                    self.open = None;
                    self.extend(end);
                    return Some(());
                }
                m.kind = kind;
                m.count = count;
                m.field = 0;
                let index = self.units.len();
                let key = kind == 1;
                let entry = key && std::mem::take(&mut m.sequence);
                let broken = self.broken || self.marks.iter().any(|m| m.2);
                if broken {
                    m.refs = 0
                }
                let hidden = match kind {
                    3 => m.refs < 2 && !(m.closed && m.refs == 1),
                    1 => false,
                    _ => m.refs == 0,
                };
                if kind != 3 {
                    if key || m.refs > 0 {
                        m.refs += 1
                    }
                    if let Some(p) = m.pending.replace(index)
                        && let Some(u) = self.units.get_mut(p)
                    {
                        u.order = 2 * index as i64 - 1
                    }
                }
                let start = self.open.take().unwrap_or(from);
                self.add(start, end, entry || key, hidden, 2 * index as i64)?;
                if kind != 3 {
                    self.units[index].order = i64::MAX
                }
            }
            0xb7 => self.extend(end),
            _ => self.extend(end),
        }
        Some(())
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
        // Repeated parameter sets need no change.
        let mut latest: Vec<(u8, Vec<u8>)> = vec![];
        for (at, set) in self.sets {
            let key = (set[0], set.get(1..4).unwrap_or(&set[1..]).to_vec());
            let id = latest.iter_mut().find(|(k, v)| {
                *k == key.0 && v.get(..4.min(v.len())) == set.get(..4.min(set.len()))
            });
            match id {
                Some((_, old)) if *old == set => continue,
                Some((_, old)) => *old = set.clone(),
                None => latest.push((key.0, set.clone())),
            }
            if t.changes.len() < 65536 {
                t.changes.push((at, set))
            }
        }
        t.packets = self.units.into_iter().map(|u| u.packet).collect();
        Some(())
    }
}
fn settle(units: &mut [Unit], fps: f64) {
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by_key(|&i| (units[i].group, units[i].order, i));
    let step = 1. / fps.max(0.01);
    let known = order.iter().filter(|&&i| units[i].packet.time.is_finite());
    let mut known: Vec<f64> = known.map(|&i| units[i].packet.time).collect();
    // Time stamps which run against the order are decoding times. Sort them.
    // Clocks may also change between groups.
    let group = |i: &usize| units[*i].group;
    let times = order.iter().map(|i| (group(i), units[*i].packet.time));
    let times: Vec<_> = times.filter(|v| v.1.is_finite()).collect();
    let back = |w: &&[(_, f64)]| w[0].0 == w[1].0 && w[0].1 > w[1].1;
    let sorted = times.windows(2).filter(back).count();
    if sorted * 20 > known.len() && known.len() == units.len() {
        known.sort_by(f64::total_cmp);
        for (&i, t) in order.iter().zip(&known) {
            units[i].packet.time = *t
        }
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
    // Equal times would leave the order to chance.
    let mut last = f64::MIN;
    for &i in &order {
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
/// Give VC-1 pictures their place on the time line in containers that only
/// store them in decoding order.
pub fn reorder(input: &mut Input, t: &mut Track) -> Option<()> {
    if t.codec != Codec::Vc1
        || t.joined.is_some()
        || t.packets.windows(2).any(|p| p[1].time < p[0].time)
    {
        return Some(());
    }
    let Some(d) = crate::wmv::vc1::Decoder::new(&t.private, t.size[0], t.size[1]) else {
        return Some(());
    };
    let mut kinds = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        if i % 1024 == 0 {
            index::active()?
        }
        let head = input.peek(p.pos, (p.size as usize).min(256));
        kinds.push(d.kind(head).unwrap_or(2))
    }
    for (p, &kind) in t.packets.iter_mut().zip(&kinds) {
        p.key = kind == 1
    }
    if !kinds.contains(&3) {
        return Some(());
    }
    // A reference appears when the next one is decoded.
    let times: Vec<f64> = t.packets.iter().map(|p| p.time).collect();
    let mut order = vec![];
    let mut waiting = None;
    for (i, &kind) in kinds.iter().enumerate() {
        if kind == 3 {
            order.push(i)
        } else {
            order.extend(waiting.replace(i))
        }
    }
    order.extend(waiting);
    for (&i, time) in order.iter().zip(times) {
        t.packets[i].time = time
    }
    Some(())
}
/// Pictures in front of the first key picture may be complete or not. The
/// decoder's own rules tell which of them are shown.
pub fn lead(input: &mut Input, t: &mut Track) -> Option<()> {
    let n = t.packets.iter().take_while(|p| !p.key).count();
    if n == 0
        || t.joined.is_some()
        || !t.prefix.is_empty()
        || !matches!(t.codec, Codec::Avc | Codec::Hevc | Codec::Vvc)
    {
        return Some(());
    }
    let mut part = Track::new(t.codec.clone(), "");
    part.private = t.private.clone();
    part.nal = t.nal;
    part.packets = t.packets[..n].to_vec();
    let first = part.packets.clone();
    order(input, &mut part)?;
    for ((p, q), old) in t.packets.iter_mut().zip(&part.packets).zip(&first) {
        p.hidden = old.hidden || q.hidden
    }
    Some(())
}
/// Tell which kind of MPEG-4 cannot be decoded.
fn refuse(t: &mut Track, reason: Option<&str>) {
    if let Some(name) = reason {
        t.codec = Codec::Other(name.into());
        // A size marks the track as one with pictures.
        t.size = t.size.map(|v| v.max(1))
    }
}
/// The same for MPEG-4 Part 2 and its relatives. A B picture may share the
/// packet of the reference before it, and then an empty picture follows.
fn order_mpeg4(input: &mut Input, t: &mut Track, flavour: Flavour) -> Option<()> {
    let mut scan = Scan::new(flavour, t.first(&t.private));
    let read = |input: &mut Input, p: &Packet, n: usize| match &t.joined {
        Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
        None => [&t.prefix, input.peek(p.pos, n)].concat(),
    };
    let total: u64 = t.packets.iter().map(|p| p.size as u64).sum();
    let mut shots: Vec<Shot> = vec![];
    // A picture was in the packet of another one.
    let mut owed = false;
    for (i, p) in t.packets.iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }
        let size = p.size as usize;
        let head = read(input, p, size.min(1024));
        let mut shot = scan.read(&head);
        if shot.is_none() && size > 1024 {
            shot = scan.read(&read(input, p, size.min(1 << 16)))
        }
        let mut shot = shot.unwrap_or(Shot {
            key: false,
            reference: size > 0,
            empty: size == 0,
        });
        // Looking for a second picture takes long in a large file.
        if shot.reference && scan.stream.encoder.packed {
            owed = total > 64 << 20 || Scan::pair(&read(input, p, size))
        }
        if shot.empty && std::mem::take(&mut owed) {
            shot.empty = false
        }
        shots.push(shot)
    }
    if let Some(s) = scan.stream.ready.then_some(&scan.stream) {
        t.interlaced |= s.interlaced
    }
    refuse(t, scan.refused());
    let times: Vec<f64> = t.packets.iter().map(|p| p.time).collect();
    let mut order = vec![];
    let mut waiting = None;
    let mut refs = 0;
    let last = shots.len().saturating_sub(1);
    t.ordered = true;
    for (i, (p, s)) in t.packets.iter_mut().zip(&shots).enumerate() {
        p.key = s.key;
        if p.broken {
            refs = 0
        }
        p.hidden = s.empty && i < last || !s.empty && !s.reference && refs < 2;
        if s.reference {
            refs += 1;
            order.extend(waiting.replace(i))
        } else {
            order.push(i)
        }
    }
    order.extend(waiting);
    if shots.iter().any(|s| !s.reference && !s.empty) {
        for (&i, time) in order.iter().zip(times) {
            t.packets[i].time = time
        }
    }
    if !t.packets.iter().any(|p| p.key)
        && let Some(p) = t.packets.first_mut()
    {
        p.key = true
    }
    Some(())
}
/// Display order and key pictures of packets that have decoding times only.
pub fn order(input: &mut Input, t: &mut Track) -> Option<()> {
    if let Codec::Mpeg4(f) = t.codec {
        return order_mpeg4(input, t, f);
    }
    let nal = nal_size(t);
    let Some(mut framer) = Framer::new(&t.codec) else {
        for i in 0..t.packets.len() {
            let mut p = t.packets[i];
            let n = (p.size as usize).min(256);
            let b = match &t.joined {
                Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
                None => input.peek(p.pos, n).to_vec(),
            };
            let key = match t.codec {
                Codec::Vp8 => b.first().map(|v| v & 1 == 0),
                Codec::Vp6(form) => form.key(&b),
                Codec::Vp9 => vp9::key(&b),
                Codec::Av1 => Some(av1_key(&b)),
                Codec::Theora => Some(theora::key(&b, t.private.starts_with(b"VP3"))),
                Codec::Ffv1 => Some(ffv1::key(&b)),
                _ => Some(true),
            };
            p.key = key.unwrap_or(false);
            t.packets[i] = p
        }
        return Some(());
    };
    let sets = !matches!(framer.scanner, Scanner::Mpeg | Scanner::Part2(_));
    if sets && t.private.len() > 6 {
        framer.prime(raw::sets(&t.codec, &t.private))?;
    } else if sets && !t.start.is_empty() {
        framer.push(&t.start)?;
        framer.prime(vec![])?;
    }
    let mut units: Vec<Unit> = vec![];
    for (i, p) in t.packets.iter().enumerate() {
        if i % 256 == 0 {
            index::active()?
        }
        let before = framer.units.len();
        let b = match input.peek(p.pos, (p.size as usize).min(1 << 16)) {
            b if nal > 0 => join(b, nal),
            b => b.to_vec(),
        };
        framer.tail = !0;
        framer.push(&b)?;
        framer.close(framer.pos)?;
        framer.open = None;
        let mut unit = Unit {
            packet: *p,
            group: framer.group,
            order: framer.units.last().map_or(0, |u| u.order),
        };
        if let Some(u) = framer.units.get(before) {
            unit.packet.key = u.packet.key;
            unit.packet.hidden |= u.packet.hidden;
            unit.order = u.order
        }
        framer.units.truncate(before + 1);
        units.push(unit)
    }
    if matches!(framer.scanner, Scanner::Mpeg) && framer.units.len() == units.len() {
        for (a, b) in units.iter_mut().zip(&framer.units) {
            a.order = b.order
        }
    }
    if !units.iter().any(|u| u.packet.key)
        && let Some(u) = units.first_mut()
    {
        u.packet.key = true
    }
    // Decoding times are sorted and given out in display order.
    let mut times: Vec<f64> = units.iter().map(|u| u.packet.time).collect();
    times.sort_by(f64::total_cmp);
    let mut order: Vec<usize> = (0..units.len()).collect();
    order.sort_by_key(|&i| (units[i].group, units[i].order, i));
    for (i, time) in order.into_iter().zip(times) {
        units[i].packet.time = time
    }
    t.packets = units.into_iter().map(|u| u.packet).collect();
    Some(())
}
/// Mark VP8 and VP9 packets which only prepare references, and MPEG-4 ones
/// without a picture.
pub fn unshown(input: &mut Input, t: &mut Track) -> Option<()> {
    if let (Codec::Mpeg4(f), None, false) = (&t.codec, &t.joined, t.ordered) {
        if t.packets.windows(2).all(|p| p[0].time <= p[1].time) {
            // Decoding times, or no B pictures.
            return order_mpeg4(input, t, *f);
        }
        let mut scan = Scan::new(*f, &t.private);
        let prefix = t.prefix.clone();
        let read = |input: &mut Input, p: &Packet, n: usize| {
            [&prefix, input.peek(p.pos, n.min(p.size as usize))].concat()
        };
        let first = t.packets[0];
        scan.read(&read(input, &first, 1 << 12));
        refuse(t, scan.refused());
        let last = t.packets.len() - 1;
        for i in 0..last {
            let p = t.packets[i];
            if p.size < 20 && scan.empty(&read(input, &p, 20)) {
                t.packets[i].hidden = true
            }
        }
        return Some(());
    }
    let vp8 = t.codec == Codec::Vp8;
    if !vp8 && t.codec != Codec::Vp9 || t.joined.is_some() || !t.prefix.is_empty() {
        return Some(());
    }
    for (i, p) in t.packets.iter_mut().enumerate() {
        if i % 1024 == 0 {
            index::active()?
        }
        if p.first == 0 {
            p.first = input.peek(p.pos, 1).first().copied().unwrap_or(0)
        }
        if vp8 {
            p.hidden |= p.first & 16 == 0;
            continue;
        }
        let shown = |v: u8| vp9::flags(v) & 8 != 0 || vp9::flags(v) & 2 != 0;
        if p.first >> 6 != 2 || shown(p.first) {
            continue;
        }
        // The last of several frames in a packet is usually shown.
        let n = p.size.min(34);
        let tail = input.peek(p.pos + (p.size - n) as u64, n as usize);
        let sizes = vp9::sizes(tail, p.size as usize).unwrap_or_default();
        let (mut at, mut any) = (p.pos, false);
        for n in sizes.into_iter().filter(|&n| n > 0) {
            let v = input.peek(at, 1).first().copied().unwrap_or(0);
            any |= shown(v);
            at += n as u64
        }
        p.hidden |= !any
    }
    Some(())
}
/// A temporal unit with the sequence header and a key picture can be an
/// entry. Some streams repeat the header before every picture.
fn av1_key(mut b: &[u8]) -> bool {
    let mut header = None;
    while b.len() >= 2 {
        let kind = b[0] >> 3 & 15;
        let mut at = 1 + (b[0] >> 2 & 1) as usize;
        let mut n = b.len();
        if b[0] & 2 != 0 {
            let mut i = 0;
            n = 0;
            loop {
                let Some(&v) = b.get(at) else {
                    return false;
                };
                n |= (v as usize & 127) << (7 * i);
                i += 1;
                at += 1;
                if v & 128 == 0 || i == 5 {
                    break;
                }
            }
        }
        let first = b.get(at).copied();
        match (kind, header) {
            (1, _) => header = Some(first.is_some_and(|v| v & 8 != 0)),
            // Without a header it may belong to a picture before.
            (3 | 6, None) => return false,
            // Reduced headers leave out the type, which is 0 for key pictures.
            (3 | 6, Some(reduced)) => return reduced || first.is_none_or(|v| v >> 5 == 0),
            _ => (),
        }
        b = b.get(at + n..).unwrap_or_default()
    }
    header.is_some()
}
#[test]
fn repeated_av1_headers_are_no_entries() {
    let unit = |frame: u8| [0x12, 0, 0x0a, 2, 0, 0, 0x32, 2, frame, 0];
    assert!(av1_key(&unit(0x10)));
    assert!(!av1_key(&unit(0x20)));
    assert!(!av1_key(&unit(0x10)[6..]));
    let still = [0x0a, 2, 0x18, 0, 0x32, 2, 0xff, 0];
    assert!(av1_key(&still));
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
fn join(mut b: &[u8], size: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len() + 16);
    while b.len() > size {
        let n = number(&b[..size]) as usize;
        let end = (size + n).min(b.len());
        out.extend([0, 0, 1]);
        out.extend_from_slice(&b[size..end]);
        b = &b[end..]
    }
    out
}
/// Whether `b` begins a length-prefixed unit that `codec` could contain.
pub fn plausible(codec: &Codec, b: &[u8]) -> bool {
    if b.len() < 6 {
        return false;
    }
    let n = number(&b[..4]);
    (2..1 << 23).contains(&n)
        && match codec {
            Codec::Avc => {
                b[4] & 128 == 0
                    && matches!(
                        (b[4] & 31, b[4] >> 5),
                        (1..=5, _) | (7 | 8, 1..) | (6 | 9..=12, 0)
                    )
            }
            Codec::Vvc => b[4] == 0 && b[5] & 7 > 0 && matches!(b[5] >> 3, 0..=10 | 12..=25),
            _ => {
                // The second layer is another eye. 62 holds Dolby Vision data.
                b[4] & 129 == 0
                    && b[5] >> 3 < 2
                    && b[5] & 7 > 0
                    && matches!(b[4] >> 1, 0..=9 | 16..=21 | 32..=40 | 62)
            }
        }
}
/// Whether a unit can be a whole picture. Coded data never contains two zero
/// bytes with a small one after them, unlike most other data.
pub fn slice(codec: &Codec, b: &[u8]) -> bool {
    let n = number(&b[..4]) as usize;
    let first = match codec {
        // The first macroblock, a kind that fits and a likely parameter set.
        Codec::Avc => {
            let kinds: &[u8] = match b[4] & 31 {
                // Codes of the slice types I and SI, or of any below ten.
                5 => &[0b011, 0b00101, 0b0001000, 0b0001010],
                1 => &[0b1, 0b010, 0b011, 0b00110, 0b00111, 0b0001000],
                _ => return false,
            };
            let v = b[5] << 1;
            b[5] & 128 != 0
                && kinds.iter().any(|&k| {
                    let n = 2 * (8 - k.leading_zeros()) - 1;
                    v >> (8 - n) == k
                })
        }
        Codec::Vvc => b[4] == 0 && b[5] >> 3 < 11 && b.get(6).is_some_and(|v| v & 128 != 0),
        _ => b[4] >> 1 < 22 && b[5] == 1 && b.get(6).is_some_and(|v| v & 128 != 0),
    };
    first
        && n < 1 << 21
        && !b[4..b.len().min(4 + n)]
            .windows(3)
            .any(|w| w[0] == 0 && w[1] == 0 && w[2] < 3)
}
/// A length-prefixed packet which carries parameter sets of its own.
pub fn parameters(b: &[u8]) -> Option<Track> {
    for codec in [Codec::Avc, Codec::Hevc, Codec::Vvc] {
        let mut s = b;
        let mut found = false;
        let mut whole = true;
        while s.len() >= 6 {
            if !plausible(&codec, s) {
                whole = false;
                break;
            }
            found |= match codec {
                Codec::Avc => s[4] & 31 == 7,
                Codec::Vvc => s[5] >> 3 == 15,
                _ => s[4] >> 1 == 33,
            };
            s = s.get(4 + number(&s[..4]) as usize..).unwrap_or_default()
        }
        if found && whole {
            let mut t = Track::new(codec, "recovered");
            t.nal = 4;
            return Some(t);
        }
    }
    None
}
/// Pictures in media data without an index. This needs parameter sets among
/// the pictures, since those of the index are lost.
pub fn lengths(input: &mut Input, start: u64, end: u64) -> Option<Track> {
    let set = |codec: &Codec, b: &[u8]| {
        plausible(codec, b)
            && match codec {
                Codec::Avc => {
                    b[4] & 31 == 7
                        && number(&b[..4]) < 512
                        && b.get(5)
                            .is_some_and(|p| matches!(p, 66 | 77 | 88 | 100 | 110 | 122 | 244))
                }
                Codec::Vvc => b[4] == 0 && b[5] == 15 << 3 | 1 && number(&b[..4]) < 1024,
                _ => b[4] == 66 && b[5] == 1 && number(&b[..4]) < 1024,
            }
            && b.get(4 + number(&b[..4]) as usize..)
                .is_some_and(|n| n.len() < 6 || plausible(codec, n))
    };
    let mut choice = None;
    for codec in [Codec::Avc, Codec::Hevc, Codec::Vvc] {
        let limit = end.min(start + (64 << 20));
        if let Some(p) = input.find(start, limit, 2048, |b| set(&codec, b))
            && choice.as_ref().is_none_or(|(q, _)| p < *q)
        {
            choice = Some((p, codec))
        }
    }
    let (mut pos, codec) = choice?;
    let mut framer = Framer::new(&codec)?;
    let mut chunks = vec![];
    let mut joined = 0u64;
    // Each unit becomes a piece of a stream with its length prefix.
    while pos + 6 < end {
        index::active()?;
        let head = input.peek(pos, 1 << 13).to_vec();
        if !plausible(&codec, &head) {
            let next = input.find(pos + 1, end, 1 << 13, |b| {
                plausible(&codec, b)
                    && (b
                        .get(4 + number(&b[..4]) as usize..)
                        .is_some_and(|n| n.len() < 6 || plausible(&codec, n))
                        || slice(&codec, b))
            });
            let Some(p) = next else { break };
            // Sound lies between the pictures. More than that is a gap.
            if p - pos > 1 << 17 || input.peek(pos, 4096).iter().all(|&v| v == 0) {
                framer.mark(f64::NAN, true)
            }
            pos = p;
            continue;
        }
        let n = number(&head[..4]);
        if pos + 4 + n > end {
            break;
        }
        // The scanner sees start codes of the same length as the prefix.
        framer.unit(&head[4..head.len().min(4 + n as usize)], n)?;
        chunks.push((joined, pos, 4 + n as u32));
        joined += 4 + n;
        pos += 4 + n
    }
    let mut t = Track::new(codec, "recovered");
    t.nal = 4;
    framer.finish(&mut t, 25.)?;
    t.join(chunks);
    t.packets.iter().any(|p| p.key).then_some(t)
}
#[test]
fn durations_from_headers() {
    let t = Track::new(Codec::Opus, "");
    assert_eq!(length(&t, &[0x78 | 0 << 2]), Some(0.02));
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
