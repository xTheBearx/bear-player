// Matroska and WebM. Clusters are walked block by block, so neither an index
// nor known sizes are needed, and the walk resumes at the next cluster after
// missing data.
use super::{
    start::{Index, Walk},
    *,
};
use crate::{
    chapters,
    containers::{element, elements, vint},
    mix, text,
};
const SEGMENT: usize = 0x18538067;
const CLUSTER: usize = 0x1f43b675;
fn uint(b: &[u8]) -> Option<u64> {
    (b.len() <= 8).then(|| number(b))
}
fn float(b: &[u8]) -> Option<f64> {
    match b.len() {
        4 => Some(f32::from_bits(number(b) as u32) as f64),
        8 => Some(f64::from_bits(number(b))),
        _ => None,
    }
}
fn string(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.len().min(4096)])
        .trim_matches('\0')
        .to_string()
}
/// Identifier, body and end. An unknown length is reported as `None`.
pub fn header(input: &mut Input, pos: u64) -> Option<(usize, u64, Option<u64>)> {
    let b = input.peek(pos, 16);
    let whole = b.len();
    let mut s = b;
    let id = vint(&mut s, true)?;
    let width = s.first()?.leading_zeros() + 1;
    let len = vint(&mut s, false)? as u64;
    let start = pos + (whole - s.len()) as u64;
    let unknown = len == (1u64 << (7 * width)) - 1;
    Some((id, start, (!unknown).then(|| start.saturating_add(len))))
}
/// Elements inside a cluster.
fn child(id: usize) -> bool {
    matches!(
        id,
        0xe7 | 0xa3 | 0xa0 | 0xab | 0xa7 | 0xec | 0xbf | 0x5854 | 0xaf
    )
}
/// The next block after damage inside a cluster.
fn resume(input: &mut Input, mut from: u64, limit: u64) -> Option<u64> {
    loop {
        index::active()?;
        let p = input.find(from, limit, 16, |b| {
            // A block, or a group which begins with one.
            b[0] == 0xa3 && b.len() > 12
                || b[0] == 0xa0 && b[1..].iter().take(9).any(|&v| v == 0xa1)
                || b.starts_with(&[0x1f, 0x43, 0xb6, 0x75])
        })?;
        if input.peek(p, 1) == [0x1f] {
            return Some(p);
        }
        if let Some((_, _, Some(e))) = header(input, p)
            && e <= limit
            && (e == limit || header(input, e).is_some_and(|h| child(h.0)))
        {
            return Some(p);
        }
        from = p + 1
    }
}
/// Sizes of the frames which share a block. The last fills what is left.
pub fn lace(b: &[u8], mode: u8) -> Option<(usize, Vec<usize>)> {
    let total = b.len();
    let mut s = b;
    let count = *s.split_off_first()? as usize;
    let mut sizes = vec![];
    match mode {
        2 => {
            for _ in 0..count {
                let mut n = 0;
                loop {
                    let v = *s.split_off_first()?;
                    n += v as usize;
                    if v != 255 {
                        break;
                    }
                }
                sizes.push(n)
            }
        }
        4 => {
            if s.len() % (count + 1) != 0 {
                return None;
            }
            sizes = vec![s.len() / (count + 1); count]
        }
        6 => {
            let mut n = 0i64;
            for i in 0..count {
                let width = s.first()?.leading_zeros() as i64 + 1;
                let v = vint(&mut s, false)? as i64;
                n = if i == 0 {
                    v
                } else {
                    n + v - ((1 << (7 * width - 1)) - 1)
                };
                sizes.push(usize::try_from(n).ok()?)
            }
        }
        _ => return None,
    }
    let last = s.len().checked_sub(sizes.iter().sum())?;
    sizes.push(last);
    sizes
        .iter()
        .all(|&n| n > 0)
        .then_some((total - s.len(), sizes))
}
#[derive(Clone)]
struct State {
    id: usize,
    delay: f64,
    /// Default duration of a frame.
    step: f64,
    zipped: bool,
    /// Gaps in the file seen by this track.
    gaps: usize,
    styles: std::collections::HashMap<String, String>,
}
/// Shape of the pixels from the size the picture is to be shown at.
fn shape(video: &[u8], size: [usize; 2]) -> Option<f64> {
    let get = |id| element(video, id).and_then(uint).map(|v| v as f64);
    let cut = |a, b| get(a).unwrap_or(0.) + get(b).unwrap_or(0.);
    let w = size[0] as f64 - cut(0x54cc, 0x54dd);
    let h = size[1] as f64 - cut(0x54bb, 0x54aa);
    let (a, b) = match (get(0x54b0), get(0x54ba)) {
        (None, None) => return None,
        (a, b) => (a.unwrap_or(w), b.unwrap_or(h)),
    };
    // Unit 4 is unknown. All others give the ratio.
    (get(0x54b2) != Some(4.) && w > 0. && h > 0. && a > 0. && b > 0.).then(|| a / b * h / w)
}
fn describe(track: &[u8]) -> Option<(Track, State)> {
    let num = |key| element(track, key).and_then(uint);
    let name = string(element(track, 0x86)?);
    let private = element(track, 0x63a2).unwrap_or_default();
    let video = element(track, 0xe0).unwrap_or_default();
    let audio = element(track, 0xe1).unwrap_or_default();
    let value = |b, key| element(b, key).and_then(uint).unwrap_or(0) as usize;
    let mut data = private.to_vec();
    let mut pcm = None;
    let mut codec = match name.as_str() {
        "V_MPEG4/ISO/AVC" => Codec::Avc,
        "V_MPEGH/ISO/HEVC" => Codec::Hevc,
        "V_MPEGI/ISO/VVC" => Codec::Vvc,
        "V_VP8" => Codec::Vp8,
        "V_VP9" => Codec::Vp9,
        "V_AV1" => {
            data = private.get(4..).unwrap_or_default().to_vec();
            Codec::Av1
        }
        "V_MPEG1" | "V_MPEG2" => Codec::Mpeg,
        "V_MPEG4/ISO/SP" | "V_MPEG4/ISO/ASP" | "V_MPEG4/ISO/AP" => {
            Codec::Mpeg4(Flavour::Mpeg4([0; 4]))
        }
        "V_MPEG4/MS/V3" => Codec::Mpeg4(Flavour::Microsoft(3)),
        "V_MJPEG" => Codec::Jpeg,
        "V_THEORA" => Codec::Theora,
        "V_FFV1" => Codec::Ffv1,
        // The private data is the name of the flavour.
        "V_PRORES" => Codec::Prores,
        "V_UNCOMPRESSED" => Codec::Raw(element(video, 0x2eb524).and_then(|c| c.try_into().ok())?),
        "A_OPUS" => Codec::Opus,
        "A_VORBIS" => Codec::Vorbis,
        "A_FLAC" => {
            data = private.get(8..).unwrap_or_default().to_vec();
            Codec::Flac
        }
        "A_ALAC" => Codec::Alac,
        "A_AC3" | "A_EAC3" | "A_AC3/BSID9" | "A_AC3/BSID10" => Codec::Dolby,
        n if n.starts_with("A_DTS") => Codec::Dts,
        "A_MPEG/L1" | "A_MPEG/L2" | "A_MPEG/L3" => Codec::Mpa,
        "A_PCM/INT/LIT" | "A_PCM/INT/BIG" | "A_PCM/FLOAT/IEEE" => Codec::Pcm,
        "S_TEXT/UTF8" | "S_TEXT/WEBVTT" | "D_WEBVTT/SUBTITLES" => Codec::Text,
        "S_TEXT/ASS" | "S_TEXT/SSA" | "S_ASS" | "S_SSA" => Codec::Script,
        "V_MS/VFW/FOURCC" => {
            let (c, tail) = avi::picture(private)?;
            data = tail;
            c
        }
        "V_QUICKTIME" => {
            let entry = private.get(8..).unwrap_or_default();
            match private.get(4..8).and_then(|n| mp4::picture(n, entry)) {
                Some(t) => {
                    data = t.private;
                    t.codec
                }
                None => Codec::Other("QuickTime video".into()),
            }
        }
        "A_MS/ACM" => {
            let (c, tail, f) = avi::sound(private)?;
            data = tail;
            pcm = f;
            c
        }
        n if n.starts_with("A_AAC") => {
            if data.is_empty() {
                // Old files name the profile and rate instead.
                let rate = element(audio, 0xb5).and_then(float).unwrap_or(48000.) as usize;
                let i = crate::aac::RATES.iter().position(|&r| r == rate)?;
                let c = value(audio, 0x9f).max(1);
                let profile = if n.contains("MAIN") { 1 } else { 2 };
                data = vec![(profile << 3 | i >> 1) as u8, ((i & 1) << 7 | c << 3) as u8]
            }
            Codec::Aac
        }
        n => Codec::Other(
            match n {
                "A_TRUEHD" => "Dolby TrueHD",
                "A_WAVPACK4" => "WavPack",
                "A_TTA1" => "TTA",
                "S_VOBSUB" => "DVD subtitles",
                "S_HDMV/PGS" => "Blu-ray subtitles",
                "S_DVBSUB" => "DVB subtitles",
                n => n,
            }
            .into(),
        ),
    };
    let mut state = State {
        id: num(0xd7)? as usize,
        delay: num(0x56aa).unwrap_or(0) as f64 * 1e-9,
        step: num(0x23e383).unwrap_or(0) as f64 * 1e-9,
        zipped: false,
        gaps: 0,
        styles: Default::default(),
    };
    let mut prefix = vec![];
    for (_, e) in element(track, 0x6d80)
        .into_iter()
        .flat_map(|e| elements(e).filter(|x| x.0 == 0x6240))
    {
        if element(e, 0x5035).is_some() {
            codec = Codec::Other(format!("Encrypted ({})", codec.name()))
        } else if let Some(c) = element(e, 0x5034) {
            match element(c, 0x4254).and_then(uint).unwrap_or(0) {
                3 => prefix = element(c, 0x4255).unwrap_or_default().to_vec(),
                0 => state.zipped = true,
                _ => codec = Codec::Other("Unknown compression".into()),
            }
        }
    }
    if state.zipped && !codec.text() {
        codec = Codec::Other(format!("Compressed ({})", codec.name()))
    }
    let mut t = Track::new(codec, name);
    t.prefix = prefix;
    t.size = [value(video, 0xb0), value(video, 0xba)];
    t.interlaced = value(video, 0x9a) == 1;
    t.shape = shape(video, t.size);
    if state.step > 0. {
        t.fps = 1. / state.step
    }
    t.rate = element(audio, 0xb5).and_then(float).unwrap_or(8000.) as usize;
    t.channels = value(audio, 0x9f).max(1);
    t.bits = value(audio, 0x6264);
    if t.codec == Codec::Pcm {
        t.pcm = pcm.or_else(|| {
            let float = t.tag == "A_PCM/FLOAT/IEEE";
            let big = t.tag == "A_PCM/INT/BIG";
            let order = mix::wave_order(t.channels);
            pcm::Format::new(t.rate, t.bits, if float { 3 } else { 1 }, big, order)
        });
        if t.pcm.is_none() {
            t.codec = Codec::Other("Unusual PCM".into())
        }
    }
    if let Some(c) = element(video, 0x55b0) {
        let matrix = element(c, 0x55b1).and_then(uint).unwrap_or(2) as usize;
        t.signal = Some(Signal {
            primaries: element(c, 0x55bb).and_then(uint).unwrap_or(2) as usize,
            transfer: element(c, 0x55ba).and_then(uint).unwrap_or(2) as usize,
            matrix,
            full: value(c, 0x55b9) == 2,
        })
    }
    if let Some(p) = element(video, 0x7670) {
        let roll = element(p, 0x7675).and_then(float).unwrap_or(0.);
        t.rotation = (-roll as i32).rem_euclid(360)
    }
    let language = element(track, 0x22b59d)
        .or_else(|| element(track, 0x22b59c))
        .unwrap_or(b"eng");
    t.language = string(&language[..language.len().min(32)]);
    t.name = element(track, 0x536e).map(string).unwrap_or_default();
    if t.codec == Codec::Script {
        state.styles = text::styles(&String::from_utf8_lossy(&data))
    }
    t.private = data;
    Some((t, state))
}
/// The descriptions in a track list that `parse` makes tracks of, by number.
pub fn entries(tracks: &[u8]) -> Vec<(usize, &[u8])> {
    let list = elements(tracks).filter(|x| x.0 == 0xae);
    list.filter_map(|(_, t)| Some((describe(t)?.1.id, t)))
        .collect()
}
/// Recognise a stream by its first packet when the track list is missing.
pub fn guess(b: &[u8]) -> Option<Track> {
    let codec = if b.starts_with(&[0x0a]) || b.starts_with(&[0x12, 0, 0x0a]) {
        Codec::Av1
    } else if b.get(3..6) == Some(&[0x9d, 1, 0x2a]) {
        Codec::Vp8
    } else if b.first()? >> 6 == 2 && b.windows(3).take(4).any(|w| w == [0x49, 0x83, 0x42]) {
        Codec::Vp9
    } else if let Some(codec) = crate::camera::guess(b) {
        codec
    } else if crate::ac3::header(b).is_some() {
        Codec::Dolby
    } else if crate::dts::sync(b).is_some() {
        Codec::Dts
    } else if crate::mp3::header(b).is_some() || crate::mp2::header(b).is_some() {
        Codec::Mpa
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Codec::Jpeg
    } else if matches!(b[0], 0xf8 | 0xfc) && b.len() < 1276 {
        // Full band packets of 20 ms, by far the most common kind.
        Codec::Opus
    } else if crate::flac::describe(b).is_some() {
        Codec::Flac
    } else {
        return frames::parameters(b);
    };
    let mut t = Track::new(codec, "recovered");
    match t.codec {
        Codec::Opus => {
            t.private = b"OpusHead\x01\x02\0\0\x80\xbb\0\0\0\0\0".to_vec();
            (t.rate, t.channels) = (48000, 2)
        }
        Codec::Flac => {
            t.private = crate::flac::describe(b)?;
            t.rate = crate::flac::Info::new(&t.private)?.rate
        }
        _ => (),
    }
    Some(t)
}
/// Reads a file element by element, from any cluster on. What it knows by then
/// can be used at any time.
#[derive(Clone)]
pub(crate) struct Reader {
    layout: Layout,
    states: Vec<State>,
    scale: f64,
    end: u64,
    /// The next element, and the first one of the segment.
    pos: u64,
    base: u64,
    budget: usize,
    total: usize,
    clusters: usize,
    /// The latest time so far.
    last: f64,
    lost: std::collections::HashSet<usize>,
    gaps: usize,
}
impl Reader {
    fn new(input: &Input) -> Self {
        Self {
            layout: Layout::new("Matroska"),
            states: vec![],
            scale: 1e-3,
            end: input.len,
            pos: 0,
            base: 0,
            budget: 64 << 20,
            total: 0,
            clusters: 0,
            last: 0.,
            lost: Default::default(),
            gaps: 0,
        }
    }
    fn finish(self) -> Option<Layout> {
        let Self {
            mut layout,
            states,
            end,
            clusters,
            last,
            ..
        } = self;
        for (t, s) in layout.tracks.iter_mut().zip(&states) {
            t.skip = s.delay;
            // The Opus header repeats the delay for files without the element.
            if t.codec == Codec::Opus && s.delay == 0. {
                t.skip = t
                    .private
                    .get(10..12)
                    .map_or(0., |b| u16::from_le_bytes([b[0], b[1]]) as f64 / 48000.);
                for p in &mut t.packets {
                    p.time -= t.skip
                }
            }
        }
        if clusters == 0 {
            return None;
        }
        if layout.duration > 0. && layout.expected > end {
            layout.duration = layout.duration.max(last)
        } else if layout.duration < last || layout.duration > last + 60. && !layout.damaged {
            layout.duration = 0.
        }
        let missing_start = layout
            .tracks
            .iter()
            .flat_map(|t| t.packets.first())
            .all(|p| p.time > 1.);
        layout.origin = (layout.damaged && missing_start).then_some(0.);
        layout
            .tracks
            .iter()
            .any(|t| !t.packets.is_empty())
            .then_some(layout)
    }
}
impl Walk for Reader {
    /// Read one element.
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        if self.pos >= self.end {
            return Some(false);
        }
        let end = self.end;
        let layout = &mut self.layout;
        index::active()?;
        let here = self.pos;
        let known = header(input, self.pos).filter(|h| {
            matches!(
                h.0,
                0x1a45dfa3
                    | SEGMENT
                    | CLUSTER
                    | 0x114d9b74
                    | 0x1549a966
                    | 0x1654ae6b
                    | 0x1c53bb6b
                    | 0x1941a469
                    | 0x1043a770
                    | 0x1254c367
                    | 0xec
                    | 0xbf
            )
        });
        let Some((id, body, stop)) = known else {
            // Find the next cluster by its identifier and time element.
            layout.damaged = true;
            self.gaps += 1;
            let next = input.find(here + 1, end, 32, |b| {
                b.starts_with(&[0x1f, 0x43, 0xb6, 0x75])
                    && b.len() >= 14
                    && (5..14).any(|i| matches!(b[i], 0xe7 | 0xec | 0xbf | 0xab))
            });
            match next {
                Some(p) => self.pos = p,
                None => return Some(false),
            }
            return Some(true);
        };
        if id == SEGMENT {
            self.pos = body;
            self.base = body;
            if let Some(stop) = stop {
                layout.truncated(end, stop)
            }
            return Some(true);
        }
        let stop = match (id, stop) {
            (CLUSTER, None) => end,
            (_, Some(s)) => s,
            _ => return Some(false),
        };
        let whole = stop <= end;
        if id != CLUSTER {
            let n = stop.saturating_sub(body) as usize;
            self.pos = stop;
            if !whole
                || !matches!(
                    id,
                    0x1a45dfa3 | 0x1549a966 | 0x1654ae6b | 0x1941a469 | 0x1043a770 | 0x1254c367
                )
                || n > 64 << 20
            {
                return Some(true);
            }
            let data = input.get(body, n)?.to_vec();
            match id {
                0x1a45dfa3 => {
                    if element(&data, 0x4282) == Some(b"webm") {
                        layout.format = "WebM"
                    }
                }
                0x1549a966 => {
                    if let Some(v) = element(&data, 0x2ad7b1).and_then(uint) {
                        self.scale = v as f64 / 1e9
                    }
                    if let Some(d) = element(&data, 0x4489).and_then(float) {
                        layout.duration = d * self.scale
                    }
                    for (key, name) in [
                        (0x7ba9, "Title"),
                        (0x5741, "Writing application"),
                        (0x4d80, "Multiplexer"),
                    ] {
                        if let Some(v) = element(&data, key) {
                            layout.tag(name, string(v))
                        }
                    }
                }
                0x1654ae6b if layout.tracks.is_empty() || self.states.is_empty() => {
                    for (_, track) in elements(&data).filter(|x| x.0 == 0xae) {
                        if let Some((mut t, s)) = describe(track) {
                            t.id = layout.tracks.len();
                            layout.tracks.push(t);
                            self.states.push(s)
                        }
                    }
                }
                0x1941a469 => {
                    for (_, entry) in elements(&data).filter(|v| v.0 == 0x61a7).take(64) {
                        if let Some(font) = element(entry, 0x465c)
                            && font.len() <= 4 << 20
                            && layout.fonts.len() < 8
                            && (font.starts_with(&[0, 1, 0, 0]) || font.starts_with(b"OTTO"))
                        {
                            layout.fonts.push(font.to_vec())
                        }
                    }
                }
                0x1043a770 => layout.chapters = chapters::mkv(&data).unwrap_or_default(),
                0x1254c367 => tags(layout, &data),
                _ => (),
            }
            return Some(true);
        }
        self.clusters += 1;
        let mut at = body;
        let mut clock = 0f64;
        let limit = stop.min(end);
        self.pos = limit;
        while at < limit {
            let Some((id, s, e)) = header(input, at) else {
                self.pos = at;
                break;
            };
            if matches!(
                id,
                CLUSTER | 0x1c53bb6b | 0x1254c367 | 0x1941a469 | 0x1043a770 | 0x114d9b74
            ) {
                // The next element ends a cluster of unknown length.
                self.pos = at;
                break;
            }
            let known = child(id);
            let e = match e {
                Some(e)
                    if e <= limit
                        && (known
                            || e == limit
                            || header(input, e).is_some_and(|h| child(h.0))) =>
                {
                    e
                }
                _ => {
                    let next = if whole {
                        resume(input, at + 1, limit)
                    } else {
                        None
                    };
                    if let Some(p) = next {
                        layout.damaged = true;
                        self.gaps += 1;
                        at = p;
                        continue;
                    }
                    if at < end && limit < end || !whole {
                        layout.damaged = true
                    }
                    // Look for a cluster inside the damaged one.
                    self.pos = if limit == end { end } else { at + 1 };
                    self.gaps += 1;
                    break;
                }
            };
            at = e;
            if id == 0xe7 {
                if let Some(v) = input.get(s, (e - s).min(9) as usize).and_then(uint) {
                    clock = v as f64
                }
                continue;
            }
            let mut padding = 0.;
            let mut key = None;
            let mut length = None;
            let (s, e) = if id == 0xa0 {
                let mut cur = s;
                let mut block = None;
                key = Some(true);
                while cur < e {
                    let Some((id, a, Some(b))) = header(input, cur) else {
                        break;
                    };
                    let mut value = || {
                        let n = b.saturating_sub(a) as usize;
                        input.get(a, n.min(8)).map(number)
                    };
                    match id {
                        0xa1 => block = Some((a, b.min(e))),
                        0xfb => key = Some(false),
                        0x9b => length = value(),
                        0x75a2 => {
                            let n = (b - a).min(8) as u32;
                            let v = value().unwrap_or(0) << (64 - 8 * n.max(1));
                            padding = ((v as i64) >> (64 - 8 * n.max(1))) as f64 * 1e-9
                        }
                        _ => (),
                    }
                    cur = b.max(cur + 1)
                }
                match block {
                    Some(b) => b,
                    None => continue,
                }
            } else if id == 0xa3 {
                (s, e)
            } else {
                continue;
            };
            let n = (e - s) as usize;
            let head = input.peek(s, n.min(64)).to_vec();
            let mut b = &head[..];
            let Some(number) = vint(&mut b, false) else {
                continue;
            };
            if b.len() < 4 {
                continue;
            }
            let time = (clock + i16::from_be_bytes([b[0], b[1]]) as f64) * self.scale;
            let flags = b[2];
            let data = s + (head.len() - b.len() + 3) as u64;
            let mut i = self.states.iter().position(|s| s.id == number);
            if i.is_none() && !self.lost.contains(&number) {
                // The track list was in a missing part.
                let first = input.get(data, (e - data) as usize)?.to_vec();
                match guess(&first).filter(|_| flags & 6 == 0) {
                    Some(t) => {
                        i = Some(self.states.len());
                        layout.tracks.push(t);
                        layout.damaged = true;
                        self.states.push(State {
                            id: number,
                            delay: 0.,
                            step: 0.,
                            zipped: false,
                            gaps: 0,
                            styles: Default::default(),
                        })
                    }
                    None if self.lost.len() < 64 && self.total < 4096 => (),
                    None => {
                        self.lost.insert(number);
                    }
                }
            }
            let Some(i) = i else {
                self.total += 1;
                continue;
            };
            let (t, state) = (&mut layout.tracks[i], &mut self.states[i]);
            let broken = std::mem::replace(&mut state.gaps, self.gaps) != self.gaps;
            self.last = self.last.max(time);
            self.total += 1;
            if self.total > COUNT {
                return None;
            }
            if t.codec.text() {
                let n = (e - data) as usize;
                if n > self.budget {
                    continue;
                }
                self.budget -= n;
                let mut value = input.get(data, n)?.to_vec();
                if state.zipped {
                    let Some(v) = crate::inflate::expand(&value, 1 << 20) else {
                        continue;
                    };
                    value = v
                }
                let value = String::from_utf8_lossy(&value).into_owned();
                let length = length.map_or(state.step.max(2.), |v| v as f64 * self.scale);
                if let Some(v) = cue(&value, t.codec == Codec::Script, &state.styles) {
                    t.cues.push((time, time + length, v))
                }
                continue;
            }
            let sizes = if flags & 6 == 0 {
                (0, vec![(e - data) as usize])
            } else {
                let b = input.get(data, (e - data) as usize)?;
                match lace(b, flags & 6) {
                    Some(v) => v,
                    None => {
                        layout.damaged = true;
                        continue;
                    }
                }
            };
            let count = sizes.1.len();
            let mut at = data + sizes.0 as u64;
            let mut clock = time - state.delay;
            for (k, n) in sizes.1.into_iter().enumerate() {
                let mut p = Packet::new(at, n, if k == 0 { clock } else { f64::NAN });
                p.key = key.unwrap_or(flags & 128 != 0) || t.codec.intra();
                p.broken = broken && k == 0;
                p.hidden = flags & 8 != 0 && t.codec.video();
                if state.step > 0. {
                    p.length = state.step as f32
                } else if let Some(v) = length
                    && t.codec.video()
                {
                    p.length = (v as f64 * self.scale) as f32
                }
                let head = input.peek(at, n.min(16));
                p.first = head.first().copied().unwrap_or(0);
                if t.codec.audio() {
                    if let Some(v) = frames::length(t, head) {
                        p.length = v as f32
                    }
                }
                if k + 1 == count {
                    p.length = (p.length as f64 - padding).max(0.) as f32
                }
                clock += p.length as f64;
                at += n as u64;
                t.packets.push(p)
            }
        }
        Some(true)
    }
    fn last(&self) -> f64 {
        self.last
    }
    fn place(&self) -> u64 {
        self.pos
    }
    fn damaged(&self) -> bool {
        self.layout.damaged
    }
    fn layout(&self, _: &mut Input) -> Option<Layout> {
        self.clone().finish()
    }
}
/// What an undamaged file tells before its first cluster and in its cues, so
/// that reading can begin anywhere.
pub(crate) struct Head {
    start: Reader,
    /// Times and clusters of key pictures.
    cues: Vec<(f64, u64)>,
}
impl Head {
    pub fn read(input: &mut Input) -> Option<Self> {
        let mut start = Reader::new(input);
        let mut place = None;
        loop {
            let (id, body, stop) = header(input, start.pos)?;
            match id {
                CLUSTER => break,
                0x1c53bb6b => place = Some(start.pos),
                0x114d9b74 if place.is_none() => {
                    let n = stop?.checked_sub(body).filter(|&n| n < 1 << 16)?;
                    let list = input.get(body, n as usize)?.to_vec();
                    let mut entries = elements(&list).filter(|e| e.0 == 0x4dbb);
                    let cues = entries.find(|e| element(e.1, 0x53ab) == Some(b"\x1c\x53\xbb\x6b"));
                    let offset = cues.and_then(|e| element(e.1, 0x53ac)).and_then(uint);
                    place = offset.and_then(|v| start.base.checked_add(v))
                }
                _ => (),
            }
            if !start.step(input)? {
                return None;
            }
        }
        let (id, body, stop) = header(input, place?)?;
        let n = stop?.checked_sub(body).filter(|&n| n < 32 << 20)?;
        // Nothing lasts longer than a month.
        let sane = start.layout.duration > 0. && start.layout.duration < 3e6;
        if id != 0x1c53bb6b || start.layout.damaged || !sane {
            return None;
        }
        let video = start.layout.tracks.iter().position(|t| t.codec.video())?;
        let track = start.states[video].id as u64;
        let data = input.get(body, n as usize)?.to_vec();
        let mut cues = vec![];
        for (_, point) in elements(&data).filter(|e| e.0 == 0xbb) {
            let time = element(point, 0xb3).and_then(uint)? as f64 * start.scale;
            for (_, at) in elements(point).filter(|e| e.0 == 0xb7) {
                let value = |key| element(at, key).and_then(uint);
                let pos = start.base.checked_add(value(0xf1)?)?;
                if value(0xf7) == Some(track) && pos >= start.pos && pos < input.len {
                    cues.push((time, pos))
                }
            }
        }
        cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!cues.is_empty()).then_some(Self { start, cues })
    }
    /// Reads from the first cluster on.
    pub fn first(&self) -> Reader {
        self.start.clone()
    }
}
impl Index for Head {
    fn from(&self, _: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)> {
        let n = self.cues.partition_point(|c| c.0 <= time);
        let place = self.cues[..n].last().map_or(0, |c| c.1);
        let mut reader = self.first();
        let inside = place > reader.pos;
        reader.pos = reader.pos.max(place);
        Some((Box::new(reader), inside))
    }
    fn end(&self) -> f64 {
        self.start.layout.duration
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish()
}
fn tags(layout: &mut Layout, data: &[u8]) {
    for (_, tag) in elements(data).filter(|v| v.0 == 0x7373) {
        for (_, item) in elements(tag).filter(|v| v.0 == 0x67c8) {
            let (Some(key), Some(value)) = (element(item, 0x45a3), element(item, 0x4487)) else {
                continue;
            };
            let name = match &string(key).to_ascii_uppercase()[..] {
                "ENCODER" => "Encoder",
                "ENCODER_OPTIONS" | "ENCODER_SETTINGS" | "ENCODER_PARAMS" => "Encoder settings",
                "TITLE" => "Title",
                "ARTIST" => "Artist",
                "COMMENT" => "Comment",
                "DATE_RELEASED" | "DATE_RECORDED" => "Date",
                _ => continue,
            };
            layout.tag(name, string(value))
        }
    }
}
fn cue(
    value: &str,
    script: bool,
    styles: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if !script {
        return Some(value.to_owned());
    }
    let mut fields = value.splitn(9, ',');
    let name = fields.nth(2)?;
    let style = styles.get(name).map(String::as_str).unwrap_or("");
    Some(format!("{style}{}", fields.nth(5)?.replace(r"\N", "\n")))
}
#[test]
fn lace_boundaries() {
    let bytes = [2, 255, 1, 3];
    let mut data = bytes.to_vec();
    data.resize(4 + 256 + 3 + 5, 0);
    assert_eq!(lace(&data, 2).unwrap(), (4, vec![256, 3, 5]));
    assert_eq!(lace(&[1, 0, 0, 0, 0], 4).unwrap(), (1, vec![2, 2]));
    assert!(lace(&[1, 0, 0, 0], 4).is_none());
    // Signed differences between sizes.
    let mut data = vec![2, 0x82, 0xc0];
    data.resize(3 + 9, 0);
    assert_eq!(lace(&data, 6).unwrap(), (3, vec![2, 3, 4]));
    assert!(lace(&[2, 200, 200, 1], 2).is_none());
}

#[cfg(test)]
mod tests;
