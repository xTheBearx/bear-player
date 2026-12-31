// RIFF AVI with OpenDML extensions. The data chunks are walked directly, so
// a missing index does not matter.
use super::{
    start::{Index, Walk},
    *,
};
use crate::{le, short, wave_format};
mod finish;
mod indexes;
mod streams;
const LOST: &str = "Unknown";
use indexes::{List, indexed};
use streams::{describe, guess};
pub use streams::{picture, sound};

#[derive(Clone)]
struct State {
    scale: f64,
    rate: f64,
    start: f64,
    /// Fixed size of a sample, or zero.
    size: usize,
    average: usize,
    units: u64,
    bytes: u64,
    length: usize,
    gaps: usize,
}
impl State {
    /// When the next chunk begins.
    fn time(&self, t: &Track) -> f64 {
        self.start
            + if t.codec.audio() && self.size > 0 {
                self.bytes as f64 / self.average.max(1) as f64
            } else {
                self.units as f64 * self.scale / self.rate
            }
    }
    /// Add a chunk of a stream with the time that follows from its place.
    fn chunk(
        &mut self,
        t: &mut Track,
        chunks: &mut Vec<(u64, u64, u32)>,

        (pos, n): (u64, usize),
        broken: bool,
    ) {
        let time = self.time(t);
        self.units += 1;
        self.bytes += n as u64;
        if n == 0 {
            return;
        }
        let mut p = Packet::new(pos, n, time);
        p.broken = broken;
        if t.codec.video() {
            p.length = (self.scale / self.rate) as f32;
            p.key = t.codec.intra()
        } else {
            p.key = true;
            if let Some(f) = &t.pcm {
                p.length = (n / f.stride * f.unit) as f32 / f.rate as f32
            }
        }
        let base = chunks.last().map_or(0, |c| c.0 + c.2 as u64);
        chunks.push((base, pos, n as u32));
        t.packets.push(p)
    }
}
/// Headers in front of the first picture that later ones need.
fn headers<'a>(codec: &Codec, b: &'a [u8]) -> &'a [u8] {
    let picture = |w: &[u8]| {
        w[..3] == [0, 0, 1]
            && match codec {
                Codec::Mpeg4(Flavour::Mpeg4(_)) => w[3] == 0xb6,
                Codec::Avc => matches!(w[3] & 31, 1..=5),
                Codec::Hevc => w[3] >> 1 & 63 < 32,
                _ => true,
            }
    };
    let end = b.windows(4).position(picture).unwrap_or(0);
    &b[..end]
}
/// Places and sizes of the index parts of a stream in a large file.
fn groups(b: &[u8]) -> Option<Vec<(u64, usize)>> {
    // An index of indexes has entries of four words.
    if short(b, 0)? != 4 || b[3] != 0 {
        return None;
    }
    let list = b.get(24..)?.as_chunks::<16>().0.iter().take(le(b, 4)?);
    let entry = |e: &[u8; 16]| {
        Some((
            number(&[e[7], e[6], e[5], e[4], e[3], e[2], e[1], e[0]]),
            le(e, 8)?,
        ))
    };
    list.map(entry).collect()
}
fn info(layout: &mut Layout, data: &[u8]) {
    for (k, v) in crate::chunks(data, false) {
        let name = match k {
            b"ISFT" => "Encoder",
            b"INAM" => "Title",
            b"IART" => "Artist",
            b"ICMT" => "Comment",
            b"ICRD" => "Date",
            _ => continue,
        };
        layout.tag(name, String::from_utf8_lossy(v))
    }
}

#[derive(Clone, Copy)]
struct Chunk {
    id: [u8; 4],
    n: u64,
    next: u64,
}
/// Reads a file chunk by chunk.
#[derive(Clone)]
pub struct Reader {
    layout: Layout,
    states: Vec<State>,
    pos: u64,
    end: u64,
    /// Pictures in all, as the headers tell.
    frames: usize,
    gaps: usize,
    seen: usize,
    chunks: Vec<Vec<(u64, u64, u32)>>,
    /// The first list of chunks, and the index with its size.
    places: [Option<u64>; 2],
    lost: Vec<(u64, u64)>,
    described: bool,
    /// What follows the first list, and further indexes.
    after: u64,
    more: Vec<(u64, usize)>,
}
impl Reader {
    pub fn new(input: &Input) -> Self {
        Self {
            layout: Layout::new("AVI"),
            states: vec![],
            pos: 0,
            end: input.len,
            frames: 0,
            gaps: 0,
            seen: 0,
            chunks: vec![],
            places: [None; 2],
            lost: vec![],
            described: false,
            after: 0,
            more: vec![],
        }
    }
    /// Lists are entered simply by stepping over their headers.
    fn chunk(&mut self, input: &mut Input) -> Option<()> {
        let h = input.peek(self.pos, 12);
        let id: [u8; 4] = h.get(..4)?.try_into().ok()?;
        let n = le(h, 4)? as u64;
        let next = self.pos + 8 + n + n % 2;
        let kind = h.get(8..12).and_then(|k| <[u8; 4]>::try_from(k).ok());
        let header = Chunk { id, n, next };
        if self.metadata(input, header, kind.as_ref().map_or(&[][..], |k| &k[..]))? {
            return Some(());
        }
        let Some(i) = self.locate(input, header) else {
            return Some(());
        };
        self.media(input, i, header)
    }

