// One description for every container: tracks of packets with times. Parsing
// is tolerant. Damaged or missing parts of a file are passed over, so that
// partly downloaded files play as far as their data allows.
pub(crate) mod avi;
pub(crate) mod dv;
pub(crate) mod flv;
pub(crate) mod frames;
pub(crate) mod mkv;
pub(crate) mod mp4;
pub(crate) mod mxf;
pub(crate) mod ogg;
pub(crate) mod raw;
pub(crate) mod start;
pub(crate) mod ts;
use crate::{color::Signal, index, mpeg4::Flavour, pcm, text::Cue, vp6::Form};
use std::io::{Read, Seek, SeekFrom};
use std::ops::Range;
use std::time::{Duration, Instant};

pub(crate) trait Source: Read + Seek + Send {}
impl<T: Read + Seek + Send> Source for T {}
/// Positioned reads through a small window. The window grows while reads are
/// sequential, so that hopping between headers stays cheap.
pub(crate) struct Input {
    source: Box<dyn Source>,
    pub len: u64,
    window: Vec<u8>,
    start: u64,
    /// How much to read at once while going through a file.
    step: usize,
    /// Leave half of the time to others who read from the same disk. This is
    /// how much is owed to them.
    gentle: Option<Duration>,
}
impl Input {
    pub fn new(mut source: Box<dyn Source>) -> Option<Self> {
        let len = source.seek(SeekFrom::End(0)).ok()?;
        Some(Self {
            source,
            len,
            window: vec![],
            start: 0,
            step: 65536,
            gentle: None,
        })
    }
    /// Read in long stretches, as most of it is needed anyway.
    pub fn read_ahead(&mut self) {
        self.step = 1 << 20
    }
    /// How much to read at once while going through the file.
    pub fn stride(&mut self, n: usize) {
        self.step = n
    }
    pub fn be_gentle(&mut self) {
        self.read_ahead();
        self.gentle = Some(Duration::ZERO)
    }
    /// Sound that a WAVE file holds for a digital output.
    pub fn hidden(&mut self) -> Option<pcm::Hidden> {
        pcm::Hidden::open(&mut self.source)
    }
    fn load(&mut self, pos: u64, n: usize) -> Option<()> {
        let started = Instant::now();
        self.fetch(pos, n)?;
        if let Some(owed) = &mut self.gentle {
            *owed += started.elapsed();
            // Sleeping takes several milliseconds at least on some systems.
            if *owed > Duration::from_millis(30) {
                std::thread::sleep(std::mem::take(owed).min(Duration::from_secs(1)))
            }
        }
        Some(())
    }
    fn fetch(&mut self, pos: u64, n: usize) -> Option<()> {
        self.source.seek(SeekFrom::Start(pos)).ok()?;
        self.window.resize(n, 0);
        self.start = pos;
        let mut done = 0;
        while done < n {
            match self.source.read(&mut self.window[done..]) {
                Ok(0) => break,
                Ok(k) => done += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => (),
                Err(_) => {
                    self.window.clear();
                    return None;
                }
            }
        }
        self.window.truncate(done);
        Some(())
    }
    /// Up to `n` bytes, fewer only at the end of the file.
    pub fn peek(&mut self, pos: u64, n: usize) -> &[u8] {
        let n = n.min(self.len.saturating_sub(pos) as usize);
        let end = self.start + self.window.len() as u64;
        if pos < self.start || pos + n as u64 > end {
            let next = pos >= self.start && pos <= end + self.step as u64;
            let size = n.max(if next { self.step } else { 4096 });
            let size = size.min(self.len.saturating_sub(pos) as usize);
            if self.load(pos, size).is_none() {
                return &[];
            }
        }
        let at = (pos - self.start) as usize;
        let window = self.window.get(at..).unwrap_or_default();
        &window[..n.min(window.len())]
    }
    pub fn get(&mut self, pos: u64, n: usize) -> Option<&[u8]> {
        if n > 256 << 20 {
            return None;
        }
        Some(self.peek(pos, n)).filter(|b| b.len() == n)
    }
    /// First position from `pos` on where `test` accepts the bytes there. It
    /// sees at least `width` bytes except near the end of the file.
    pub fn find(
        &mut self,
        mut pos: u64,
        end: u64,
        width: usize,
        test: impl Fn(&[u8]) -> bool,
    ) -> Option<u64> {
        while pos < end {
            index::active()?;
            let block = self.peek(pos, 1 << 16);
            if block.is_empty() {
                return None;
            }
            let last = block.len() < 1 << 16;
            let n = block.len() - if last { 0 } else { width };
            if block.iter().all(|&b| b == 0) {
                pos += n as u64;
                continue;
            }
            if let Some(i) = (0..n).find(|&i| test(&block[i..])) {
                return Some(pos + i as u64).filter(|&p| p < end);
            }
            if last {
                return None;
            }
            pos += n as u64
        }
        None
    }
}

