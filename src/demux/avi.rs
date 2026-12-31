// RIFF AVI with OpenDML extensions. The data chunks are walked directly, so
// a missing index does not matter.
use super::{
    start::{Index, Walk},
    *,
};
use crate::{le, short, wave_format};
/// Codec and trailing private data of a bitmap header.
pub fn picture(f: &[u8]) -> Option<(Codec, Vec<u8>)> {
    let four: [u8; 4] = f.get(16..20)?.try_into().ok()?;
    let upper = four.map(|c| c.to_ascii_uppercase());
    let name = |s: &str| Codec::Other(s.into());
    let codec = match &upper {
        b"H264" | b"X264" | b"AVC1" | b"DAVC" | b"VSSH" | b"SMV2" | b"Q264" | b"V264" | b"GAVC"
        | b"UMSV" | b"TSHD" => Codec::Avc,
        b"HEVC" | b"H265" | b"X265" | b"HVC1" | b"HEV1" => Codec::Hevc,
        b"VVC1" | b"H266" => Codec::Vvc,
        b"MJPG" | b"JPEG" | b"AVRN" | b"LJPG" | b"DMB1" | b"IJPG" | b"JPGL" => Codec::Jpeg,
        b"MPG1" | b"MPG2" | b"MPEG" | b"MPG4" if &upper != b"MPG4" => Codec::Mpeg,
        [1..=2, 0, 0, 0x10] => Codec::Mpeg,
        b"VP60" | b"VP61" | b"VP62" => Codec::Vp6(Form::Upturned),
        b"VP6F" | b"FLV4" => Codec::Vp6(Form::Flash),
        b"VP6A" => Codec::Vp6(Form::Alpha),
        b"VP80" => Codec::Vp8,
        b"VP90" => Codec::Vp9,
        b"AV01" => Codec::Av1,
        b"WVC1" | b"WMV3" => Codec::Vc1,
        b"I420" | b"IYUV" | b"YV12" | b"YUY2" | b"UYVY" | b"YUYV" | b"NV12" | b"Y800" | b"GREY"
        | b"HDYC" | b"Y42T" | b"YV16" | b"YVYU" | b"NV21" | b"Y422" | b"V210" | b"UYNV"
        | b"YUNV" | b"Y42B" | b"I422" | b"422P" | b"YV24" | b"I444" | b"444P" | b"Y41B"
        | b"P010" | b"P210" | b"Y8  " => Codec::Raw(upper),
        [0, 0, 0, 0] | b"DIB " | b"RGB " | b"RAW " => Codec::Raw([0; 4]),
        [3, 0, 0, 0] => Codec::Raw([0; 4]),
        b"XVID"
        | b"DIVX"
        | b"DX50"
        | b"FMP4"
        | b"MP4V"
        | b"MP4S"
        | b"3IV2"
        | b"RMP4"
        | b"M4S2"
        | b"XVIX"
        | b"UMP4"
        | b"SIPP"
        | b"ZMP4"
        | b"SMP4"
        | b"SEDG"
        | b"DM4V"
        | b"DIGI"
        | b"INMC"
        | b"BLZ0"
        | b"DXGM"
        | b"EPHV"
        | b"EM4A"
        | b"M4CC"
        | b"MVXM"
        | b"PM4V"
        | b"NDIG"
        | b"FFDS"
        | b"FVFW"
        | b"WAWV"
        | b"DYM4"
        | b"FMVD"
        | b"HDX4"
        | b"LMP4"
        | b"VSPX"
        | b"WV1F"
        | [4, 0, 0, 0] => Codec::Mpeg4(Flavour::Mpeg4(upper)),
        b"H263" | b"S263" | b"U263" | b"M263" | b"L263" | b"LSVX" | b"T263" | b"VX1K" | b"ZYGO"
        | b"ILVR" | b"X263" => Codec::Mpeg4(Flavour::H263(upper)),
        b"I263" => Codec::Mpeg4(Flavour::Intel),
        b"FLV1" => Codec::Mpeg4(Flavour::Flash),
        b"MPG4" | b"MP41" => Codec::Mpeg4(Flavour::Microsoft(1)),
        b"MP42" | b"DIV2" => Codec::Mpeg4(Flavour::Microsoft(2)),
        b"MP43" | b"MPG3" | b"DIV3" | b"DIV4" | b"DIV5" | b"DIV6" | b"DVX1" | b"DVX3" | b"AP41"
        | b"AP40" | b"COL0" | b"COL1" => Codec::Mpeg4(Flavour::Microsoft(3)),
        b"HFYU" | b"FFVH" => Codec::Huff,
        b"FFV1" => Codec::Ffv1,
        b"ULRG" | b"ULRA" | b"ULY0" | b"ULY2" | b"ULY4" | b"ULH0" | b"ULH2" => name("Ut Video"),
        b"DVSD" | b"DVCP" | b"DV25" | b"DV50" | b"DVHD" | b"DVH1" | b"DVC " | b"DVCS" | b"DVIS"
        | b"CDVC" | b"CDVH" | b"CDV5" | b"PDVC" | b"SL25" | b"AVD1" | b"DVPP" => Codec::Dv,
        b"DVSL" | b"SLDV" => name("DV with long play compression"),
        b"AVDN" | b"AVDH" => Codec::Dnx,
        b"APCN" | b"APCH" | b"APCS" | b"APCO" | b"AP4H" | b"AP4X" => {
            return Some((Codec::Prores, four.to_ascii_lowercase().to_vec()));
        }
        b"CVID" => name("Cinepak"),
        b"IV31" | b"IV32" | b"IV41" | b"IV50" => name("Indeo"),
        b"WMV1" => Codec::Mpeg4(Flavour::Microsoft(4)),
        b"WMV2" => Codec::Mpeg4(Flavour::Microsoft(5)),
        b"MSVC" | b"CRAM" | b"WHAM" => name("Microsoft Video 1"),
        b"MRLE" | [1..=2, 0, 0, 0] => name("Microsoft RLE"),
        b"MAGY" | b"M8RG" | b"M8Y0" => name("MagicYUV"),
        b"LAGS" => name("Lagarith"),
        b"TSCC" | b"TSC2" => name("TechSmith"),
        b"THEO" => Codec::Theora,
        b"VP30" | b"VP31" => return Some((Codec::Theora, b"VP3".to_vec())),
        b"PNG1" | b"MPNG" => name("PNG"),
        _ => name("Unknown video"),
    };
    Some((codec, f.get(40..).unwrap_or_default().to_vec()))
}
/// Codec, private data and sample layout of a WAVE format.
pub fn sound(f: &[u8]) -> Option<(Codec, Vec<u8>, Option<pcm::Format>)> {
    // A plain PCM header may lack the length of its extension.
    let mut padded = f.to_vec();
    padded.resize(padded.len().max(18), 0);
    let format = wave_format(&padded)?;
    let tail = format.get(18..).unwrap_or_default().to_vec();
    let name = |s: &str| Codec::Other(s.into());
    let codec = match short(&format, 0)? {
        1 | 2 | 3 | 6 | 7 | 0x11 => {
            return Some(match pcm::Format::wave(&padded) {
                Some(p) => (Codec::Pcm, tail, Some(p)),
                None => (name("Unusual PCM"), tail, None),
            });
        }
        0x50 | 0x55 => Codec::Mpa,
        0x2000 => Codec::Dolby,
        0xff | 0x1600 | 0x706d | 0xa106 | 0x4143 => Codec::Aac,
        0xf1ac => Codec::Flac,
        0x6c61 => Codec::Alac,
        0x2001 => Codec::Dts,
        0x160..=0x163 | 10 => name("Windows Media Audio"),
        0x674f..=0x6771 => name("Vorbis in AVI"),
        _ => name("Unknown audio"),
    };
    Some((codec, tail, None))
}
const LOST: &str = "Unknown";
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
        pos: u64,
        n: usize,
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
/// List the chunks again from the old style index of a damaged file.
fn indexed(
    input: &mut Input,
    layout: &mut Layout,
    states: &mut [State],
    movi: Option<u64>,
    place: u64,
) -> Option<Vec<Vec<(u64, u64, u32)>>> {
    let index = input
        .get(place & ((1 << 40) - 1), (place >> 40) as usize)?
        .to_vec();
    let entries: Vec<(usize, u64, usize)> = index
        .as_chunks::<16>()
        .0
        .iter()
        .filter_map(|e| {
            let digit = |v: u8| v.is_ascii_digit().then(|| (v - 48) as usize);
            let i = digit(e[0])? * 10 + digit(e[1])?;
            (i < states.len() && &e[2..4] != b"pc").then_some(())?;
            Some((i, le(e, 8)? as u64, le(e, 12)?))
        })
        .collect();
    let mut holds = |base: i64, e: &(usize, u64, usize)| {
        let Some(pos) = base.checked_add(e.1 as i64).filter(|&p| p >= 0) else {
            return false;
        };
        let h = input.peek(pos as u64, 8);
        h.len() == 8
            && h[..2] == [48 + (e.0 / 10) as u8, 48 + (e.0 % 10) as u8]
            && le(h, 4) == Some(e.2)
    };
    // Offsets count from the list or from the start of the file. If the
    // start is lost, a chunk that was found tells.
    let mut bases = vec![movi.unwrap_or(0) as i64, 0];
    for t in layout.tracks.iter() {
        for p in t.packets.iter().rev().take(2) {
            for e in entries
                .iter()
                .rev()
                .filter(|e| e.2 == p.size as usize)
                .take(20)
            {
                bases.push(p.pos as i64 - 8 - e.1 as i64)
            }
        }
    }
    let step = (entries.len() / 40).max(1);
    let score = |base: i64, holds: &mut dyn FnMut(i64, &(usize, u64, usize)) -> bool| {
        entries
            .iter()
            .step_by(step)
            .filter(|e| holds(base, e))
            .count()
    };
    // Chunks of equal size fit at several places. The first guess is best.
    let (mut best, mut base) = (0, 0);
    for b in bases {
        let n = score(b, &mut holds);
        if n > best {
            (best, base) = (n, b)
        }
    }
    if best == 0 {
        return None;
    }
    let mut chunks = vec![vec![]; states.len()];
    let mut lost = vec![];
    for (t, s) in layout.tracks.iter_mut().zip(states.iter_mut()) {
        t.packets.clear();
        (s.units, s.bytes, s.gaps) = (0, 0, 0)
    }
    for (k, e) in entries.iter().enumerate() {
        if k % 1024 == 0 {
            index::active()?
        }
        let (t, s) = (&mut layout.tracks[e.0], &mut states[e.0]);
        let pos = (base + e.1 as i64).max(0) as u64 + 8;
        let there = holds(base, e);
        if !there {
            lost.push(pos..pos + e.2 as u64);
            s.gaps = 1;
            if t.codec.audio() {
                s.units += 1;
                s.bytes += e.2 as u64;
                continue;
            }
        }
        let broken = there && std::mem::take(&mut s.gaps) > 0;
        s.chunk(t, &mut chunks[e.0], pos, e.2, broken)
    }
    if let Some(last) = lost.pop() {
        layout.holes.0.extend(lost);
        layout.holes.add(last)
    }
    Some(chunks)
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
        let end = self.end;
        let Self {
            layout,
            states,
            pos,
            frames,
            gaps,
            seen,
            chunks,
            places,
            lost,
            described,
            after,
            more,
            ..
        } = self;
        let h = input.peek(*pos, 12);
        let id: [u8; 4] = h[..4].try_into().unwrap();
        let n = le(h, 4)? as u64;
        let next = *pos + 8 + n + n % 2;
        let kind = h.get(8..12).unwrap_or_default();
        match &id {
            b"RIFF" if matches!(kind, b"AVI " | b"AVIX" | b"AVI\x19") => {
                if n > 4 {
                    layout.expected = layout.expected.max(*pos + 8 + n)
                }
                *pos += 12;
                return Some(());
            }
            b"LIST" if matches!(kind, b"movi" | b"rec " | b"hdrl" | b"odml") => {
                if kind == b"movi" && places[0].is_none() {
                    places[0] = Some(*pos + 8);
                    *after = next
                }
                *pos += 12;
                return Some(());
            }
            b"avih" if n >= 40 => {
                let b = input.get(*pos + 8, 40)?;
                *frames = le(b, 16)?;
                *pos = next;
                return Some(());
            }
            b"dmlh" if n >= 4 => {
                *frames = (*frames).max(le(input.get(*pos + 8, 4)?, 0)?);
                *pos = next;
                return Some(());
            }
            // Among the chunks it is left from another file.
            b"LIST" if kind == b"strl" && n < 1 << 24 && *seen == 0 => {
                *described = true;
                let data = input.get(*pos + 12, n as usize - 4)?.to_vec();
                if let Some((mut t, s)) = describe(&data) {
                    t.id = layout.tracks.len();
                    let mut lists = crate::chunks(&data, false);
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
                *pos = next;
                return Some(());
            }
            b"LIST" if kind == b"INFO" && n < 1 << 20 => {
                let data = input.get(*pos + 12, n as usize - 4)?.to_vec();
                for (k, v) in crate::chunks(&data, false) {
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
                *pos = next;
                return Some(());
            }
            b"idx1" if places[1].is_none() && next <= end + 1 => {
                places[1] = Some((*pos + 8) | n << 40);
                *pos = next;
                return Some(());
            }
            b"JUNK" | b"LIST" | b"idx1" | b"RIFF" | b"INFO" | b"vprp" | b"strn" | b"indx"
            | b"IDIT" | b"strh" | b"strf" | b"strd"
                if next <= end + 1 =>
            {
                *pos = next;
                return Some(());
            }
            [b'i', b'x', b'0'..=b'9', b'0'..=b'9'] => {
                *pos = next;
                return Some(());
            }
            _ => (),
        }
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
            return Some(());
        }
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
            *pos + 8,
            n.min((end - *pos - 8) as usize),
            broken,
        );
        *pos = next;
        Some(())
    }
    fn finish(self, input: &mut Input) -> Option<Layout> {
        let Self {
            mut layout,
            mut states,
            end,
            frames,
            seen,
            mut chunks,
            places,
            mut lost,
            ..
        } = self;
        // The index still knows the chunks that are missing. With fewer than were
        // found it is that of another file.
        if layout.damaged
            && let Some(at) = places[1]
            && (at >> 44) as usize >= seen
            && let Some(found) = indexed(input, &mut layout, &mut states, places[0], at)
        {
            chunks = found;
            lost.clear()
        }
        let expected = layout.expected;
        if frames > 0
            && let Some(s) = states
                .iter()
                .zip(&layout.tracks)
                .find(|(_, t)| t.codec.video())
        {
            let total = frames.max(s.0.length) as f64 * s.0.scale / s.0.rate;
            if expected > end + 1 || layout.damaged {
                layout.duration = total
            }
        }
        spread(&mut layout, &lost, end);
        if expected > end + 1 {
            layout.truncated(end, expected)
        }
        for ((t, s), chunks) in layout.tracks.iter_mut().zip(&states).zip(chunks) {
            let framed = matches!(t.codec, Codec::Mpa | Codec::Dolby | Codec::Dts)
                || t.codec == Codec::Aac && t.private.len() < 2;
            if framed {
                t.joined = Some(Joined::Chunks(chunks));
                let times: Vec<_> = t.packets.iter().map(|p| (p.time, p.broken)).collect();
                frames::sound(input, t, &times, s.size > 0)?
            } else if matches!(
                t.codec,
                Codec::Avc
                    | Codec::Hevc
                    | Codec::Vvc
                    | Codec::Mpeg
                    | Codec::Vp8
                    | Codec::Vp6(_)
                    | Codec::Vp9
                    | Codec::Av1
                    | Codec::Vc1
                    | Codec::Mpeg4(_)
            ) {
                frames::order(input, t)?
            }
        }
        let tapes = layout.tracks.iter().filter(|t| t.tag == "iavs");
        let sound: Option<Vec<_>> = tapes.map(|t| dv::voices(input, t)).collect();
        layout.tracks.extend(sound?.into_iter().flatten());
        layout.origin = layout.damaged.then_some(0.);
        layout
            .tracks
            .iter()
            .any(|t| !t.packets.is_empty())
            .then_some(layout)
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
        (count > 0).then(|| s.start + count as f64 * s.scale / s.rate)
    }
    fn index(&self, input: &mut Input) -> Option<Box<dyn Index>> {
        Some(Box::new(List::read(self, input)?))
    }
}
/// A chunk that an index lists.
struct Entry {
    stream: usize,
    /// Where its data begins.
    pos: u64,
    size: usize,
    key: bool,
}
/// The index of an undamaged file.
struct List {
    start: Reader,
    entries: Vec<Entry>,
    end: f64,
}
impl List {
    fn read(reader: &Reader, input: &mut Input) -> Option<Self> {
        let count = reader.states.len();
        let mut entries = vec![];
        let stream = |b: &[u8]| {
            let digit = |v: u8| v.is_ascii_digit().then(|| (v - 48) as usize);
            Some(digit(b[0])? * 10 + digit(b[1])?).filter(|&i| i < count && &b[2..4] != b"pc")
        };
        for &(pos, size) in &reader.more {
            // Offsets count from a place that every part names.
            let b = input.get(pos, size.min(32 << 20))?;
            let base = le(b, 20)? as u64 | (le(b, 24)? as u64) << 32;
            let i = stream(b.get(16..20)?)?;
            if short(b, 8)? != 2 || b[11] != 1 {
                return None;
            }
            for e in b.get(32..)?.as_chunks::<8>().0.iter().take(le(b, 12)?) {
                let size = le(e, 4)?;
                entries.push(Entry {
                    stream: i,
                    pos: base.checked_add(le(e, 0)? as u64)?,
                    size: size & 0x7fff_ffff,
                    key: size >> 31 == 0,
                })
            }
            if entries.len() > COUNT {
                return None;
            }
        }
        if entries.is_empty() {
            let mut pos = reader.after;
            let size = loop {
                let h = input.get(pos, 8)?;
                let n = le(h, 4)?;
                match &h[..4] {
                    b"idx1" => break n,
                    b"JUNK" | b"LIST" => pos += (8 + n + n % 2) as u64,
                    _ => return None,
                }
            };
            for e in input.get(pos + 8, size)?.as_chunks::<16>().0 {
                if let Some(i) = stream(e) {
                    entries.push(Entry {
                        stream: i,
                        pos: le(e, 8)? as u64,
                        size: le(e, 12)?,
                        key: le(e, 4)? & 16 != 0,
                    })
                }
            }
            // Offsets count from the list or from the start of the file.
            let firsts = reader.chunks.iter().flat_map(|c| c.first());
            let first = firsts.map(|c| c.1).min()?;
            let own = entries.iter().find(|e| e.size > 0)?.pos;
            for e in &mut entries {
                e.pos = (e.pos + first).checked_sub(own)?
            }
        }
        entries.sort_by_key(|e| e.pos);
        // It has to be the index of this file.
        let mut holds = |e: &Entry| {
            let h = input.peek(e.pos.saturating_sub(8), 8);
            h.len() == 8 && stream(h) == Some(e.stream) && le(h, 4) == Some(e.size)
        };
        for part in entries.chunks((entries.len() / 12).max(1)) {
            if !holds(&part[0]) || !holds(part.last()?) {
                return None;
            }
        }
        for (i, known) in reader.chunks.iter().enumerate() {
            let mut listed = entries.iter().filter(|e| e.stream == i && e.size > 0);
            let same = |c: &(u64, u64, u32)| {
                let e = listed.next();
                e.is_some_and(|e| e.pos == c.1 && e.size == c.2 as usize)
            };
            if !known.iter().all(same) {
                return None;
            }
        }
        let mut start = reader.clone();
        start.chunks.fill(vec![]);
        for (t, s) in start.layout.tracks.iter_mut().zip(&mut start.states) {
            t.packets.clear();
            (s.units, s.bytes, s.gaps) = (0, 0, start.gaps)
        }
        let mut new = Self {
            start,
            entries,
            end: 0.,
        };
        new.end = new.at(u64::MAX).last();
        Some(new)
    }
    /// Reads from the chunk with this data on.
    fn at(&self, pos: u64) -> Reader {
        let mut new = self.start.clone();
        for e in self.entries.iter().take_while(|e| e.pos < pos) {
            let s = &mut new.states[e.stream];
            s.units += 1;
            s.bytes += e.size as u64
        }
        new.pos = pos.saturating_sub(8);
        new
    }
}
impl Index for List {
    fn from(&self, _: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)> {
        let tracks = &self.start.layout.tracks;
        let video = tracks.iter().position(|t| t.codec.video())?;
        let mut state = self.start.states[video].clone();
        let mut place = None;
        for e in self.entries.iter().filter(|e| e.stream == video) {
            if place.is_some() && state.time(&tracks[video]) > time {
                break;
            }
            if e.key || place.is_none() || tracks[video].codec.intra() {
                place = Some((e.pos, state.units > 0))
            }
            state.units += 1
        }
        let (pos, inside) = place?;
        // Sound that belongs to the first picture comes before it.
        let pos = match inside {
            true => pos,
            false => self.entries.first()?.pos,
        };
        Some((Box::new(self.at(pos)), inside))
    }
    fn end(&self) -> f64 {
        self.end
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish(input)
}
/// Without an index only the size of a missing part tells how long it was.
/// Move what follows it by that time, all tracks together.
fn spread(layout: &mut Layout, lost: &[(u64, u64)], end: u64) {
    let place = |t: &Track, at: u64| t.packets.partition_point(|p| p.pos < at);
    // Runs of data with their time in every track.
    let starts = [0].into_iter().chain(lost.iter().map(|l| l.1));
    let ends = lost.iter().map(|l| l.0).chain([end]);
    let runs: Vec<(u64, u64, f64)> = starts
        .zip(ends)
        .map(|(a, b)| {
            let time = |t: &Track| {
                let p = &t.packets[place(t, a)..place(t, b)];
                p.last()
                    .map_or(0., |l| l.time + l.length as f64 - p[0].time)
            };
            (a, b, layout.tracks.iter().map(time).fold(0., f64::max))
        })
        .collect();
    let missing: u64 = lost.iter().map(|l| l.1 - l.0).sum();
    let known: f64 = runs.iter().map(|r| r.2).sum();
    if missing == 0 || known <= 0. {
        return;
    }
    let rate = if layout.duration > known {
        (layout.duration - known) / missing as f64
    } else {
        known / runs.iter().map(|r| r.1 - r.0).sum::<u64>().max(1) as f64
    };
    let mut clock = 0.;
    for (k, &(a, b, length)) in runs.iter().enumerate() {
        if k > 0 {
            clock += (lost[k - 1].1 - lost[k - 1].0) as f64 * rate;
            for t in &mut layout.tracks {
                let part = place(t, a)..place(t, b);
                let part = &mut t.packets[part];
                let Some(first) = part.first().map(|p| p.time) else {
                    continue;
                };
                for p in part {
                    p.time += clock - first
                }
            }
        }
        clock += length
    }
    if layout.duration == 0. {
        layout.duration = clock
    }
}
fn guess(b: &[u8]) -> Option<Track> {
    if let Some(codec) = crate::camera::guess(b) {
        return Some(Track::new(codec, "recovered"));
    }
    if b.starts_with(&[0xff, 0xd8]) {
        return Some(Track::new(Codec::Jpeg, "recovered"));
    }
    if b.starts_with(&[0, 0, 1, 0xb3]) {
        return Some(Track::new(Codec::Mpeg, "recovered"));
    }
    // The code of a picture cannot begin a unit of the codecs below.
    if b.starts_with(&[0, 0, 1, 0xb6]) || b.starts_with(&[0, 0, 1]) && raw::is_part_2(b) {
        return Some(Track::new(
            Codec::Mpeg4(Flavour::Mpeg4([0; 4])),
            "recovered",
        ));
    }
    if b.starts_with(&[0, 0, 1]) || b.starts_with(&[0, 0, 0, 1]) {
        let codec = if raw::is_hevc(b) {
            Codec::Hevc
        } else if raw::is_vvc(b) {
            Codec::Vvc
        } else {
            Codec::Avc
        };
        return Some(Track::new(codec, "recovered"));
    }
    None
}
/// Shape of the pixels from the video properties.
fn shape(b: &[u8]) -> Option<f64> {
    let (h, w) = (short(b, 20)?, short(b, 22)?);
    let (cols, rows) = (le(b, 24)?, le(b, 28)?);
    (w * h * cols * rows > 0).then(|| (w * rows) as f64 / (h * cols) as f64)
}
fn describe(b: &[u8]) -> Option<(Track, State)> {
    let find = |key: &[u8]| crate::chunks(b, false).find(|c| c.0 == key).map(|c| c.1);
    let h = find(b"strh")?;
    let f = find(b"strf")?;
    let mut s = State {
        scale: (le(h, 20)? as f64).max(1.),
        rate: (le(h, 24)? as f64).max(1.),
        start: 0.,
        size: le(h, 44)?,
        average: 0,
        units: 0,
        bytes: 0,
        length: le(h, 32)?,
        gaps: 0,
    };
    let start = le(h, 28)? as f64 * s.scale / s.rate;
    if start < 3600. {
        s.start = start
    }
    let kind = h.get(..4)?;
    let mut t = match kind {
        b"vids" => {
            let (codec, private) = picture(f)?;
            let four = String::from_utf8_lossy(f.get(16..20)?).replace('\0', "");
            let mut t = Track::new(codec, four);
            t.private = private;
            if matches!(t.codec, Codec::Raw(_)) {
                // Bit depth, row order and palette are needed for display.
                t.private = f.to_vec()
            }
            let height = le(f, 8)? as u32 as i32;
            t.size = [le(f, 4)?, height.unsigned_abs() as usize];
            t.shape = find(b"vprp").and_then(shape);
            t.bits = short(f, 14)?;
            t.fps = s.rate / s.scale;
            if !(0.01..=1000.).contains(&t.fps) {
                t.fps = 25.;
                (s.rate, s.scale) = (25., 1.)
            }
            t
        }
        // Frames of a tape with their sound.
        b"iavs" => {
            let mut t = Track::new(Codec::Dv, "iavs");
            t.fps = s.rate / s.scale;
            t
        }
        b"auds" => {
            let (codec, private, format) = sound(f)?;
            let mut t = Track::new(codec, format!("{:#06x}", short(f, 0)?));
            t.private = private;
            t.pcm = format;
            t.channels = short(f, 2)?;
            t.rate = le(f, 4)?;
            t.bits = short(f, 14)?;
            s.average = le(f, 8)?;
            if t.pcm.is_some() || s.size == 1 && s.average == 0 {
                s.size = s.size.max(1);
                if let Some(p) = &t.pcm {
                    s.average = p.stride * p.rate / p.unit.max(1)
                }
            }
            t
        }
        _ => Track::new(
            Codec::Other(match kind {
                b"txts" => "Subtitles".into(),
                _ => "Data".into(),
            }),
            String::from_utf8_lossy(kind),
        ),
    };
    if let Some(n) = find(b"strn") {
        t.name = String::from_utf8_lossy(n).trim_matches('\0').into()
    }
    Some((t, s))
}