    fn metadata(&mut self, input: &mut Input, header: Chunk, kind: &[u8]) -> Option<bool> {
        let Chunk { id, n, next } = header;
        match &id {
            b"RIFF" if matches!(kind, b"AVI " | b"AVIX" | b"AVI\x19") => {
                if n > 4 {
                    self.layout.expected = self.layout.expected.max(self.pos + 8 + n)
                }
                self.pos += 12;
            }
            b"LIST" if matches!(kind, b"movi" | b"rec " | b"hdrl" | b"odml") => {
                if kind == b"movi" && self.places[0].is_none() {
                    self.places[0] = Some(self.pos + 8);
                    self.after = next
                }
                self.pos += 12;
            }
            _ => return self.metadata_value(input, header, kind),
        }
        Some(true)
    }
    fn metadata_value(&mut self, input: &mut Input, header: Chunk, kind: &[u8]) -> Option<bool> {
        let Chunk { id, n, next } = header;
        match &id {
            b"avih" if n >= 40 => self.frames = le(input.get(self.pos + 8, 40)?, 16)?,
            b"dmlh" if n >= 4 => self.frames = self.frames.max(le(input.get(self.pos + 8, 4)?, 0)?),
            b"LIST" if kind == b"strl" && (4..1 << 24).contains(&n) && self.seen == 0 => {
                self.described = true;
                self.stream_header(input.get(self.pos + 12, n as usize - 4)?);
            }
            b"LIST" if kind == b"INFO" && (4..1 << 20).contains(&n) => {
                info(&mut self.layout, input.get(self.pos + 12, n as usize - 4)?);
            }
            b"idx1" if self.places[1].is_none() && next <= self.end + 1 => {
                self.places[1] = Some((self.pos + 8) | n << 40)
            }
            _ if !self.skip(header) => return Some(false),
            _ => (),
        }
        self.pos = next;
        Some(true)
    }
    fn skip(&self, header: Chunk) -> bool {
        match &header.id {
            b"JUNK" | b"LIST" | b"idx1" | b"RIFF" | b"INFO" | b"vprp" | b"strn" | b"indx"
            | b"IDIT" | b"strh" | b"strf" | b"strd" => header.next <= self.end + 1,
            [b'i', b'x', b'0'..=b'9', b'0'..=b'9'] => true,
            _ => false,
        }
    }
    fn stream_header(&mut self, data: &[u8]) {
        let Self {
            layout,
            states,
            more,
            ..
        } = self;
        if let Some((mut t, s)) = describe(data) {
            t.id = layout.tracks.len();
            let mut lists = crate::chunks(data, false);
            let list = lists.find(|c| c.0 == b"indx").and_then(|c| groups(c.1));
            more.extend(list.unwrap_or_default());
            layout.tracks.push(t);
            states.push(s)
        } else {
            layout
                .tracks
                .push(Track::new(Codec::Other("Damaged stream".into()), ""));
            states.push(State {
                scale: 1.,
                rate: 25.,
                start: 0.,
                size: 0,
                average: 0,
                units: 0,
                bytes: 0,
                length: 0,
                gaps: 0,
            })
        }
    }