/// Parts of a file that hold no data: beyond its end, holes in a sparse file
/// or blocks of zeros left by a download program.
#[derive(Default, Clone, Debug)]
pub(crate) struct Holes(Vec<Range<u64>>);
impl Holes {
    pub fn any(&self) -> bool {
        !self.0.is_empty()
    }
    pub fn ranges(&self) -> &[Range<u64>] {
        &self.0
    }
    pub fn add(&mut self, r: Range<u64>) {
        if r.start >= r.end {
            return;
        }
        self.0.push(r);
        self.0.sort_by_key(|r| r.start);
        let mut merged: Vec<Range<u64>> = vec![];
        for r in self.0.drain(..) {
            match merged.last_mut() {
                Some(p) if r.start <= p.end => p.end = p.end.max(r.end),
                _ => merged.push(r),
            }
        }
        self.0 = merged
    }
    pub fn hit(&self, r: Range<u64>) -> bool {
        let i = self.0.partition_point(|h| h.end <= r.start);
        self.0.get(i).is_some_and(|h| h.start < r.end)
    }
    /// Sample a file for empty blocks. Few reads settle that a file is whole.
    /// Otherwise the borders of every gap are found by bisection.
    pub fn scan(input: &mut Input, suspect: bool) -> Option<Self> {
        const BLOCK: u64 = 4096;
        let mut holes = Self::default();
        let blocks = input.len / BLOCK;
        if blocks < 2 {
            return Some(holes);
        }
        let mut empty = |b: u64| -> Option<bool> {
            index::active()?;
            Some(
                input
                    .get(b * BLOCK, BLOCK as usize)
                    .is_none_or(|b| b.iter().all(|&v| v == 0)),
            )
        };
        let places = |n: u64| -> Vec<u64> {
            let n = n.min(blocks);
            let mut v: Vec<u64> = (0..n).map(|i| i * (blocks - 1) / (n - 1).max(1)).collect();
            v.dedup();
            v
        };
        let mut found = suspect;
        if !found {
            for p in places(24) {
                found |= empty(p)?
            }
        }
        if !found {
            return Some(holes);
        }
        let points = places(2048);
        let mut state = vec![];
        for &p in &points {
            state.push(empty(p)?)
        }
        let mut start = state[0].then_some(0);
        for i in 1..points.len() {
            if state[i] == state[i - 1] {
                continue;
            }
            let (mut a, mut b) = (points[i - 1], points[i]);
            while b - a > 1 {
                let mid = a + (b - a) / 2;
                if empty(mid)? == state[i - 1] {
                    a = mid
                } else {
                    b = mid
                }
            }
            if state[i] {
                start = Some(b * BLOCK)
            } else if let Some(s) = start.take() {
                holes.0.push(s..b * BLOCK)
            }
        }
        if let Some(s) = start {
            // The last bytes do not fill a block.
            let tail = blocks * BLOCK;
            let n = (input.len - tail) as usize;
            let rest = input
                .get(tail, n)
                .is_some_and(|b| b.iter().any(|&v| v != 0));
            holes.0.push(s..if rest { tail } else { input.len })
        }
        // A short run of zeros is ordinary padding.
        holes.0.retain(|h| h.end - h.start >= 4 * BLOCK);
        Some(holes)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Codec {
    Avc,
    Hevc,
    Vvc,
    Vp8,
    Vp9,
    Av1,
    /// MPEG-1 and MPEG-2 video.
    Mpeg,
    /// MPEG-4 Part 2, H.263 and their relatives.
    Mpeg4(Flavour),
    Vp6(Form),
    Jpeg,
    Theora,
    Ffv1,
    /// HuffYUV and FFVHUFF.
    Huff,
    Vc1,
    Prores,
    /// VC-3, known as DNxHD and DNxHR.
    Dnx,
    Dv,
    /// Raw pictures and their FourCC, zero for RGB from an AVI file.
    Raw([u8; 4]),
    Aac,
    /// MPEG audio layers I to III.
    Mpa,
    /// Dolby Digital and Dolby Digital Plus.
    Dolby,
    /// DTS and DTS-HD.
    Dts,
    Opus,
    Vorbis,
    Flac,
    /// Apple Lossless.
    Alac,
    Pcm,
    /// Sound inside the frames of a DV video.
    DvSound,
    /// Subtitle text, and the same with leading fields of a script line.
    Text,
    Script,
    /// Not decodable here. The name is for display.
    Other(String),
}
impl Codec {
    pub fn video(&self) -> bool {
        matches!(
            self,
            Self::Avc
                | Self::Hevc
                | Self::Vvc
                | Self::Vp8
                | Self::Vp9
                | Self::Av1
                | Self::Mpeg
                | Self::Mpeg4(_)
                | Self::Vp6(_)
                | Self::Jpeg
                | Self::Theora
                | Self::Ffv1
                | Self::Huff
                | Self::Vc1
                | Self::Prores
                | Self::Dnx
                | Self::Dv
                | Self::Raw(_)
        )
    }
    pub fn audio(&self) -> bool {
        matches!(
            self,
            Self::Aac
                | Self::Mpa
                | Self::Dolby
                | Self::Dts
                | Self::Opus
                | Self::Vorbis
                | Self::Flac
                | Self::Alac
                | Self::Pcm
                | Self::DvSound
        )
    }
    pub fn text(&self) -> bool {
        matches!(self, Self::Text | Self::Script)
    }
    /// Pictures that do not refer to others.
    pub fn intra(&self) -> bool {
        matches!(
            self,
            Self::Jpeg | Self::Raw(_) | Self::Huff | Self::Prores | Self::Dnx | Self::Dv
        )
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Avc => "H.264 / AVC",
            Self::Hevc => "H.265 / HEVC",
            Self::Vvc => "H.266 / VVC",
            Self::Vp8 => "VP8",
            Self::Vp9 => "VP9",
            Self::Av1 => "AV1",
            Self::Mpeg => "MPEG-1/2 video",
            Self::Mpeg4(f) => f.name(),
            Self::Vp6(_) => "On2 VP6",
            Self::Jpeg => "Motion JPEG",
            Self::Theora => "Theora",
            Self::Ffv1 => "FFV1",
            Self::Huff => "HuffYUV",
            Self::Vc1 => "VC-1",
            Self::Prores => "Apple ProRes",
            Self::Dnx => "Avid DNxHD (VC-3)",
            Self::Dv => "DV",
            Self::Raw(_) => "Uncompressed video",
            Self::Aac
            | Self::Mpa
            | Self::Dolby
            | Self::Dts
            | Self::Opus
            | Self::Vorbis
            | Self::Flac
            | Self::Alac
            | Self::Pcm
            | Self::DvSound
            | Self::Text
            | Self::Script
            | Self::Other(_) => self.audio_or_text_name(),
        }
    }
    fn audio_or_text_name(&self) -> &str {
        match self {
            Self::Aac => "AAC",
            Self::Mpa => "MPEG audio",
            Self::Dolby => "Dolby Digital",
            Self::Dts => "DTS",
            Self::Opus => "Opus",
            Self::Vorbis => "Vorbis",
            Self::Flac => "FLAC",
            Self::Alac => "Apple Lossless",
            Self::Pcm => "PCM",
            Self::DvSound => "DV audio",
            Self::Text => "Text",
            Self::Script => "SubStation Alpha",
            Self::Other(name) => name,
            _ => unreachable!("video names handled separately"),
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct Packet {
    pub pos: u64,
    pub size: u32,
    /// Length in seconds, or zero when the container does not tell.
    pub length: f32,
    /// Presentation time in seconds, or NaN.
    pub time: f64,
    pub key: bool,
    /// Decoded for later pictures but not shown.
    pub hidden: bool,
    /// Data before this packet is missing.
    pub broken: bool,
    /// First byte, which tells the length of Vorbis packets.
    pub first: u8,
}
impl Packet {
    pub fn new(pos: u64, size: usize, time: f64) -> Self {
        Self {
            pos,
            size: size as u32,
            length: 0.,
            time,
            key: false,
            hidden: false,
            broken: false,
            first: 0,
        }
    }
    pub fn range(&self) -> Range<u64> {
        self.pos..self.pos + self.size as u64
    }
}
/// A stream scattered over a file. Packets then address the joined data.
#[derive(Clone, Debug)]
pub(crate) enum Joined {
    /// Offset in the stream, position in the file and length.
    Chunks(Vec<(u64, u64, u32)>),
    /// The packetised streams of one transport stream identifier. Each entry
    /// has its stream offset, first transport packet and header length.
    Transport {
        pid: usize,
        step: usize,
        entries: Vec<(u64, u64, u32)>,
        length: u64,
    },
}
impl Joined {
    pub fn entries(&self) -> &[(u64, u64, u32)] {
        match self {
            Self::Chunks(e) => e,
            Self::Transport { entries, .. } => entries,
        }
    }
    pub fn len(&self) -> u64 {
        match self {
            Self::Chunks(e) => e.last().map_or(0, |e| e.0 + e.2 as u64),
            Self::Transport { length, .. } => *length,
        }
    }
    pub fn read(&self, input: &mut Input, mut pos: u64, n: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(n);
        let entries = self.entries();
        let mut i = entries.partition_point(|e| e.0 <= pos).checked_sub(1)?;
        while out.len() < n {
            let &(base, at, size) = entries.get(i)?;
            let end = entries.get(i + 1).map_or(self.len(), |e| e.0);
            let want = (n - out.len()).min((end - pos) as usize);
            let skip = (pos - base) as usize;
            match self {
                Self::Chunks(_) => out.extend_from_slice(input.get(at + skip as u64, want)?),
                Self::Transport { pid, step, .. } => {
                    ts::collect(input, *pid, *step, at, size as usize + skip, want, &mut out)?
                }
            }
            pos += want as u64;
            i += 1
        }
        Some(out)
    }
}
#[derive(Clone, Debug)]
pub(crate) struct Track {
    pub codec: Codec,
    /// The container's own name of the codec.
    pub tag: String,
    pub private: Vec<u8>,
    /// The container's number of the stream.
    pub id: usize,
    /// Headers at the start of the stream, for packets from its middle.
    pub start: Vec<u8>,
    /// Other descriptions and the first packet each applies to.
    pub changes: Vec<(usize, Vec<u8>)>,
    /// Bytes removed from the front of every packet by the container.
    pub prefix: Vec<u8>,
    /// Times are known to be those of display.
    pub ordered: bool,
    /// Length of the size before each unit when no configuration tells.
    pub nal: usize,
    pub packets: Vec<Packet>,
    pub joined: Option<Joined>,
    pub size: [usize; 2],
    pub fps: f64,
    pub rate: usize,
    pub channels: usize,
    pub bits: usize,
    pub pcm: Option<pcm::Format>,
    pub signal: Option<Signal>,
    /// Seconds of encoder delay to remove from the beginning.
    pub skip: f64,
    /// End of presentation in seconds.
    pub end: f64,
    pub language: String,
    pub name: String,
    pub rotation: i32,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub interlaced: bool,
    pub cues: Vec<Cue>,
}
impl Track {
    /// Whether all pictures have the same size, so that some are stuffed.
    fn steady(&self) -> bool {
        let mut pairs = self.packets.windows(2);
        self.packets.len() > 1 && pairs.all(|p| p[0].size == p[1].size)
    }
    pub fn new(codec: Codec, tag: impl Into<String>) -> Self {
        Self {
            codec,
            tag: tag.into(),
            private: vec![],
            id: 0,
            start: vec![],
            changes: vec![],
            prefix: vec![],
            ordered: false,
            nal: 0,
            packets: vec![],
            joined: None,
            size: [0; 2],
            fps: 0.,
            rate: 0,
            channels: 0,
            bits: 0,
            pcm: None,
            signal: None,
            skip: 0.,
            end: f64::INFINITY,
            language: String::new(),
            name: String::new(),
            rotation: 0,
            shape: None,
            interlaced: false,
            cues: vec![],
        }
    }
    /// Headers for a parser that has not seen the start of the stream.
    fn first<'a>(&'a self, private: &'a [u8]) -> &'a [u8] {
        if private.is_empty() {
            &self.start
        } else {
            private
        }
    }
    /// Where the data of a packet begins in the file.
    pub fn place(&self, p: &Packet) -> (u64, u64) {
        let Some(joined) = &self.joined else {
            return (p.pos, 0);
        };
        let entries = joined.entries();
        let i = entries.partition_point(|e| e.0 <= p.pos);
        let near = i.checked_sub(1).map(|i| entries[i]);
        near.map_or((0, p.pos), |e| (e.1, p.pos - e.0))
    }
    /// The data of a packet, or nothing if part of it is absent.
    pub fn data(&self, input: &mut Input, p: &Packet) -> Option<Vec<u8>> {
        let n = p.size as usize;
        if n > 128 << 20 {
            return None;
        }
        let bytes = match &self.joined {
            Some(j) => j.read(input, p.pos, n)?,
            None => input.get(p.pos, n)?.to_vec(),
        };
        if self.prefix.is_empty() {
            return Some(bytes);
        }
        Some([&self.prefix[..], &bytes].concat())
    }
    /// Take units with a length of four bytes in front, which a framer saw as
    /// start codes of three.
    pub fn join(&mut self, chunks: Vec<(u64, u64, u32)>) {
        for p in &mut self.packets {
            p.pos = p.pos.saturating_sub(1)
        }
        if let Some(p) = self.packets.last_mut() {
            p.size += 1
        }
        self.joined = Some(Joined::Chunks(chunks))
    }
    pub fn bytes(&self) -> u64 {
        self.packets.iter().map(|p| p.size as u64).sum()
    }
}
/// Everything known about a file apart from its pictures and sound.
#[derive(Clone, Default)]
pub(crate) struct Layout {
    pub format: &'static str,
    pub tracks: Vec<Track>,
    pub chapters: Vec<(f64, String)>,
    pub fonts: Vec<Vec<u8>>,
    /// Title, encoder and similar text, in file order.
    pub tags: Vec<(String, String)>,
    /// Length the container promises, or zero.
    pub duration: f64,
    /// Size of the complete file if the container tells.
    pub expected: u64,
    pub holes: Holes,
    /// Times count from here rather than from the first picture.
    pub origin: Option<f64>,
    /// The sound before the first picture is part of the programme.
    pub lead: bool,
    /// Something was passed over.
    pub damaged: bool,
    /// Parts of the file that hold nothing by design.
    pub padding: Vec<Range<u64>>,
    /// Only a part of the file has been read so far.
    pub open: bool,
}
impl Layout {
    pub fn new(format: &'static str) -> Self {
        Self {
            format,
            lead: true,
            ..Default::default()
        }
    }
    pub fn tag(&mut self, key: &str, value: impl AsRef<str>) {
        let value = value.as_ref().trim_matches(['\0', ' ', '\n', '\r']);
        if !value.is_empty()
            && value.len() < 4096
            && self.tags.len() < 256
            && !self.tags.iter().any(|t| t.0 == key && t.1 == value)
        {
            self.tags.push((key.into(), value.into()))
        }
    }
    /// Whether an empty part of the file is ordinary padding: the end of a
    /// picture of constant size, silence or blackness.
    fn padded(&self, r: &Range<u64>) -> bool {
        let inside = |p: Range<u64>| p.start <= r.start && r.end <= p.end;
        let i = self.padding.partition_point(|p| p.start <= r.start);
        if i > 0 && inside(self.padding[i - 1].clone()) {
            return true;
        }
        self.tracks.iter().filter(|t| t.joined.is_none()).any(|t| {
            let blank = matches!(t.codec, Codec::Pcm | Codec::Raw(_));
            let constant = matches!(t.codec, Codec::Prores | Codec::Dnx | Codec::Dv)
                || t.codec.video() && t.steady();
            let i = t.packets.partition_point(|p| p.pos <= r.start);
            i > 0
                && (blank || constant && t.packets[i - 1].pos < r.start)
                && inside(t.packets[i - 1].range())
        })
    }
    /// Forget holes that are none, once the packets are known.
    pub fn settle(&mut self) {
        let mut holes = std::mem::take(&mut self.holes);
        holes.0.retain(|r| !self.padded(r));
        self.holes = holes
    }
    /// Note where the file ends early, given its true size.
    pub fn truncated(&mut self, len: u64, expected: u64) {
        self.expected = self.expected.max(expected);
        if expected > len {
            self.damaged = true;
            self.holes.add(len..expected)
        }
    }
}
pub(crate) const COUNT: usize = 8_000_000;
pub(crate) const START: &str = "The start of this file, which describes its contents, is missing. \
                                Download the beginning of the file first";
pub(crate) fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |n, &v| n << 8 | v as u64)
}
/// Whether parts of a file are missing.
pub(crate) fn holes(path: &std::path::Path) -> Option<bool> {
    let mut input = Input::new(Box::new(crate::system::MediaFile::open(path).ok()?))?;
    Some(Holes::scan(&mut input, false)?.any())
}
/// The description of a file, nothing for unknown formats, or the reason why
/// a known one cannot play.
pub(crate) fn open(input: &mut Input, name: &str, suspect: bool) -> Result<Option<Layout>, String> {
    let holes = Holes::scan(input, suspect).ok_or("Open cancelled")?;
    let head = input.peek(0, 4096).to_vec();
    let extension = name.rsplit('.').next().unwrap_or("");
    let probe = Probe {
        head: &head,
        extension,
        blank: head.iter().all(|&b| b == 0),
    };
    let Some(layout) = probe.container(input, &holes) else {
        return match mp4::parse(input, holes) {
            Some(layout) => Ok(Some(layout)),
            None => {
                index::active().ok_or("Open cancelled")?;
                Err(mp4::reason(input))
            }
        };
    };
    settle(input, layout, holes)
}

struct Probe<'a> {
    head: &'a [u8],
    extension: &'a str,
    blank: bool,
}

impl Probe<'_> {
    fn is(&self, list: &[&str]) -> bool {
        list.iter().any(|e| self.extension.eq_ignore_ascii_case(e))
    }

