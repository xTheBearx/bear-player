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
use std::ops::Range;

mod input;
mod probe;
pub(crate) use input::{Holes, Input, Source};
pub(crate) use probe::{holes, open};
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