    fn locate(&mut self, input: &mut Input, header: Chunk) -> Option<usize> {
        let Chunk { id, next, .. } = header;
        let end = self.end;
        let Self {
            layout,
            gaps,
            lost,
            pos,
            states,
            described,
            ..
        } = self;
        let data = |id: &[u8]| {
            id[..2].iter().all(u8::is_ascii_digit)
                && matches!(
                    &id[2..4],
                    b"dc" | b"db" | b"wb" | b"tx" | b"sb" | b"pc" | b"iv" | b"__" | b"AC"
                )
        };
        let i = (id[0].wrapping_sub(b'0') as usize) * 10 + id[1].wrapping_sub(b'0') as usize;
        // Find the next chunk whose successor is plausible too.
        let mut search = |from: u64, to: u64| {
            input.find(from, to, 12, |b| {
                b.len() >= 12
                    && data(b)
                    && le(b, 4).is_some_and(|n| {
                        n < 1 << 24
                            && b.get(8 + n + n % 2..12 + n + n % 2)
                                .is_none_or(|c| data(c) || matches!(c, b"LIST" | b"JUNK" | b"idx1"))
                    })
            })
        };
        let known = data(&id) && i <= 99 && i < if *described { states.len() } else { 8 };
        // A damaged length would skip other chunks.
        let wrong = known && next > end + 1 && search(*pos + 8, end).is_some();
        if !known || wrong {
            layout.damaged = true;
            *gaps += 1;
            let next = search(*pos + 1, end);
            lost.push((*pos, next.unwrap_or(end)));
            match next {
                Some(p) => *pos = p,
                None => *pos = end,
            }
            return None;
        }

        Some(i)
    }

    fn media(&mut self, input: &mut Input, i: usize, header: Chunk) -> Option<()> {
        let Chunk { id, n, next } = header;
        self.recover_stream(input, i, header)?;
        let end = self.end;
        let Self {
            layout,
            states,
            chunks,
            seen,
            gaps,
            pos,
            ..
        } = self;
        let (t, s) = (&mut layout.tracks[i], &mut states[i]);
        if &id[2..] == b"pc" {
            *pos = next;
            return Some(());
        }
        *seen += 1;
        if *seen > COUNT {
            return None;
        }
        let n = n as usize;
        if n > 0 && t.packets.is_empty() && t.private.is_empty() && t.start.is_empty() {
            t.start = headers(&t.codec, input.peek(*pos + 8, n.min(4096))).to_vec()
        }
        let broken = n > 0 && std::mem::replace(&mut s.gaps, *gaps) != *gaps;
        s.chunk(
            t,
            &mut chunks[i],
            (*pos + 8, n.min((end - *pos - 8) as usize)),
            broken,
        );
        *pos = next;
        Some(())
    }

    fn recover_stream(&mut self, input: &mut Input, i: usize, header: Chunk) -> Option<()> {
        let Chunk { id, n, .. } = header;
        let Self {
            layout,
            states,
            pos,
            chunks,
            ..
        } = self;
        while states.len() <= i {
            // The headers were in a missing part.
            layout.damaged = true;
            layout
                .tracks
                .push(Track::new(Codec::Other(LOST.into()), "recovered"));
            states.push(State {
                scale: 1.,
                rate: 25.,
                start: 0.,
                size: 0,
                average: 16000,
                units: 0,
                bytes: 0,
                length: 0,
                gaps: 0,
            })
        }
        chunks.resize(states.len(), vec![]);
        let (t, s) = (&mut layout.tracks[i], &mut states[i]);
        if t.codec == Codec::Other(LOST.into()) && n > 0 {
            if &id[2..] == b"wb" {
                t.codec = Codec::Mpa;
                s.size = 1;
                // The frames themselves tell the data rate.
                let head = input.peek(*pos + 8, 1 << 14).to_vec();
                let mut some = Track::new(Codec::Mpa, "");
                let mut splitter = frames::Splitter::new(&t.codec, false);
                splitter.push(&head)?;
                if splitter.finish(&mut some).is_some() {
                    let bytes: u32 = some.packets.iter().map(|p| p.size).sum();
                    let time: f32 = some.packets.iter().map(|p| p.length).sum();
                    s.average = (bytes as f32 / time) as usize
                }
            } else {
                let head = input.peek(*pos + 8, (n as usize).min(1 << 16));
                if let Some(g) = guess(head) {
                    *t = g
                }
                t.fps = 25.
            }
        }

        Some(())
    }
}
impl Walk for Reader {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        if self.pos + 8 > self.end {
            return Some(false);
        }
        self.chunk(input)?;
        Some(true)
    }
    fn last(&self) -> f64 {
        let tracks = self.layout.tracks.iter();
        let clocks = tracks.zip(&self.states).map(|(t, s)| s.time(t));
        clocks.fold(0., f64::max)
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn layout(&self, input: &mut Input) -> Option<Layout> {
        self.clone().finish(input)
    }
    fn length(&self) -> Option<f64> {
        let states = self.states.iter().zip(&self.layout.tracks);
        let (s, _) = states.into_iter().find(|(_, t)| t.codec.video())?;
        let count = self.frames.max(s.length);
        (count > 0).then_some(s.start + count as f64 * s.scale / s.rate)
    }
    fn index(&self, input: &mut Input) -> Option<Box<dyn Index>> {
        Some(Box::new(List::read(self, input)?))
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish(input)
}
