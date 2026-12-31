// H.222.0 / ISO 13818-1 transport and program streams. Lost packets end the
// piece of data they belong to, and the streams go on after them.
use super::{start::Walk, *};
use crate::mix;
mod program;
mod tables;
mod transport;
pub use program::{Program, menu_picture, program};
use tables::programs;
pub use transport::{Transport, transport};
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

pub(super) struct Payload {
    pub pos: u64,
    pub pid: usize,
    pub step: usize,
}
impl Payload {
    /// Read part of the payload of one stream, starting at its packet at `pos`.
    pub(super) fn collect(
        mut self,
        input: &mut Input,
        mut skip: usize,
        mut want: usize,
        out: &mut Vec<u8>,
    ) -> Option<()> {
        let mut last = None;
        while want > 0 {
            let c = cell(input.get(self.pos, 188)?)?;
            self.pos += self.step as u64;
            if c.pid != self.pid || c.data.is_empty() || last.replace(c.count) == Some(c.count) {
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

    legacy_header(b)
}
fn legacy_header(b: &[u8]) -> Option<(usize, Option<i64>, Option<i64>)> {
    let bad = Some((0, None, None));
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

    fn whole(track: &mut Track, p: &mut Packet, data: &[u8]) {
        if p.size == 0 {
            // An entry point stands in front of every picture
            // that needs no other.
            let code = |w: &[u8]| w[..3] == [0, 0, 1] && matches!(w[3], 14 | 15);
            p.key = track.codec != Codec::Vc1 || data.windows(4).take(64).any(code);
            if track.codec == Codec::Vc1
                && track.private.is_empty()
                && data.windows(4).take(64).any(|w| w == [0, 0, 1, 15])
            {
                let end = data.windows(4).position(|w| w == [0, 0, 1, 13]);
                track.private = data[..end.unwrap_or(data.len())].to_vec()
            }
        }
        p.size += data.len() as u32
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
                    Self::whole(&mut self.track, p, data);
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
fn resync(input: &mut Input, pos: u64, step: usize) -> Option<u64> {
    let end = input.len;
    let next = input.find(pos + 1, end, 5 * 204, |b| {
        b[0] == 71 && (1..4).all(|i| b.get(i * step).is_none_or(|&v| v == 71))
    });
    Some(next.unwrap_or(end))
}

fn video_codec(id: u8, b: &[u8]) -> Option<Codec> {
    // Data from the middle of a picture says little. Wait for a
    // header that only one codec has.
    let codes = b.windows(5).filter(|w| w[..3] == [0, 0, 1]);
    let codes: Vec<_> = codes.map(|w| (w[3], w[4])).collect();
    // Rows of MPEG-2 count up and pass the codes of other codecs.
    let rows = |w: &[(u8, u8)]| {
        w[1].0 == w[0].0.wrapping_add(1) && w[1].0 < 0xb0 && !matches!(w[0].0, 0x27 | 0x47 | 0x67)
    };
    if codes.windows(2).any(rows) {
        return Some(Codec::Mpeg);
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
    })
}
/// Codec of a stream that nothing describes.
fn guess(id: u8, b: &[u8]) -> Option<Track> {
    let codec = match id {
        0xe0..=0xef | 0xfd => video_codec(id, b)?,
        0xc0..=0xdf if crate::aac::header(b).is_some() => Codec::Aac,
        0xc0..=0xdf => Codec::Mpa,
        0xbd if b.starts_with(&[0x0b, 0x77]) => Codec::Dolby,
        0xbd if crate::dts::sync(b).is_some() => Codec::Dts,
        _ => return None,
    };
    Some(Track::new(codec, format!("{id:#04x}")))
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

#[test]
fn transport_payload_ignores_duplicate_counters_and_foreign_streams() {
    let mut bytes = Vec::new();
    for (id, count, v) in [(1, 3, 5), (1, 3, 9), (2, 4, 8), (1, 4, 7)] {
        let mut data = [v; 188];
        data[..4].copy_from_slice(&[71, 0, id, 16 | count]);
        bytes.extend(data);
    }
    let mut input = Input::new(Box::new(std::io::Cursor::new(bytes))).unwrap();
    let mut out = vec![];
    Payload {
        pid: 1,
        step: 188,
        pos: 0,
    }
    .collect(&mut input, 182, 4, &mut out)
    .unwrap();
    assert_eq!(out, [5, 5, 7, 7]);
}
