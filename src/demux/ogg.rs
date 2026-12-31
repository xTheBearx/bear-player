// Ogg with video, sound and OGM headers. Pages are checked and damaged ones
// passed over; the positions they carry give the times after a gap.
use super::{start::Walk, *};
use crate::{binary::le, binary::short, details, flac, theora, vorbis};
mod headers;
mod page;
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
impl State {
    fn codec(first: &[u8]) -> (Kind, usize) {
        let xiph = first.starts_with(b"\x01vorbis") || theora::info(first).is_some();
        if xiph {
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
        }
    }
    fn new(first: &[u8]) -> Self {
        let (kind, need) = Self::codec(first);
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

    fn start(&self, list: &mut [Packet], video: bool, from: Option<i64>, last: bool) -> i64 {
        // The end of the last packet may be cut off, others follow each other.
        let slack = if video { 0 } else { self.rate as i64 / 50 };
        match (self.clock, from) {
            (Some(c), Some(f)) if last || (c - f).abs() <= slack => c,
            // Pictures left out because they repeat the one before.
            (Some(c), Some(f)) if video && f > c => {
                if let Some(p) = list.last_mut() {
                    p.length += ((f - c) as f64 / self.rate) as f32
                }
                c
            }
            (None, Some(f)) if last => f.max(0),
            (_, Some(f)) => f,
            (c, None) => c.unwrap_or(0),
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

        let start = self.start(list, t.codec.video(), from, last);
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

    fn subtitles(input: &mut Input, t: &mut Track, joined: Joined) -> Option<()> {
        for p in std::mem::take(&mut t.packets) {
            let text = joined.read(input, p.pos, p.size as usize)?;
            let text = String::from_utf8_lossy(&text);
            let text = text.trim_matches(['\0', ' ', '\r', '\n']);
            if !text.is_empty() {
                let end = p.time + p.length as f64;
                t.cues.push((p.time, end, text.to_owned()))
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

                Self::subtitles(input, t, joined)?;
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

    fn page((serial, number): (u32, u32), flags: u8, granule: i64, packets: &[&[u8]]) -> Vec<u8> {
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

    fn old_video() -> Vec<u8> {
        let mut video = b"\x01video\0\0\0MJPG".to_vec();
        video.extend(56u32.to_le_bytes());
        video.extend(400_000u64.to_le_bytes());
        video.extend(1u64.to_le_bytes());
        video.extend([0; 8]);
        video.extend([24, 0, 0, 0]);
        video.extend(320u32.to_le_bytes());
        video.extend(240u32.to_le_bytes());

        video
    }
    #[test]
    fn old_headers() {
        let video = old_video();
        let mut text = b"\x01text\0\0\0\0\0\0\0\0".to_vec();
        text.extend(56u32.to_le_bytes());
        text.extend(10_000u64.to_le_bytes());
        text.extend(1u64.to_le_bytes());
        text.extend([0; 20]);
        let note = b"\x03vorbis\0\0\0\0\0\0\0\0\x01";
        let file = [
            page((1, 0), 2, 0, &[&video]),
            page((2, 0), 2, 0, &[&text]),
            page((1, 1), 0, 0, &[note]),
            page((2, 1), 0, 0, &[note]),
            page((1, 2), 0, 1, &[b"\x08one", b"\0second"]),
            page((2, 2), 0, 500, &[b"\x40\xc8Hello\0"]),
            page((1, 3), 4, 2, &[b"\0last"]),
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
    }
    #[test]
    fn damaged_pages_keep_other_times() {
        let file = crate::codec_tests::fixture(include_str!("../../tests/fixtures/theora.ogv.b64"));
        let whole = open(file.clone());
        let first = times(&whole.tracks[0]);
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