    /// MP4 consumes the hole map itself. Return control to the caller there.
    fn container(&self, input: &mut Input, holes: &Holes) -> Option<Option<Layout>> {
        let head = self.head;
        let blank = self.blank;
        Some(
            if head.starts_with(&[26, 69, 223, 163])
                || blank && self.is(&["mkv", "webm", "mka", "mk3d"])
            {
                mkv::parse(input)
            } else if let Some(layout) =
                raw::digital(input, head, self.is(&["dts", "dtshd", "cpt"]))
            {
                Some(layout)
            } else if head.starts_with(b"FLV") || blank && self.is(&["flv"]) {
                flv::parse(input)
            } else if head.starts_with(b"DKIF") {
                raw::ivf(input)
            } else if head.starts_with(b"OggS") {
                ogg::parse(input)
            } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ")
                || blank && self.is(&["avi", "divx"])
            {
                avi::parse(input)
            } else if mp4::matches(head)
                || blank && self.is(&["mp4", "m4v", "mov", "m4a", "3gp", "m4b"])
            {
                return None;
            } else {
                self.stream(input, holes)
            },
        )
    }
    fn stream(&self, input: &mut Input, holes: &Holes) -> Option<Layout> {
        let head = self.head;
        let blank = self.blank;
        if let Some(step) = ts::step(input, blank) {
            ts::transport(input, step)
        } else if head.starts_with(&[0, 0, 1, 0xba])
            || blank && self.is(&["mpg", "mpeg", "vob", "m2p", "vro"])
        {
            ts::program(input)
        } else if mxf::start(input.peek(0, 1 << 16)).is_some() || self.is(&["mxf"]) {
            mxf::parse(input)
        } else if dv::tape(head).is_some() || self.is(&["dv", "dif"]) {
            dv::parse(input)
        } else if dv::avid(head).is_some() || self.is(&["dnxhd", "dnxhr"]) {
            dv::dnx(input)
        } else if self.is(&["obu"]) || head.starts_with(&[0x12, 0, 0x0a]) {
            raw::obu(input)
        } else {
            self.recover(input, holes)
        }
    }
    fn recover(&self, input: &mut Input, holes: &Holes) -> Option<Layout> {
        let found = match raw::elementary(input, self.head) {
            None if holes.any() => raw::sound(input),
            v => v,
        };
        // Damage may cover the start. The name tells what to look for.
        match found {
            None if self.is(&["ts", "m2ts", "mts", "m2t", "tp", "trp"]) => {
                ts::step(input, true).and_then(|step| ts::transport(input, step))
            }
            None if self.is(&["mpg", "mpeg", "vob", "m2p", "vro"]) => ts::program(input),
            None if self.is(&["mkv", "webm", "mka", "mk3d"]) => mkv::parse(input),
            None if self.is(&["avi", "divx"]) => avi::parse(input),
            None if self.is(&["flv"]) => flv::parse(input),
            v => v,
        }
    }
}

