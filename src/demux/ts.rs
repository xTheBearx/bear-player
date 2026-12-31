// H.222.0 / ISO 13818-1 transport and program streams. Lost packets end the
// piece of data they belong to, and the streams go on after them.
use super::{start::Walk, *};
use crate::mix;
fn word(b: &[u8], p: usize) -> Option<usize> {
    Some(number(b.get(p..p + 2)?) as usize)
}
fn clock(b: &[u8]) -> Option<i64> {
    let b = b.get(..5)?;
    if b[0] & b[2] & b[4] & 1 == 0 {
        return None;
    }
    let high = (b[0] >> 1 & 7) as i64;
    Some(high << 30 | (word(b, 1)? >> 1 << 15) as i64 | (word(b, 3)? >> 1) as i64)
}
/// Distance between sync bytes: 188, 192 with a time code, or 204. They are
/// searched in the whole file if its start is `lost`.
pub fn step(input: &mut Input, lost: bool) -> Option<usize> {
    let limit = if lost { input.len } else { 1 << 16 };
    let len = input.len;
    [188, 192, 204].into_iter().find(|&step| {
        let count = 5.min(len as usize / step);
        count >= 2
            && input
                .find(0, limit, 5 * 204, |b| {
                    b[0] == 71 && (0..count).all(|i| b.get(i * step) == Some(&71))
                })
                .is_some()
    })
}
/// Collect a table section over several packets.
#[derive(Default)]
struct Psi(Vec<u8>);
impl Psi {
    fn push(&mut self, mut data: &[u8], start: bool) -> Option<Vec<u8>> {
        if start {
            data = data.get(1 + *data.first()? as usize..)?;
            self.0.clear();
        } else if self.0.is_empty() {
            return None;
        }
        self.0.extend_from_slice(data);
        let n = 3 + (word(&self.0, 1)? & 4095);
        if !(12..=4096).contains(&n) {
            self.0.clear();
            return None;
        }
        if self.0.len() < n {
            return None;
        }
        let mut section = std::mem::take(&mut self.0);
        section.truncate(n);
        let mut crc = !0u32;
        for &v in &section {
            crc ^= (v as u32) << 24;
            for _ in 0..8 {
                crc = (crc << 1) ^ if crc >> 31 != 0 { 0x04c11db7 } else { 0 };
            }
        }
        section.truncate(n - 4);
        (crc == 0).then_some(section)
    }
}
/// Fields of one transport packet: identifier, start flag, counter, payload.
struct Cell<'a> {
    pid: usize,
    start: bool,
    count: u8,
    scrambled: bool,
    data: &'a [u8],
}
fn cell(p: &[u8]) -> Option<Cell<'_>> {
    if p.len() < 188 || p[0] != 71 {
        return None;
    }
    let from = match p[3] >> 4 & 3 {
        1 => 4,
        3 => 5 + p[4] as usize,
        _ => 188,
    };
    Some(Cell {
        pid: word(p, 1)? & 8191,
        // A packet marked as faulty carries nothing dependable.
        start: p[1] & 64 != 0,
        count: p[3] & 15,
        scrambled: p[3] & 192 != 0,
        data: if p[1] & 128 != 0 {
            &[]
        } else {
            p.get(from..188).unwrap_or_default()
        },
    })
}
/// Read part of the payload of one stream, starting at its packet at `pos`.
pub fn collect(
    input: &mut Input,
    pid: usize,
    step: usize,
    mut pos: u64,
    mut skip: usize,
    mut want: usize,
    out: &mut Vec<u8>,
) -> Option<()> {
    let mut last = None;
    while want > 0 {
        let c = cell(input.get(pos, 188)?)?;
        pos += step as u64;
        if c.pid != pid || c.data.is_empty() || last.replace(c.count) == Some(c.count) {
            continue;
        }
        let from = skip.min(c.data.len());
        let n = (c.data.len() - from).min(want);
        out.extend_from_slice(&c.data[from..from + n]);
        skip -= from;
        want -= n
    }
    Some(())
}
/// Length and time stamps of a packetised stream header. `None` asks for
/// more data, a length of zero reports an unusable header.
fn header(b: &[u8]) -> Option<(usize, Option<i64>, Option<i64>)> {
    if b.len() < 9 {
        return None;
    }
    let bad = Some((0, None, None));
    if b[..3] != [0, 0, 1] {
        return bad;
    }
    if b[6] & 0xc0 == 0x80 {
        let n = 9 + b[8] as usize;
        if b.len() < n {
            return None;
        }
        let pts = (b[7] & 128 != 0).then(|| clock(&b[9..n])).flatten();
        let dts = (b[7] & 192 == 192).then(|| clock(b.get(14..n)?)).flatten();
        return Some((n, pts, dts));
    }
    // ISO 11172-1 stuffing and an optional buffer size.
    let mut i = 6;
    while *b.get(i)? == 255 {
        i += 1;
        if i > 22 {
            return bad;
        }
    }
    if b[i] & 192 == 64 {
        i += 2
    }
    match *b.get(i)? {
        0x20..=0x2f => (b.len() >= i + 5).then(|| (i + 5, clock(&b[i..]), None)),
        0x30..=0x3f => (b.len() >= i + 10).then(|| (i + 10, clock(&b[i..]), clock(&b[i + 5..]))),
        _ => Some((i + 1, None, None)),
    }
}
/// Joins time stamps which wrap or restart into one running clock.
#[derive(Clone, Default)]
struct Clock {
    /// The first time stamp of the file.
    first: Option<i64>,
    last: Option<i64>,
    offset: i64,
    before: i64,
}
impl Clock {
    const LIMIT: i64 = 10 * 90000;
    /// The same clock for another place in the file.
    fn enter(&self) -> Self {
        Self {
            first: self.first,
            ..Default::default()
        }
    }
    /// It has not been set anew, only passed its limit.
    fn steady(&self) -> bool {
        self.offset % (1 << 33) == 0
    }
    fn seconds(&self) -> f64 {
        self.last.map_or(f64::NAN, |t| t as f64 / 90000.)
    }
    /// Corrected time, given a decoding time to compare and whether data was
    /// lost, in which case a leap forward is real.
    fn at(&mut self, pts: i64, dts: Option<i64>, lost: bool) -> f64 {
        const WRAP: i64 = 1 << 33;
        let near = |d: i64| (d + WRAP / 2).rem_euclid(WRAP) - WRAP / 2;
        let base = dts.unwrap_or(pts);
        let Some(last) = self.last else {
            // It cannot be before the first one, but for a little disorder.
            let least = *self.first.get_or_insert(base) - Self::LIMIT;
            let time = least + (base - least).rem_euclid(WRAP);
            self.offset = time - base;
            self.before = self.offset;
            self.last = Some(time);
            return (time + near(pts - base)) as f64 / 90000.;
        };
        let mut step = near(base + self.offset - last);
        if step.abs() > Self::LIMIT && !(lost && step > 0) {
            // Another stream may already have moved to the new clock.
            let old = near(base + self.before - last);
            if old.abs() <= Self::LIMIT {
                step = old
            } else {
                self.before = self.offset;
                self.offset = last - base + 3600;
                step = 3600
            }
        }
        let time = last + step;
        self.last = Some(last.max(time));
        (time + near(pts - base)) as f64 / 90000.
    }
}
enum Sink {
    Video(Box<frames::Framer>),
    Audio(Box<frames::Splitter>),
    /// One packet for each packetised unit.
    Whole(Vec<Packet>),
    None,
}
struct Stream {
    id: usize,
    track: Track,
    sink: Sink,
    /// Offset in the joined stream, place in the file, bytes to skip there.
    entries: Vec<(u64, u64, u32)>,
    length: u64,
    /// Start of a header that is not complete yet.
    head: Option<(u64, Vec<u8>)>,
    count: Option<u8>,
    /// Payload can be used: a unit has begun and nothing was lost since.
    open: bool,
    lost: bool,
    left: Option<usize>,
    scrambled: usize,
}
impl Stream {
    fn new(id: usize, mut track: Track) -> Self {
        track.id = id;
        let sink = match &track.codec {
            Codec::Avc
            | Codec::Hevc
            | Codec::Vvc
            | Codec::Mpeg
            | Codec::Mpeg4(Flavour::Mpeg4(_)) => {
                frames::Framer::new(&track.codec).map_or(Sink::None, |f| Sink::Video(Box::new(f)))
            }
            Codec::Aac | Codec::Mpa | Codec::Dolby | Codec::Dts | Codec::Opus => {
                Sink::Audio(Box::new(frames::Splitter::new(&track.codec, false)))
            }
            Codec::Vc1 | Codec::Pcm => Sink::Whole(vec![]),
            _ => Sink::None,
        };
        Self {
            id,
            track,
            sink,
            entries: vec![],
            length: 0,
            head: None,
            count: None,
            open: false,
            lost: false,
            left: None,
            scrambled: 0,
        }
    }
    /// What is known by now, to be finished apart.
    fn part(&self) -> Self {
        Self {
            sink: match &self.sink {
                Sink::Video(f) => Sink::Video(Box::new(f.part())),
                Sink::Audio(s) => Sink::Audio(s.clone()),
                Sink::Whole(p) => Sink::Whole(p.clone()),
                Sink::None => Sink::None,
            },
            entries: self.entries.clone(),
            length: self.length,
            scrambled: self.scrambled,
            ..Self::new(self.id, self.track.clone())
        }
    }
    /// The same stream from another place.
    fn enter(&self) -> Self {
        Self::new(self.id, self.track.clone())
    }
    /// The file ends here.
    fn flush(&mut self) -> Option<()> {
        match &mut self.sink {
            Sink::Video(f) => f.flush()?,
            Sink::Audio(s) => s.flush(),
            _ => (),
        }
        Some(())
    }
    fn begin(&mut self, pos: u64, skip: usize, time: f64) {
        self.entries.push((self.length, pos, skip as u32));
        let lost = std::mem::take(&mut self.lost);
        match &mut self.sink {
            Sink::Video(f) => f.mark(time, lost),
            Sink::Audio(s) => s.mark(time, lost),
            Sink::Whole(p) => {
                let mut packet = Packet::new(self.length, 0, time);
                packet.broken = lost;
                p.push(packet)
            }
            Sink::None => (),
        }
        self.open = true
    }
    fn push(&mut self, data: &[u8]) -> Option<()> {
        let n = self.left.unwrap_or(usize::MAX).min(data.len());
        if let Some(l) = &mut self.left {
            *l -= n
        }
        let data = &data[..n];
        self.length += n as u64;
        match &mut self.sink {
            Sink::Video(f) => f.push(data)?,
            Sink::Audio(s) => s.push(data)?,
            Sink::Whole(p) => {
                if let Some(p) = p.last_mut() {
                    if p.size == 0 {
                        // An entry point stands in front of every picture
                        // that needs no other.
                        let code = |w: &[u8]| w[..3] == [0, 0, 1] && matches!(w[3], 14 | 15);
                        p.key =
                            self.track.codec != Codec::Vc1 || data.windows(4).take(64).any(code);
                        if self.track.codec == Codec::Vc1
                            && self.track.private.is_empty()
                            && data.windows(4).take(64).any(|w| w == [0, 0, 1, 15])
                        {
                            let end = data.windows(4).position(|w| w == [0, 0, 1, 13]);
                            self.track.private = data[..end.unwrap_or(data.len())].to_vec()
                        }
                    }
                    p.size += n as u32
                }
            }
            Sink::None => (),
        }
        Some(())
    }
    fn finish(mut self, joined: impl Fn(Vec<(u64, u64, u32)>, u64) -> Joined) -> Track {
        let mut t = self.track;
        let done = match self.sink {
            Sink::Video(f) => f.finish(&mut t, 25.).is_some(),
            Sink::Audio(s) => s.finish(&mut t).is_some(),
            Sink::Whole(mut p) => {
                p.retain(|p| p.size > 0);
                if let Some(f) = &t.pcm {
                    for p in &mut p {
                        p.length = (p.size as usize / f.stride * f.unit) as f32 / f.rate as f32
                    }
                }
                t.packets = p;
                true
            }
            Sink::None => true,
        };
        if !done {
            t.packets.clear()
        }
        if self.scrambled > 64 && t.packets.is_empty() {
            t.codec = Codec::Other(format!("Encrypted ({})", t.codec.name()))
        }
        t.joined = Some(joined(std::mem::take(&mut self.entries), self.length));
        t
    }
}
/// Codec and language of a stream listed in a program map.
fn describe(kind: u8, mut desc: &[u8], bluray: bool) -> Track {
    let name = |s: &str| Codec::Other(s.into());
    let mut language = String::new();
    let mut speakers = 2;
    let mut codec = match kind {
        1 | 2 => Codec::Mpeg,
        3 | 4 => Codec::Mpa,
        0x0f | 0x11 => Codec::Aac,
        0x1b => Codec::Avc,
        0x24 => Codec::Hevc,
        0x33 => Codec::Vvc,
        0xea => Codec::Vc1,
        0x81 | 0x84 | 0x87 | 0xa1 | 0xc1 | 0xc2 => Codec::Dolby,
        0x80 if bluray => name("Blu-ray PCM"),
        0x80 => Codec::Mpeg,
        0x82 | 0x85 | 0x86 | 0x8a | 0xa2 => Codec::Dts,
        0x83 => name("Dolby TrueHD"),
        0x10 => Codec::Mpeg4(Flavour::Mpeg4([0; 4])),
        0x90 | 0x91 => name("Blu-ray subtitles"),
        _ => name("Data"),
    };
    while desc.len() >= 2 {
        let n = desc[1] as usize;
        let Some(body) = desc.get(2..2 + n) else {
            break;
        };
        match (desc[0], body.get(..4)) {
            (0x0a, _) if n >= 3 => {
                language = String::from_utf8_lossy(&body[..3]).to_ascii_lowercase()
            }
            _ if kind != 6 => (),
            (0x7f, _) if n >= 2 && body[0] == 0x80 => speakers = body[1] as usize,
            (0x6a | 0x7a, _) | (5, Some(b"AC-3" | b"EAC3")) => codec = Codec::Dolby,
            (5, Some(b"HEVC")) => codec = Codec::Hevc,
            (5, Some(b"VVC ")) => codec = Codec::Vvc,
            (5, Some(b"VC-1")) => codec = Codec::Vc1,
            (5, Some(b"Opus")) => codec = Codec::Opus,
            (5, Some(b"AV01")) => codec = name("AV1 in MPEG-TS"),
            (5, Some(b"BSSD")) => codec = name("SMPTE 302M"),
            (0x7b, _) | (5, Some(b"DTS1" | b"DTS2" | b"DTS3")) => codec = Codec::Dts,
            (0x56, _) => codec = name("Teletext"),
            (0x59, _) => codec = name("DVB subtitles"),
            _ => (),
        }
        desc = &desc[2 + n..]
    }
    let mut t = Track::new(codec, format!("{kind:#04x}"));
    if t.codec == Codec::Opus {
        t.channels = speakers.max(2);
        match crate::opus::head(speakers) {
            Some(b) => t.private = b,
            None => t.codec = name("Opus with an unusual channel layout"),
        }
    }
    t.language = language;
    t
}
/// Stream identifiers and tracks of the first program with pictures.
fn programs(input: &mut Input, step: usize) -> Option<Vec<(usize, Track)>> {
    let mut tables: std::collections::HashMap<usize, Psi> = Default::default();
    let mut maps: Vec<usize> = vec![];
    let mut choice: Option<Vec<(usize, Track)>> = None;
    let mut seen = vec![];
    let mut pos = 0;
    let mut read = 0u64;
    while pos + 188 <= input.len && read < 64 << 20 {
        if read.is_multiple_of(1 << 20) {
            index::active()?
        }
        let Some(c) = cell(input.peek(pos, 188)) else {
            pos = resync(input, pos, step)?;
            continue;
        };
        pos += step as u64;
        read += 188;
        // Without the first table any stream may hold a program map.
        if c.pid == 8191
            || c.data.is_empty()
            || !maps.is_empty() && c.pid != 0 && !maps.contains(&c.pid)
        {
            continue;
        }
        if c.start && c.data.starts_with(&[0, 0, 1]) {
            continue;
        }
        let Some(b) = tables.entry(c.pid).or_default().push(c.data, c.start) else {
            continue;
        };
        if c.pid == 0 && b[0] == 0 {
            for pair in b.get(8..).unwrap_or_default().as_chunks::<4>().0 {
                let pid = word(pair, 2)? & 8191;
                if word(pair, 0) != Some(0) && !maps.contains(&pid) {
                    maps.push(pid)
                }
            }
        } else if b[0] == 2 && b.len() >= 12 {
            if seen.contains(&c.pid) {
                // Every program has been looked at once.
                if maps.iter().all(|p| seen.contains(p)) {
                    break;
                }
                continue;
            }
            seen.push(c.pid);
            let mut i = 12 + (word(&b, 10)? & 4095);
            let bluray = b.windows(4).any(|w| w == b"HDMV");
            let mut list = vec![];
            while i + 5 <= b.len() {
                let next = i + 5 + (word(&b, i + 3)? & 4095);
                let desc = b.get(i + 5..next.min(b.len()))?;
                list.push((word(&b, i + 1)? & 8191, describe(b[i], desc, bluray)));
                i = next
            }
            let video = |l: &[(usize, Track)]| l.iter().any(|t| t.1.codec.video());
            if video(&list) {
                return Some(list);
            }
            if choice.is_none() && list.iter().any(|t| t.1.codec.audio()) {
                choice = Some(list)
            }
        }
    }
    Some(choice.unwrap_or_default())
}
fn resync(input: &mut Input, pos: u64, step: usize) -> Option<u64> {
    let end = input.len;
    let next = input.find(pos + 1, end, 5 * 204, |b| {
        b[0] == 71 && (1..4).all(|i| b.get(i * step).is_none_or(|&v| v == 71))
    });
    Some(next.unwrap_or(end))
}
/// Codec of a stream that nothing describes.
fn guess(id: u8, b: &[u8]) -> Option<Track> {
    let codec = match id {
        0xe0..=0xef | 0xfd => {
            // Data from the middle of a picture says little. Wait for a
            // header that only one codec has.
            let codes = b.windows(5).filter(|w| w[..3] == [0, 0, 1]);
            let codes: Vec<_> = codes.map(|w| (w[3], w[4])).collect();
            // Rows of MPEG-2 count up and pass the codes of other codecs.
            let rows = |w: &[(u8, u8)]| {
                w[1].0 == w[0].0.wrapping_add(1)
                    && w[1].0 < 0xb0
                    && !matches!(w[0].0, 0x27 | 0x47 | 0x67)
            };
            if codes.windows(2).any(rows) {
                return Some(Track::new(Codec::Mpeg, format!("{id:#04x}")));
            }
            codes.into_iter().find_map(|c| {
                Some(match c {
                    (0xb0 | 0xb6 | 0x20..=0x26, _) => Codec::Mpeg4(Flavour::Mpeg4([0; 4])),
                    (0, 0x71 | 0x79 | 0x81 | 0xa1) => Codec::Vvc,
                    (0xb3 | 0xb5 | 0xb8 | 0, _) => Codec::Mpeg,
                    (0x0f, 0xc0..) => Codec::Vc1,
                    (0x0d, _) if id == 0xfd => Codec::Vc1,
                    (0x40 | 0x42 | 0x44 | 0x46, 1) => Codec::Hevc,
                    (0x67 | 0x27 | 0x47 | 0x68 | 0x28 | 0x48, _) => Codec::Avc,
                    (9, v) if v & 31 == 16 => Codec::Avc,
                    _ => return None,
                })
            })?
        }
        0xc0..=0xdf if crate::aac::header(b).is_some() => Codec::Aac,
        0xc0..=0xdf => Codec::Mpa,
        0xbd if b.starts_with(&[0x0b, 0x77]) => Codec::Dolby,
        0xbd if crate::dts::sync(b).is_some() => Codec::Dts,
        _ => return None,
    };
    Some(Track::new(codec, format!("{id:#04x}")))
}
/// Reads a transport stream packet by packet, from any place on.
pub struct Transport {
    layout: Layout,
    step: usize,
    pos: u64,
    end: u64,
    streams: Vec<Stream>,
    /// No table lists the streams.
    blind: bool,
    clock: Clock,
    /// Place of each identifier among the streams.
    map: Vec<u16>,
    ended: bool,
}
impl Transport {
    pub fn new(input: &mut Input, step: usize) -> Option<Self> {
        let mut layout = Layout::new(if step == 192 {
            "MPEG-TS (M2TS)"
        } else {
            "MPEG-TS"
        });
        layout.lead = false;
        let streams: Vec<Stream> = programs(input, step)?
            .into_iter()
            .map(|(pid, t)| Stream::new(pid, t))
            .collect();
        let mut map = vec![u16::MAX; 8192];
        for (i, s) in streams.iter().enumerate().rev() {
            map[s.id] = i as u16
        }
        Some(Self {
            layout,
            step,
            // A time code may come first.
            pos: Self::search(input, 0, step)
                .filter(|&p| p < step as u64)
                .unwrap_or(0),
            end: input.len,
            blind: streams.is_empty(),
            streams,
            clock: Clock::default(),
            map,
            ended: false,
        })
    }
    /// Not every byte with the value of a sync byte is one.
    fn search(input: &mut Input, pos: u64, step: usize) -> Option<u64> {
        input.find(pos, input.len, 5 * 204, |b| {
            (0..5).all(|i| b.get(i * step).is_none_or(|&v| v == 71))
        })
    }
    fn packet(&mut self, input: &mut Input) -> Option<()> {
        let b = input.peek(self.pos, 188);
        if b.len() < 188 || b[0] != 71 {
            self.pos = resync(input, self.pos, self.step)?;
            if self.pos + 188 > self.end {
                return Some(());
            }
            // Trailing or leading zeros alone are no loss.
            self.layout.damaged = true;
            for s in &mut self.streams {
                s.lost |= s.length > 0;
                s.open = false;
                s.head = None;
                s.count = None
            }
            return Some(());
        }
        let mut packet = [0; 188];
        packet.copy_from_slice(b);
        let here = self.pos;
        self.pos += self.step as u64;
        let c = cell(&packet)?;
        if self.map[c.pid] == u16::MAX {
            if self.blind
                && c.start
                && self.streams.len() < 32
                && let Some((n, ..)) = header(c.data)
                && let Some(t) = guess(c.data[3], &c.data[n..])
            {
                self.map[c.pid] = self.streams.len() as u16;
                self.streams.push(Stream::new(c.pid, t))
            } else {
                return Some(());
            }
        }
        let s = &mut self.streams[self.map[c.pid] as usize];
        if matches!(s.sink, Sink::None) || c.data.is_empty() {
            return Some(());
        }
        if c.scrambled {
            s.scrambled += 1;
            return Some(());
        }
        if let Some(last) = s.count.replace(c.count) {
            if last == c.count {
                return Some(());
            }
            if c.count != (last + 1) & 15 {
                self.layout.damaged = true;
                s.lost = true;
                s.head = None;
                if s.open {
                    // Later payload is still useful to a decoder.
                    s.begin(here, 0, f64::NAN)
                }
            }
        }
        if c.start {
            s.open = false;
            s.head = Some((here, vec![]))
        }
        let mut data = c.data;
        let gathered;
        if let Some((_, head)) = &mut s.head {
            head.extend_from_slice(data);
            let Some((n, pts, dts)) = header(head) else {
                if head.len() > 1024 {
                    s.head = None
                }
                return Some(());
            };
            let (at, head) = s.head.take()?;
            if n == 0 {
                s.lost = true;
                return Some(());
            }
            let time = pts.map_or(f64::NAN, |p| self.clock.at(p, dts, s.lost));
            s.left = match word(&head, 4)? {
                0 => None,
                size => Some((6 + size).saturating_sub(n)),
            };
            s.begin(at, n, time);
            gathered = head;
            data = &gathered[n.min(gathered.len())..]
        }
        if s.open {
            s.push(data)?
        }
        Some(())
    }
    fn finish(self) -> Option<Layout> {
        let (mut layout, step) = (self.layout, self.step);
        let streams = self.streams.into_iter();
        layout.tracks = streams
            .map(|s| {
                let pid = s.id;
                s.finish(|entries, length| Joined::Transport {
                    pid,
                    step,
                    entries,
                    length,
                })
            })
            .collect();
        arrange(layout)
    }
}
impl Walk for Transport {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        for _ in 0..512 {
            if self.pos + 188 > self.end {
                if !std::mem::replace(&mut self.ended, true) {
                    self.streams.iter_mut().try_for_each(Stream::flush)?
                }
                return Some(false);
            }
            self.packet(input)?
        }
        Some(true)
    }
    fn last(&self) -> f64 {
        self.clock.seconds()
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn steady(&self) -> bool {
        self.clock.steady()
    }
    fn layout(&self, _: &mut Input) -> Option<Layout> {
        Self {
            layout: self.layout.clone(),
            streams: self.streams.iter().map(Stream::part).collect(),
            clock: Clock::default(),
            map: vec![],
            ..*self
        }
        .finish()
    }
    fn enter(&self, input: &mut Input, pos: u64) -> Option<Box<dyn Walk>> {
        let pos = Self::search(input, pos, self.step)?;
        let mut layout = self.layout.clone();
        layout.damaged = false;
        Some(Box::new(Self {
            layout,
            pos,
            streams: self.streams.iter().map(|s| s.enter()).collect(),
            clock: self.clock.enter(),
            map: self.map.clone(),
            ended: false,
            ..*self
        }))
    }
}
pub fn transport(input: &mut Input, step: usize) -> Option<Layout> {
    let mut walk = Transport::new(input, step)?;
    while walk.step(input)? {}
    walk.finish()
}
/// Keep one video track with pictures in front and drop empty streams.
fn arrange(mut layout: Layout) -> Option<Layout> {
    layout
        .tracks
        .retain(|t| !t.packets.is_empty() || !t.codec.video() && !t.codec.audio());
    for t in &mut layout.tracks {
        if t.codec.video()
            && !t.packets.iter().any(|p| p.key)
            && let Some(p) = t.packets.first_mut()
        {
            p.key = true
        }
    }
    layout
        .tracks
        .iter()
        .any(|t| !t.packets.is_empty())
        .then_some(layout)
}
/// Sixteen bit sound of a DVD. The other sizes interleave their low bits.
fn lpcm(b: &[u8]) -> Option<Track> {
    let v = *b.get(5)?;
    let rate = [48000, 96000, 44100, 32000][(v >> 4 & 3) as usize];
    let channels = (v & 7) as usize + 1;
    let mut t = Track::new(Codec::Pcm, "DVD PCM");
    t.rate = rate;
    t.channels = channels;
    t.bits = [16, 20, 24, 0][(v >> 6) as usize];
    t.pcm = pcm::Format::new(rate, 16, 1, true, mix::wave_order(channels));
    if v >> 6 != 0 || t.pcm.is_none() {
        t.codec = Codec::Other("DVD PCM with 20 or 24 bits".into())
    }
    Some(t)
}
/// Reads a program stream packet by packet, from any place on.
pub struct Program {
    layout: Layout,
    pos: u64,
    end: u64,
    streams: Vec<Stream>,
    clock: Clock,
    ended: bool,
}
impl Program {
    pub fn new(input: &Input) -> Self {
        let mut layout = Layout::new("MPEG-PS");
        layout.lead = false;
        Self {
            layout,
            pos: 0,
            end: input.len,
            streams: vec![],
            clock: Clock::default(),
            ended: false,
        }
    }
    fn search(input: &mut Input, pos: u64, end: u64) -> Option<u64> {
        input.find(pos, end, 64, |b| {
            b.starts_with(&[0, 0, 1, 0xba]) && b.get(4).is_some_and(|v| matches!(v >> 4, 2 | 4..=7))
        })
    }
    fn packet(&mut self, input: &mut Input) -> Option<()> {
        let (pos, end) = (self.pos, self.end);
        let streams = &mut self.streams;
        let b = input.peek(pos, 512).to_vec();
        let id = if b.len() >= 4 && b[..3] == [0, 0, 1] {
            b[3]
        } else {
            0
        };
        let n = match id {
            0xb9 => Some(4),
            0xba => match b.get(4).copied().unwrap_or(0) {
                0x40..=0x7f => b.get(13).map(|v| 14 + (*v as usize & 7)),
                0x20..=0x2f => Some(12),
                _ => None,
            },
            0xbb..=0xff => word(&b, 4).map(|n| 6 + n).filter(|&n| {
                // A lost sector leaves something else behind a packet.
                let next = input.peek(pos + n as u64, 4);
                next.len() < 4 || next[..3] == [0, 0, 1] && next[3] >= 0xb9 || next == [0; 4]
            }),
            _ => None,
        };
        let Some(n) = n else {
            let Some(p) = Self::search(input, pos + 1, end) else {
                self.pos = end;
                return Some(());
            };
            // Padding between sectors is not damage.
            if b.iter().take(4).any(|&v| v != 0) || p - pos > 4096 {
                self.layout.damaged = true;
                for s in streams {
                    s.lost |= s.length > 0
                }
            }
            self.pos = p;
            return Some(());
        };
        let here = pos;
        self.pos += n as u64;
        if !matches!(id, 0xbd | 0xc0..=0xef | 0xfd) {
            return Some(());
        }
        let Some((mut from, pts, dts)) = header(&b).filter(|h| h.0 > 0) else {
            return Some(());
        };
        let mut key = id as usize;
        let mut fresh = None;
        let body = b.get(from..).unwrap_or_default();
        let bare = body.starts_with(&[0x0b, 0x77]) || crate::dts::sync(body).is_some();
        if id == 0xbd && !bare {
            let sub = *body.first().unwrap_or(&0);
            key = 0x100 + sub as usize;
            let known = streams.iter().any(|s| s.id == key);
            from += match sub {
                0x80..=0x8f | 0xc0..=0xcf => 4,
                0xa0..=0xa7 => 7,
                _ => 0,
            };
            if !known {
                let name = format!("{sub:#04x}");
                fresh = match sub {
                    0x80..=0x87 | 0xc0..=0xcf => Some(Track::new(Codec::Dolby, name)),
                    0xa0..=0xa7 => lpcm(&body[1..]),
                    0x88..=0x8f => Some(Track::new(Codec::Dts, name)),
                    0x20..=0x3f => Some(Track::new(Codec::Other("DVD subtitles".into()), name)),
                    _ => None,
                }
            }
        } else if !streams.iter().any(|s| s.id == key) {
            let more = input.peek(here + from as u64, n.saturating_sub(from));
            fresh = guess(id, more)
        }
        if let Some(t) = fresh
            && streams.len() < 64
        {
            streams.push(Stream::new(key, t))
        }
        let Some(s) = streams.iter_mut().find(|s| s.id == key) else {
            return Some(());
        };
        if matches!(s.sink, Sink::None) || from >= n {
            return Some(());
        }
        let time = pts.map_or(f64::NAN, |p| self.clock.at(p, dts, s.lost));
        let size = (n - from).min((end - here).saturating_sub(from as u64) as usize);
        s.begin(here + from as u64, size, time);
        let data = input.peek(here + from as u64, size).to_vec();
        s.push(&data)
    }
    fn finish(self) -> Option<Layout> {
        let mut layout = self.layout;
        let streams = self.streams.into_iter();
        layout.tracks = streams
            .map(|s| s.finish(|entries, _| Joined::Chunks(entries)))
            .collect();
        // Titles without pictures are not program streams.
        arrange(layout)
    }
}
impl Walk for Program {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        for _ in 0..64 {
            if self.pos + 4 > self.end {
                if !std::mem::replace(&mut self.ended, true) {
                    self.streams.iter_mut().try_for_each(Stream::flush)?
                }
                return Some(false);
            }
            self.packet(input)?
        }
        Some(true)
    }
    fn last(&self) -> f64 {
        self.clock.seconds()
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn steady(&self) -> bool {
        self.clock.steady()
    }
    fn layout(&self, _: &mut Input) -> Option<Layout> {
        Self {
            layout: self.layout.clone(),
            streams: self.streams.iter().map(Stream::part).collect(),
            clock: Clock::default(),
            ..*self
        }
        .finish()
    }
    fn enter(&self, input: &mut Input, pos: u64) -> Option<Box<dyn Walk>> {
        let pos = match pos {
            0 => 0,
            _ => Self::search(input, pos, self.end)?,
        };
        let mut layout = self.layout.clone();
        layout.damaged = false;
        Some(Box::new(Self {
            layout,
            pos,
            end: self.end,
            streams: self.streams.iter().map(|s| s.enter()).collect(),
            clock: self.clock.enter(),
            ended: false,
        }))
    }
}
pub fn program(input: &mut Input) -> Option<Layout> {
    let mut walk = Program::new(input);
    while walk.step(input)? {}
    walk.finish()
}
/// First picture of a menu on a DVD, with the video data from there on. Menus
/// may also contain sound and motion.
pub fn menu_picture(data: &[u8]) -> Option<(crate::Media, Vec<u8>)> {
    let mut input = Input::new(Box::new(std::io::Cursor::new(data.to_vec())))?;
    let layout = program(&mut input)?;
    let t = layout.tracks.iter().find(|t| t.codec == Codec::Mpeg)?;
    let first = t.packets.iter().find(|p| p.key && !p.broken)?;
    let joined = t.joined.as_ref()?;
    let video = joined.read(&mut input, first.pos, (joined.len() - first.pos) as usize)?;
    if t.size.contains(&0) || t.size[0] > 720 || t.size[1] > 576 {
        return None;
    }
    let mut m = crate::Media {
        w: t.size[0],
        h: t.size[1],
        fps: t.fps,
        ..Default::default()
    };
    let mut decoder = crate::codec::Picture::new(&mut m, t)?;
    decoder.packet(&mut m, video.get(..first.size as usize)?)?;
    (m.frames.len() == 1).then_some((m, video))
}
#[test]
fn clocks_wrap_and_restart() {
    let mut c = Clock::default();
    let top = (1i64 << 33) - 9000;
    assert_eq!(c.at(top, None, false), top as f64 / 90000.);
    // Past the wrap, then a cut to an unrelated clock.
    assert_eq!(c.at(9000, None, false), (top + 18000) as f64 / 90000.);
    let cut = (top + 18000 + 3600) as f64 / 90000.;
    assert_eq!(c.at(5_000_000, None, false), cut);
    // Another stream still on the old clock.
    assert_eq!(c.at(12600, None, false), (top + 21600) as f64 / 90000.);
    // Lost data leaves a gap.
    assert_eq!(c.at(8_600_000, None, true), cut + 40.);
}
