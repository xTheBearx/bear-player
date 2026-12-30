// Ogg with video, sound and OGM headers. Pages are checked and damaged ones
// passed over; the positions they carry give the times after a gap.
use super::{start::Walk, *};
use crate::{details, flac, le, short, theora, vorbis};
#[derive(Clone)]
enum Kind {
    /// Bits that count the pictures since a complete one, and whether
    /// positions begin at zero.
    Theora(usize, bool),
    Vp8,
    Vorbis(std::sync::Arc<vorbis::Decoder>),
    /// Samples to drop at the start.
    Opus(usize),
    Flac,
    /// OGM: samples per unit of the position, and whether it is video.
    Old(bool),
    Text,
    Other,
}
#[derive(Clone)]
struct State {
    serial: usize,
    track: Option<usize>,
    kind: Kind,
    /// Header packets so far and how many there are.
    heads: Vec<Vec<u8>>,
    need: usize,
    sequence: Option<usize>,
    /// Where an unfinished packet begins in the joined stream.
    open: Option<u64>,
    chunks: Vec<(u64, u64, u32)>,
    /// Offset of the first chunk, apart from those of other streams.
    first: u64,
    broken: bool,
    /// First packet without a time.
    pending: usize,
    /// Units before the next packet, if known, and their rate.
    clock: Option<i64>,
    rate: f64,
    /// Seconds before this link of a chain.
    offset: f64,
    before: usize,
    closed: bool,
    /// Reading began in the middle.
    entered: bool,
}
/// Whether the first pages announce video.
pub fn video(head: &[u8]) -> bool {
    let has = |key: &[u8]| head.windows(key.len()).any(|w| w == key);
    has(b"\x80theora") || has(b"OVP80\x01") || has(b"\x01video") || has(b"BBCD\0")
}
/// Header packets joined as in Matroska.
fn join(heads: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![2];
    for h in &heads[..2] {
        out.extend(std::iter::repeat_n(255, h.len() / 255));
        out.push((h.len() % 255) as u8)
    }
    heads.iter().for_each(|h| out.extend_from_slice(h));
    out
}
impl State {
    fn new(first: &[u8]) -> Self {
        let xiph = first.starts_with(b"\x01vorbis") || theora::info(first).is_some();
        let (kind, need) = if xiph {
            (Kind::Other, 3)
        } else if first.starts_with(b"OpusHead") {
            (Kind::Opus(short(first, 10).unwrap_or(0)), 2)
        } else if first.starts_with(b"OVP80") {
            (Kind::Vp8, 1)
        } else if first.starts_with(b"\x7fFLAC") {
            // The number of further headers may be left open.
            (
                Kind::Flac,
                1 + number(first.get(7..9).unwrap_or(&[0])) as usize,
            )
        } else {
            (Kind::Other, 2)
        };
        Self {
            serial: 0,
            track: None,
            kind,
            heads: vec![],
            need,
            sequence: None,
            open: None,
            chunks: vec![],
            first: 0,
            broken: false,
            pending: 0,
            clock: None,
            rate: 1.,
            offset: 0.,
            before: 0,
            closed: false,
            entered: false,
        }
    }
    /// Describe the track once its headers are complete.
    fn describe(&mut self, layout: &mut Layout) -> Option<Track> {
        let first = &self.heads[0];
        let comment = |at: usize, layout: &mut Layout| {
            let mut tags = vec![];
            let body = self.heads.get(1).and_then(|h| h.get(at..));
            details::comment(body.unwrap_or_default(), &mut tags);
            for (k, v) in tags {
                layout.tag(&k, v)
            }
        };
        if let Some(info) = theora::info(first) {
            comment(7, layout);
            let mut t = Track::new(Codec::Theora, "theora");
            t.private = join(&self.heads);
            t.size = info.size;
            t.fps = info.fps;
            self.rate = info.fps;
            self.kind = Kind::Theora(info.shift, info.early);
            return Some(t);
        }
        if first.starts_with(b"\x01vorbis") {
            comment(7, layout);
            let mut t = Track::new(Codec::Vorbis, "vorbis");
            t.private = join(&self.heads);
            let (d, rate) = vorbis::Decoder::private(&t.private)?;
            t.rate = rate as usize;
            t.channels = first[11] as usize;
            self.rate = rate as f64;
            self.kind = Kind::Vorbis(std::sync::Arc::new(d));
            return Some(t);
        }
        if first.starts_with(b"OpusHead") {
            comment(8, layout);
            let mut t = Track::new(Codec::Opus, "opus");
            t.private = first.clone();
            (t.rate, t.channels) = (48000, *first.get(9)? as usize);
            self.rate = 48000.;
            if let Kind::Opus(n) = self.kind {
                t.skip = n as f64 / 48000.
            }
            return Some(t);
        }
        if first.starts_with(b"OVP80") && first.len() >= 26 {
            let get = |at: usize, n: usize| number(&first[at..at + n]) as usize;
            let mut t = Track::new(Codec::Vp8, "OVP80");
            t.size = [get(8, 2), get(10, 2)];
            t.fps = get(18, 4) as f64 / get(22, 4).max(1) as f64;
            self.rate = t.fps;
            return Some(t);
        }
        if first.starts_with(b"\x7fFLAC") {
            comment(4, layout);
            let mut t = Track::new(Codec::Flac, "flac");
            t.private = first.get(17..51)?.to_vec();
            let info = flac::Info::new(&t.private)?;
            t.rate = info.rate;
            t.channels = (t.private[12] >> 1 & 7) as usize + 1;
            self.rate = info.rate as f64;
            return Some(t);
        }
        if let Some(kind) = first.strip_prefix(&[1])
            && first.len() >= 53
            && ["video", "audio", "text"]
                .iter()
                .any(|k| kind.starts_with(k.as_bytes()))
        {
            comment(7, layout);
            layout.format = "OGM";
            let long = |at: usize| {
                let b = first[at..at + 8].try_into().unwrap_or_default();
                u64::from_le_bytes(b) as f64
            };
            let four = &first[9..13];
            let per = long(25).max(1.);
            if kind.starts_with(b"video") {
                let (w, h) = (le(first, 45)?, le(first, 49)?);
                let mut bitmap = vec![0; 40];
                bitmap[4..8].copy_from_slice(&(w as u32).to_le_bytes());
                bitmap[8..12].copy_from_slice(&(h as u32).to_le_bytes());
                bitmap[14] = first[41];
                bitmap[16..20].copy_from_slice(four);
                bitmap.extend_from_slice(&first[53..]);
                let (codec, private) = avi::picture(&bitmap)?;
                let mut t = Track::new(codec, String::from_utf8_lossy(four));
                t.private = private;
                t.bits = first[41] as usize;
                t.size = [w, h];
                t.fps = 1e7 / long(17).max(1.);
                self.rate = t.fps;
                self.kind = Kind::Old(true);
                return Some(t);
            }
            if kind.starts_with(b"text") {
                self.rate = 1e7 / long(17).max(1.);
                self.kind = Kind::Text;
                return Some(Track::new(Codec::Text, "text"));
            }
            // The type is written as hexadecimal digits.
            let tag = u16::from_str_radix(std::str::from_utf8(four).ok()?, 16).ok()?;
            let mut wave = tag.to_le_bytes().to_vec();
            wave.extend_from_slice(first.get(45..47)?);
            wave.extend_from_slice(&(per as u32).to_le_bytes());
            wave.extend_from_slice(first.get(49..53)?);
            wave.extend_from_slice(first.get(47..49)?);
            wave.extend_from_slice(&first[41..43]);
            let extra = first.get(56..).unwrap_or_default();
            wave.extend((extra.len() as u16).to_le_bytes());
            wave.extend_from_slice(extra);
            let (codec, private, pcm) = avi::sound(&wave)?;
            let mut t = Track::new(codec, String::from_utf8_lossy(four));
            (t.private, t.pcm) = (private, pcm);
            t.rate = per as usize;
            t.channels = short(first, 45)?;
            self.rate = per;
            self.kind = Kind::Old(false);
            return Some(t);
        }
        let (name, video) = match first {
            f if f.starts_with(b"BBCD\0") => ("Dirac", true),
            f if f.starts_with(b"Speex   ") => ("Speex", false),
            f if f.starts_with(b"\x80kate") => ("Kate subtitles", false),
            _ => return None,
        };
        let mut t = Track::new(Codec::Other(name.into()), name);
        t.size[0] = video as usize;
        t.channels = (name == "Speex") as usize;
        Some(t)
    }
    /// Units a packet lasts.
    fn length(&mut self, t: &Track, head: &[u8]) -> i64 {
        match &self.kind {
            Kind::Vorbis(d) => {
                let now = head.first().and_then(|&b| d.block(b));
                let now = now.unwrap_or(self.before);
                let n = if self.before > 0 {
                    (self.before + now) / 4
                } else {
                    0
                };
                self.before = now;
                n as i64
            }
            Kind::Theora(..) | Kind::Old(true) => 1,
            // Hidden pictures take no time.
            Kind::Vp8 => head.first().map_or(0, |b| b >> 4 & 1) as i64,
            _ => (frames::length(t, head).unwrap_or(0.) * self.rate).round() as i64,
        }
    }
    /// Give the packets since the last position their times, given the
    /// position after them.
    fn place(&mut self, t: &mut Track, end: Option<i64>, last: bool) {
        let list = &mut t.packets[self.pending..];
        self.pending += list.len();
        let units = |p: &Packet| (p.length as f64 * self.rate).round() as i64;
        let sum: i64 = list.iter().map(units).sum();
        let from = end.map(|e| e - sum);
        // The end of the last packet may be cut off, others follow each other.
        let slack = if t.codec.video() {
            0
        } else {
            self.rate as i64 / 50
        };
        let start = match (self.clock, from) {
            (Some(c), Some(f)) if last || (c - f).abs() <= slack => c,
            // Pictures left out because they repeat the one before.
            (Some(c), Some(f)) if t.codec.video() && f > c => {
                if let Some(p) = list.last_mut() {
                    p.length += ((f - c) as f64 / self.rate) as f32
                }
                c
            }
            (_, Some(f)) if last && self.clock.is_none() => f.max(0),
            (_, Some(f)) => f,
            (c, None) => c.unwrap_or(0),
        };
        let mut at = start;
        for p in list {
            p.time = self.offset + at as f64 / self.rate - t.skip;
            at += units(p)
        }
        self.clock = Some(at);
        if last
            && t.codec.audio()
            && let Some(e) = end.filter(|&e| e < at && e > start)
        {
            t.end = self.offset + e as f64 / self.rate - t.skip
        }
    }
}
/// Reads a file page by page, from any of them on.
#[derive(Clone)]
pub struct Reader {
    layout: Layout,
    states: Vec<State>,
    pos: u64,
    end: u64,
    /// Whether streams begin after pages of others, as links of a chain do.
    begun: bool,
    chained: bool,
    /// Where the links that begin now start, in seconds.
    joint: Option<f64>,
    total: usize,
}
impl Reader {
    pub fn new(input: &Input) -> Self {
        Self {
            layout: Layout::new("Ogg"),
            states: vec![],
            pos: 0,
            end: input.len,
            begun: false,
            chained: false,
            joint: None,
            total: 0,
        }
    }
    fn page(&mut self, input: &mut Input) -> Option<()> {
        let Self {
            layout,
            states,
            pos,
            begun,
            chained,
            joint,
            total,
            ..
        } = self;
        let page = read(input, *pos);
        let Some(page) = page else {
            layout.damaged |= *pos > 0;
            let end = input.len;
            match input.find(*pos + 1, end, 4, |b| b.starts_with(b"OggS")) {
                Some(p) => *pos = p,
                None => *pos = end,
            }
            return Some(());
        };
        let offset = 27 + page[26] as usize;
        let body = *pos + offset as u64;
        *pos += page.len() as u64;
        let id = le(&page, 14)?;
        let first = page[5] & 2 != 0;
        if first && !states.iter().any(|s| s.serial == id && !s.closed) {
            *chained |= *begun;
            if states.len() < 256 {
                let mut s = State::new(&page[offset..]);
                s.serial = id;
                s.first = (states.len() as u64) << 40;
                states.push(s)
            }
        }
        let Some(s) = states.iter_mut().rev().find(|s| s.serial == id) else {
            return Some(());
        };
        let sequence = le(&page, 18)?;
        if s.sequence != Some(sequence) && !std::mem::take(&mut s.entered) {
            s.open = None;
            s.broken = !s.heads.is_empty();
            if s.broken && s.heads.len() == s.need {
                // What came before the gap gets its times from there.
                if let Some(i) = s.track {
                    s.place(&mut layout.tracks[i], None, false)
                }
                s.clock = None;
                s.before = 0;
                layout.damaged = true
            }
        }
        s.sequence = Some(sequence.wrapping_add(1) & 0xffff_ffff);
        let mut base = s.chunks.last().map_or(s.first, |c| c.0 + c.2 as u64);
        s.chunks.push((base, body, (page.len() - offset) as u32));
        // The first packet continues one whose beginning was lost.
        let mut orphan = page[5] & 1 != 0 && s.open.is_none();
        let mut start = if page[5] & 1 != 0 { s.open } else { None }.unwrap_or(base);
        s.open = None;
        let mut fresh = false;
        for (k, &v) in page[27..offset].iter().enumerate() {
            base += v as u64;
            if v == 255 {
                if k + 28 == offset && !orphan {
                    s.open = Some(start)
                }
                continue;
            }
            let n = (base - start) as usize;
            let at = std::mem::replace(&mut start, base);
            if std::mem::take(&mut orphan) || n > 64 << 20 {
                continue;
            }
            let load = |input: &mut Input, n: usize, chunks: &mut Vec<_>| {
                let joined = Joined::Chunks(std::mem::take(chunks));
                let data = joined.read(input, at, n);
                if let Joined::Chunks(c) = joined {
                    *chunks = c
                }
                data
            };
            if s.heads.len() < s.need {
                let head = load(input, n, &mut s.chunks)?;
                s.heads.push(head);
                if s.heads.len() == s.need {
                    let Some(mut t) = s.describe(layout) else {
                        s.need = 0;
                        continue;
                    };
                    // A chain goes on with the same kind of stream.
                    let old = |o: &Track| {
                        o.codec == t.codec && (t.codec.video() || o.private == t.private)
                    };
                    if !*chained {
                        s.track = Some(layout.tracks.len());
                        t.id = id;
                        layout.tracks.push(t)
                    } else if let Some(i) = layout.tracks.iter().position(old) {
                        let o = &mut layout.tracks[i];
                        if o.private != t.private {
                            o.changes.push((o.packets.len(), t.private))
                        }
                        s.track = Some(i);
                        s.pending = o.packets.len()
                    } else {
                        layout.damaged = true
                    }
                }
                continue;
            }
            let Some(i) = s.track else { continue };
            *total += 1;
            if *total > COUNT {
                return None;
            }
            let head = load(input, n.min(16), &mut s.chunks)?;
            let t = &mut layout.tracks[i];
            let skip = match (&s.kind, head.first()) {
                (Kind::Theora(..), Some(b)) => b & 128 != 0,
                (Kind::Vp8, _) => head.starts_with(b"OVP80"),
                (Kind::Flac, b) => b != Some(&255),
                (Kind::Vorbis(_), b) => b.is_none_or(|b| b & 1 != 0),
                (Kind::Other, _) | (_, None) => true,
                (Kind::Old(_) | Kind::Text, Some(b)) => b & 1 != 0,
                _ => false,
            };
            // A packet without data repeats the last picture.
            if skip && !(n == 0 && matches!(s.kind, Kind::Theora(..))) {
                continue;
            }
            fresh = true;
            let mut p = Packet::new(at, n, f64::NAN);
            p.first = head.first().copied().unwrap_or(0);
            p.broken = std::mem::take(&mut s.broken);
            p.key = t.codec.audio() || t.codec.intra();
            let mut units = 0;
            match s.kind {
                Kind::Theora(..) => p.key = theora::key(&head, false),
                Kind::Vp8 => p.key = p.first & 1 == 0,
                Kind::Old(_) | Kind::Text => {
                    // A byte of flags and the length of the packet precede it.
                    let k = (p.first >> 6 | (p.first & 2) << 1) as usize;
                    p.key |= p.first & 8 != 0;
                    let len = head.get(1..1 + k).unwrap_or_default();
                    units = len.iter().rev().fold(0, |n, &v| n << 8 | v as i64);
                    p.pos += 1 + k as u64;
                    p.size = p.size.saturating_sub(1 + k as u32)
                }
                _ => (),
            }
            if units == 0 {
                units = s.length(t, &head)
            }
            p.length = (units as f64 / s.rate) as f32;
            t.packets.push(p)
        }
        let granule = i64::from_le_bytes(page[6..14].try_into().ok()?);
        let last = page[5] & 4 != 0;
        s.closed |= last;
        if let Some(i) = s.track
            && s.heads.len() == s.need
        {
            let t = &mut layout.tracks[i];
            let end = match s.kind {
                Kind::Theora(shift, early) => {
                    (granule >> shift) + (granule & ((1 << shift) - 1)) + early as i64
                }
                Kind::Vp8 => granule >> 32,
                _ => granule,
            };
            // Old files number the packet that begins, new ones what ended.
            let end = match s.kind {
                Kind::Old(true) => end + 1,
                Kind::Old(false) | Kind::Text => {
                    end + t.packets[s.pending..]
                        .last()
                        .map_or(0, |p| (p.length as f64 * s.rate) as i64)
                }
                _ => end,
            };
            if fresh && granule >= 0 {
                s.place(t, Some(end), last)
            }
            if last {
                s.place(t, None, false)
            }
        }
        if !first {
            *begun = true;
            *joint = None
        } else if *chained {
            // A chain begins where everything before it ended.
            let end = layout
                .tracks
                .iter()
                .flat_map(|t| t.packets.last().map(|p| (t, p)));
            let end = end.map(|(t, p)| (p.time + p.length as f64).min(t.end));
            let end = end.filter(|e| e.is_finite()).fold(0., f64::max);
            let end = *joint.get_or_insert(end);
            for t in &mut layout.tracks {
                t.end = f64::INFINITY
            }
            for s in states.iter_mut().filter(|s| s.heads.len() < s.need) {
                s.offset = end
            }
        }
        Some(())
    }
    fn finish(self, input: &mut Input) -> Option<Layout> {
        let Self {
            mut layout,
            mut states,
            ..
        } = self;
        let mut chunks: Vec<Vec<(u64, u64, u32)>> = vec![vec![]; layout.tracks.len()];
        for s in &mut states {
            let Some(i) = s.track else { continue };
            let t = &mut layout.tracks[i];
            if s.pending < t.packets.len() && !s.closed {
                s.place(t, None, false)
            }
            chunks[i].append(&mut s.chunks)
        }
        for (t, chunks) in layout.tracks.iter_mut().zip(chunks) {
            if t.codec.text() {
                let joined = Joined::Chunks(chunks);
                for p in std::mem::take(&mut t.packets) {
                    let text = joined.read(input, p.pos, p.size as usize)?;
                    let text = String::from_utf8_lossy(&text);
                    let text = text.trim_matches(['\0', ' ', '\r', '\n']);
                    if !text.is_empty() {
                        let end = p.time + p.length as f64;
                        t.cues.push((p.time, end, text.to_owned()))
                    }
                }
            } else {
                t.joined = Some(Joined::Chunks(chunks))
            }
        }
        (!layout.tracks.is_empty()).then_some(layout)
    }
}
impl Walk for Reader {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        if self.pos + 27 > self.end {
            return Some(false);
        }
        self.page(input)?;
        Some(true)
    }
    fn last(&self) -> f64 {
        let clocks = self.states.iter().filter(|s| s.track.is_some());
        let clocks = clocks.filter_map(|s| Some(s.offset + s.clock? as f64 / s.rate));
        clocks.fold(f64::NAN, f64::max)
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn steady(&self) -> bool {
        !self.chained
    }
    fn layout(&self, input: &mut Input) -> Option<Layout> {
        self.clone().finish(input)
    }
    fn enter(&self, input: &mut Input, mut pos: u64) -> Option<Box<dyn Walk>> {
        if pos == 0 {
            return Some(Box::new(Self::new(input)));
        }
        loop {
            pos = input.find(pos, self.end, 4, |b| b.starts_with(b"OggS"))?;
            if read(input, pos).is_some() {
                break;
            }
            pos += 1
        }
        let mut new = self.clone();
        new.pos = pos;
        new.layout.damaged = false;
        for t in &mut new.layout.tracks {
            t.packets.clear();
            t.changes.clear();
            t.end = f64::INFINITY
        }
        for s in &mut new.states {
            s.entered = true;
            s.chunks.clear();
            (s.sequence, s.open, s.clock) = (None, None, None);
            (s.broken, s.closed) = (false, false);
            (s.pending, s.before) = (0, 0)
        }
        Some(Box::new(new))
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish(input)
}
/// A complete page whose checksum is right.
fn read(input: &mut Input, pos: u64) -> Option<Vec<u8>> {
    let head = input.get(pos, 27)?;
    if !head.starts_with(b"OggS\0") {
        return None;
    }
    let count = head[26] as usize;
    let sizes = &input.get(pos, 27 + count)?[27..];
    let size = 27 + count + sizes.iter().map(|&v| v as usize).sum::<usize>();
    let page = input.get(pos, size)?.to_vec();
    (vorbis::sum(&page) == le(&page, 22)? as u32).then_some(page)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn page(serial: u32, number: u32, flags: u8, granule: i64, packets: &[&[u8]]) -> Vec<u8> {
        let mut p = b"OggS\0".to_vec();
        p.push(flags);
        p.extend(granule.to_le_bytes());
        p.extend(serial.to_le_bytes());
        p.extend(number.to_le_bytes());
        p.extend([0; 4]);
        let mut sizes = vec![];
        for b in packets {
            sizes.extend(std::iter::repeat_n(255, b.len() / 255));
            sizes.push((b.len() % 255) as u8)
        }
        p.push(sizes.len() as u8);
        p.extend(sizes);
        packets.iter().for_each(|b| p.extend_from_slice(b));
        let sum = vorbis::sum(&p);
        p[22..26].copy_from_slice(&sum.to_le_bytes());
        p
    }
    fn open(data: Vec<u8>) -> Layout {
        parse(&mut Input::new(Box::new(std::io::Cursor::new(data))).unwrap()).unwrap()
    }
    fn times(t: &Track) -> Vec<f64> {
        let times = t.packets.iter().map(|p| (p.time * 1000.).round() / 1000.);
        times.collect()
    }
    #[test]
    fn old_headers() {
        let mut video = b"\x01video\0\0\0MJPG".to_vec();
        video.extend(56u32.to_le_bytes());
        video.extend(400_000u64.to_le_bytes());
        video.extend(1u64.to_le_bytes());
        video.extend([0; 8]);
        video.extend([24, 0, 0, 0]);
        video.extend(320u32.to_le_bytes());
        video.extend(240u32.to_le_bytes());
        let mut text = b"\x01text\0\0\0\0\0\0\0\0".to_vec();
        text.extend(56u32.to_le_bytes());
        text.extend(10_000u64.to_le_bytes());
        text.extend(1u64.to_le_bytes());
        text.extend([0; 20]);
        let note = b"\x03vorbis\0\0\0\0\0\0\0\0\x01";
        let file = [
            page(1, 0, 2, 0, &[&video]),
            page(2, 0, 2, 0, &[&text]),
            page(1, 1, 0, 0, &[note]),
            page(2, 1, 0, 0, &[note]),
            page(1, 2, 0, 1, &[b"\x08one", b"\0second"]),
            page(2, 2, 0, 500, &[b"\x40\xc8Hello\0"]),
            page(1, 3, 4, 2, &[b"\0last"]),
        ];
        let l = open(file.concat());
        assert_eq!((l.format, l.tracks.len()), ("OGM", 2));
        let t = &l.tracks[0];
        assert_eq!(
            (t.codec.clone(), t.size, t.fps),
            (Codec::Jpeg, [320, 240], 25.)
        );
        assert_eq!(times(t), [0., 0.04, 0.08]);
        assert_eq!(t.packets[1].size, 6);
        let c = &l.tracks[1].cues[0];
        assert!(c.0 == 0.5 && (c.1 - 0.7).abs() < 1e-6 && c.2 == "Hello");
    }
    #[test]
    fn chains_and_gaps() {
        let file = crate::codec_tests::fixture(include_str!("../../tests/fixtures/theora.ogv.b64"));
        let whole = open(file.clone());
        let first = times(&whole.tracks[0]);
        assert_eq!(first, [0., 0.1, 0.3, 0.4, 0.5, 0.7, 0.8, 0.9, 1.1]);
        assert!(whole.tracks[1].end < 1.3 && !whole.damaged);
        // The same file again behind the first one.
        let two = open([&file[..], &file[..]].concat());
        assert_eq!((two.tracks.len(), two.damaged), (2, false));
        let t = times(&two.tracks[0]);
        assert_eq!((t.len(), t[9], t[17]), (18, 1.2, 2.3));
        assert_eq!(
            two.tracks[1].packets.len(),
            2 * whole.tracks[1].packets.len()
        );
        // A damaged page leaves the times of the others as they are.
        let mut starts: Vec<usize> = (0..file.len() - 4)
            .filter(|&i| file[i..].starts_with(b"OggS"))
            .collect();
        starts.push(file.len());
        for w in starts[4..].windows(2) {
            let mut bad = file.clone();
            bad[(w[0] + w[1]) / 2] ^= 1;
            let l = open(bad);
            assert!(l.damaged);
            // Positions tell where a picture ends. One that stands for two may
            // thus begin a little late behind a gap.
            let near = |t: &f64| first.iter().any(|f| (-0.001..0.101).contains(&(t - f)));
            assert!(times(&l.tracks[0]).iter().all(near));
            let sound = times(&whole.tracks[1]);
            // The last page may leave out the end of its last packet.
            let near = |t: &f64| sound.iter().any(|f| (t - f).abs() < 0.012);
            assert!(times(&l.tracks[1]).iter().all(near));
        }
    }
}