fn settle(input: &Input, layout: Option<Layout>, holes: Holes) -> Result<Option<Layout>, String> {
    index::active().ok_or("Open cancelled")?;
    let lead = holes
        .0
        .first()
        .filter(|r| r.start == 0)
        .map_or(0, |r| r.end);
    let Some(mut layout) = layout else {
        return if lead > 0 {
            Err(START.into())
        } else {
            Ok(None)
        };
    };
    estimate_length(&mut layout, &holes, lead, input.len);
    for r in holes.0 {
        if !layout.padded(&r) {
            layout.damaged = true;
            layout.holes.add(r)
        }
    }
    Ok(Some(layout))
}

fn estimate_length(layout: &mut Layout, holes: &Holes, lead: u64, len: u64) {
    // Streams without an index only show how much is missing at their ends by
    // their average rate.
    let tail = holes.0.last().filter(|r| r.end >= len);
    let tail = tail.map_or(len, |r| r.start);
    if (lead > 0 || tail < len)
        && (!layout.lead || matches!(layout.format, "Ogg" | "OGM"))
        && let Some(t) = layout.tracks.iter().find(|t| !t.packets.is_empty())
    {
        let times = || t.packets.iter().map(|p| p.time).filter(|t| t.is_finite());
        let first = times().fold(f64::MAX, f64::min);
        let span = times().fold(f64::MIN, f64::max) - first;
        if span > 0. && tail > lead {
            let pace = span / (tail - lead) as f64;
            if lead > 0 {
                layout.origin = Some(first - lead as f64 * pace)
            }
            if tail < len {
                layout.duration = len as f64 * pace
            }
        }
    }
}
#[test]
fn holes_are_found_exactly() {
    let mut data = vec![7u8; 1 << 20];
    data[100 * 4096..180 * 4096].fill(0);
    data[250 * 4096..].fill(0);
    data[9000..9100].fill(0);
    let mut input = Input::new(Box::new(std::io::Cursor::new(data.clone()))).unwrap();
    let holes = Holes::scan(&mut input, false).unwrap();
    assert_eq!(
        holes.ranges(),
        [100 * 4096..180 * 4096, 250 * 4096..256 * 4096]
    );
    assert!(holes.hit(180 * 4096 - 1..180 * 4096 + 5));
    assert!(!holes.hit(180 * 4096..250 * 4096));
    let mut input = Input::new(Box::new(std::io::Cursor::new(vec![1u8; 1 << 20]))).unwrap();
    assert!(!Holes::scan(&mut input, true).unwrap().any());
    let found = input.find(5, 1 << 20, 4, |b| b.starts_with(&[1, 1]));
    assert_eq!(found, Some(5));
}
