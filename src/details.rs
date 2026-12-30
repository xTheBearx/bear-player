use crate::system::MediaFile as File;
// What a file is and what made it, for display. Most of it comes from the
// container. Encoders also leave their name in the streams themselves.
use crate::{
    Media, aac, ac3, alac,
    camera::{dv, prores, vc3},
    color::{Chroma, Signal},
    demux::{self, Codec, Input, Layout, Packet, Track, raw},
    dts, le, mpeg4, short,
};
use std::path::Path;
/// Titled groups of names and values.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Details {
    pub sections: Vec<Section>,
    /// The format of pictures and sound in a few words.
    pub summary: Vec<String>,
}
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct Section {
    pub title: String,
    pub rows: Vec<(String, String)>,
}
impl Details {
    /// Restore the original location without sending directory names or
    /// network addresses to the worker.
    pub fn set_location(&mut self, path: &Path) {
        if let Some(file) = self.sections.first_mut().filter(|s| s.title == "File") {
            file.rows
                .retain(|(name, _)| !matches!(name.as_str(), "Address" | "Name" | "Folder"));
            let old = std::mem::take(&mut file.rows);
            file.location(path);
            file.rows.extend(old);
        }
    }
    /// The first value with this name.
    pub fn get(&self, title: &str, name: &str) -> Option<&str> {
        let s = self.sections.iter().filter(|s| s.title == title);
        let mut rows = s.flat_map(|s| &s.rows);
        rows.find(|r| r.0 == name).map(|r| r.1.as_str())
    }
    pub fn text(&self) -> String {
        let mut out = String::new();
        for s in &self.sections {
            if !out.is_empty() {
                out.push('\n')
            }
            out += &format!("{}\n", s.title);
            for (name, value) in &s.rows {
                out += &format!("  {name}: {value}\n")
            }
        }
        out
    }
    fn section(&mut self, title: impl Into<String>) -> &mut Section {
        self.sections.push(Section {
            title: title.into(),
            rows: vec![],
        });
        self.sections.last_mut().unwrap()
    }
}
impl Section {
    fn location(&mut self, path: &Path) {
        if crate::network::remote(path) {
            self.row("Address", path.to_string_lossy());
        } else {
            self.row(
                "Name",
                path.file_name().unwrap_or_default().to_string_lossy(),
            );
            if let Some(folder) = std::path::absolute(path)
                .ok()
                .as_deref()
                .and_then(Path::parent)
            {
                self.row("Folder", folder.to_string_lossy());
            }
        }
    }
    fn row(&mut self, name: &str, value: impl Into<String>) -> &mut Self {
        let value: String = value.into();
        let value: String = value.chars().filter(|c| !c.is_control()).collect();
        let value = value.trim();
        if !value.is_empty() && !self.rows.iter().any(|r| r.0 == name && r.1 == value) {
            self.rows.push((name.into(), value.into()))
        }
        self
    }
}
fn bytes(n: u64) -> String {
    let mut digits = n.to_string();
    for i in (1..digits.len())
        .rev()
        .filter(|i| (digits.len() - i) % 3 == 0)
        .collect::<Vec<_>>()
    {
        digits.insert(i, ',')
    }
    let (scale, unit) = match n {
        0..1000 => return format!("{n} bytes"),
        1000..1_000_000 => (1e3, "kB"),
        1_000_000..1_000_000_000 => (1e6, "MB"),
        _ => (1e9, "GB"),
    };
    format!("{:.2} {unit} ({digits} bytes)", n as f64 / scale)
}
fn pace(bits: f64) -> String {
    if bits >= 1e6 {
        format!("{:.2} Mb/s", bits / 1e6)
    } else {
        format!("{:.0} kb/s", bits / 1e3)
    }
}
fn clock(t: f64) -> String {
    let n = t.max(0.) as u64;
    let (h, m, s) = (n / 3600, n / 60 % 60, t.max(0.) % 60.);
    if h > 0 {
        format!("{h}:{m:02}:{s:05.2}")
    } else {
        format!("{m}:{s:05.2}")
    }
}
fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}
/// Names that encoders write into their streams.
fn signature(b: &[u8]) -> Option<String> {
    const KEYS: [&[u8]; 14] = [
        b"x264 - core",
        b"x265 (build",
        b"LAME3.",
        b"LAME ",
        b"GOGO",
        b"SVT-AV1",
        b"SVT-HEVC",
        b"NVENC",
        b"Lavc",
        b"Lavf",
        b"libVorbis I",
        b"libopus",
        b"Xiph.Org",
        b"reference libFLAC",
    ];
    let (at, key) = KEYS
        .iter()
        .filter_map(|k| Some((b.windows(k.len()).position(|w| w == *k)?, *k)))
        .min()?;
    let lame = matches!(key, b"LAME3." | b"LAME ");
    let text = b[at..].iter().take(if lame { 9 } else { 2048 });
    let text: String = text
        .take_while(|c| c.is_ascii_graphic() || **c == b' ')
        .map(|&c| c as char)
        .collect();
    (text.len() > key.len()).then(|| text.trim().to_string())
}
/// Separate the version of an encoder from its settings.
fn encoder(s: &mut Section, text: &str) {
    let (name, options) = text.split_once(" - options: ").unwrap_or((text, ""));
    let name = name.split(" - H.26").next().unwrap_or(name);
    s.row("Encoder", name.replacen("x264 - core", "x264 core", 1));
    s.row("Encoder settings", options);
}
fn color(s: &mut Section, c: Signal) {
    let primaries = match c.primaries {
        1 => "BT.709",
        4 => "BT.470 M",
        5 => "BT.601 (625 lines)",
        6 | 7 => "BT.601 (525 lines)",
        9 => "BT.2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => "",
    };
    let transfer = match c.transfer {
        1 | 6 | 14 | 15 => "SDR",
        13 => "sRGB",
        8 => "linear",
        16 => "HDR (PQ)",
        18 => "HDR (HLG)",
        _ => "",
    };
    let matrix = match c.matrix {
        0 if c.primaries == 0 && c.transfer == 0 => "",
        1 if c.primaries != 1 => "BT.709 matrix",
        5 | 6 if !matches!(c.primaries, 5..=7) => "BT.601 matrix",
        8 => "YCgCo matrix",
        9 | 10 if c.primaries != 9 => "BT.2020 matrix",
        _ => "",
    };
    let list = [primaries, transfer, matrix];
    let list: Vec<_> = list.into_iter().filter(|v| !v.is_empty()).collect();
    s.row("Colour", list.join(", "));
    s.row("Range", if c.full { "Full" } else { "Limited" });
}
fn samples(chroma: Chroma) -> &'static str {
    match chroma {
        Chroma::Mono => "monochrome",
        Chroma::C420 => "4:2:0",
        Chroma::C422 => "4:2:2",
        Chroma::C440 => "4:4:0",
        Chroma::C411 => "4:1:1",
        Chroma::C410 => "4:1:0",
        Chroma::C444 => "4:4:4",
        Chroma::Rgb => "RGB",
    }
}
/// Headers of an MPEG-4 Part 2 stream.
fn part_2(t: &Track, heads: &[Vec<u8>]) -> Option<mpeg4::Stream> {
    let Codec::Mpeg4(f @ mpeg4::Flavour::Mpeg4(_)) = t.codec else {
        return None;
    };
    let mut scan = mpeg4::Scan::new(f, &t.private);
    for b in heads {
        scan.read(b);
    }
    Some(scan.stream)
}
/// Name, profile and level of a video stream.
fn video(t: &Track, first: &[u8]) -> (String, String) {
    let mut name = t.codec.name().to_string();
    let mut profile = String::new();
    let sets = || {
        let mut sets = raw::sets(&t.codec, &t.private);
        for (_, more) in &t.changes {
            sets.extend(raw::sets(&t.codec, more))
        }
        if sets.is_empty() {
            sets = raw::sets(&t.codec, first)
        }
        sets
    };
    match t.codec {
        Codec::Avc => {
            if let Some(s) = sets().iter().find(|s| s.len() > 3 && s[0] & 31 == 7) {
                let level = match (s[1], s[2] & 16, s[3]) {
                    (66 | 77 | 88, 16, 11) | (_, _, 9) => "1b".into(),
                    (.., n) => trim(n as f64 / 10.),
                };
                let kind = match s[1] {
                    66 if s[2] & 64 != 0 => "Constrained Baseline",
                    66 => "Baseline",
                    77 => "Main",
                    88 => "Extended",
                    100 => "High",
                    110 if s[2] & 16 != 0 => "High 10 Intra",
                    110 => "High 10",
                    122 if s[2] & 16 != 0 => "High 4:2:2 Intra",
                    122 => "High 4:2:2",
                    244 => "High 4:4:4 Predictive",
                    44 => "CAVLC 4:4:4 Intra",
                    118 => "Multiview High",
                    128 => "Stereo High",
                    _ => "Unknown",
                };
                profile = format!("{kind}, level {level}")
            }
        }
        Codec::Hevc => {
            if let Some(s) = sets().iter().find(|s| s.len() > 16 && s[0] >> 1 & 63 == 33) {
                // Without the escapes in front of small bytes.
                let mut b: Vec<u8> = vec![];
                for (i, &v) in s.iter().enumerate() {
                    if v != 3 || i < 2 || s[i - 2..i] != [0, 0] {
                        b.push(v)
                    }
                }
                let kind = match b[3] & 31 {
                    1 => "Main",
                    2 => "Main 10",
                    3 => "Main Still Picture",
                    4 => "Range Extensions",
                    5 => "High Throughput",
                    6 => "Multiview",
                    7 => "Scalable",
                    9 | 11 => "Screen Content",
                    _ => "Unknown",
                };
                let tier = if b[3] & 32 != 0 { ", High tier" } else { "" };
                let level = trim(*b.get(14).unwrap_or(&0) as f64 / 30.);
                profile = format!("{kind}, level {level}{tier}")
            }
        }
        Codec::Vvc => {
            // The profile follows when a flag before it says so.
            let list = sets();
            let set = list
                .iter()
                .find(|s| s.len() > 6 && s[1] >> 3 == 15 && s[3] & 1 == 1);
            if let Some(s) = set {
                let kind = match s[4] >> 1 {
                    1 => "Main 10",
                    2 => "Main 12",
                    17 => "Multilayer Main 10",
                    33 => "Main 10 4:4:4",
                    34 => "Main 12 4:4:4",
                    49 => "Multilayer Main 10 4:4:4",
                    65 => "Main 10 Still Picture",
                    97 => "Main 10 4:4:4 Still Picture",
                    _ => "Unknown",
                };
                let tier = if s[4] & 1 != 0 { ", High tier" } else { "" };
                let level = format!("{}.{}", s[5] >> 4, (s[5] & 15) / 3);
                profile = format!("{kind}, level {level}{tier}")
            }
        }
        Codec::Vp9 => {
            if let Some(v) = first.first() {
                profile = format!("Profile {}", v >> 5 & 1 | v >> 3 & 2)
            }
        }
        Codec::Av1 => {
            let list = [&t.private[..], first];
            let header = list.iter().find_map(|b| {
                let i = b.iter().take(8).position(|v| v >> 3 & 15 == 1)?;
                b.get(i + 1 + usize::from(b[i] & 2 != 0))
            });
            if let Some(v) = header {
                let kind = ["Main", "High", "Professional"].get((v >> 5) as usize);
                profile = kind.unwrap_or(&"").to_string()
            }
        }
        Codec::Mpeg => {
            let list = [&t.private[..], first];
            let find = |code: [u8; 4], more: u8| {
                list.iter().find_map(|b| {
                    let i = b.windows(5).position(|w| {
                        w[..4] == code && w[4] >> 4 == more || w[..4] == code && more == 16
                    })?;
                    b.get(i + 4..i + 6)
                })
            };
            if let Some(b) = find([0, 0, 1, 0xb5], 1) {
                name = "MPEG-2 video".into();
                let v = b[0] << 4 | b[1] >> 4;
                let level = match v & 15 {
                    4 | 2 => "High",
                    6 => "High 1440",
                    8 | 5 => "Main",
                    10 => "Low",
                    _ => "unknown",
                };
                let kind = match v >> 4 {
                    8..=15 => "4:2:2",
                    1 => "High",
                    2 => "Spatially Scalable",
                    3 => "SNR Scalable",
                    4 => "Main",
                    5 => "Simple",
                    _ => "Unknown",
                };
                profile = format!("{kind} profile at {level} level")
            } else if find([0, 0, 1, 0xb3], 16).is_some() {
                name = "MPEG-1 video".into()
            }
        }
        Codec::Vc1 => {
            let at = t.private.windows(4).position(|w| w == [0, 0, 1, 15]);
            if let Some(v) = at.and_then(|i| t.private.get(i + 4)) {
                profile = format!("Advanced, level {}", v >> 3 & 7)
            } else if let Some(v) = t.private.first() {
                name = "Windows Media Video 9 (VC-1)".into();
                profile = if v >> 6 == 0 { "Simple" } else { "Main" }.into()
            }
        }
        Codec::Mpeg4(_) => {
            if let Some(s) = part_2(t, &[first.to_vec()]) {
                profile = s.profile_name()
            }
        }
        Codec::Prores => {
            let kind = match &t.private[..] {
                b"apco" => " 422 Proxy",
                b"apcs" => " 422 LT",
                b"apcn" => " 422",
                b"apch" => " 422 HQ",
                b"ap4h" => " 4444",
                b"ap4x" => " 4444 XQ",
                _ => "",
            };
            name += kind;
            if let Some(f) = prores::header(first) {
                profile = match f.interlaced {
                    0 => "Progressive",
                    1 => "Interlaced, upper field first",
                    _ => "Interlaced, lower field first",
                }
                .into();
                if f.alpha > 0 {
                    profile += ", with alpha"
                }
            }
        }
        Codec::Dnx => {
            if let Some(h) = vc3::header(first) {
                name = vc3::name(h.id).into();
                profile = format!("VC-3, compression ID {}", h.id)
            }
        }
        Codec::Dv => {
            if let Some(s) = dv::system(first, None) {
                name = s.name().into();
                profile = if s.fifty { "625/50" } else { "525/60" }.into();
                if dv::wide(first) {
                    profile += ", 16:9"
                }
            }
        }
        Codec::Raw(four) if four != [0; 4] => {
            name = format!("Uncompressed {}", String::from_utf8_lossy(&four).trim())
        }
        Codec::Raw(_) => name = "Uncompressed RGB".into(),
        _ => (),
    }
    (name, profile)
}
fn speakers(n: usize) -> String {
    match n {
        0 => String::new(),
        1 => "Mono".into(),
        2 => "Stereo".into(),
        6 => "5.1".into(),
        7 => "6.1".into(),
        8 => "7.1".into(),
        n => format!("{n} channels"),
    }
}
/// Name, profile, rate and channels of a sound stream.
fn sound(t: &Track, first: &[u8], output: usize) -> (String, String, usize, String) {
    let mut name = t.codec.name().to_string();
    let mut profile = String::new();
    let (mut rate, mut channels) = (t.rate, speakers(t.channels));
    match t.codec {
        Codec::Aac => {
            let mut kind = 2;
            if let Some((i, n, ..)) = aac::header(first) {
                kind = (first[2] >> 6) as usize + 1;
                rate = aac::RATES[i];
                if n > 0 {
                    channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
                }
            } else if let [a, b, ..] = t.private[..] {
                kind = (a >> 3) as usize;
                if kind == 31 {
                    kind = 32 + ((a & 7) << 3 | b >> 5) as usize
                } else if let Some(r) = aac::RATES.get(((a & 7) << 1 | b >> 7) as usize) {
                    rate = *r;
                    let n = (b >> 3 & 15) as usize;
                    if (1..8).contains(&n) {
                        channels = speakers([0, 1, 2, 3, 4, 5, 6, 8][n])
                    }
                }
            }
            profile = match kind {
                1 => "Main",
                5 => "High Efficiency (SBR)",
                29 => "High Efficiency v2 (SBR and parametric stereo)",
                2 if output == rate * 2 => "High Efficiency (SBR)",
                2 => "Low Complexity",
                4 => "Long Term Prediction",
                23 => "Low Delay",
                39 => "Enhanced Low Delay",
                _ => "",
            }
            .into()
        }
        Codec::Mpa => {
            if let [255, b, _, d, ..] = *first {
                let version = ["2.5", "", "2", "1"][(b >> 3 & 3) as usize];
                let layer = 4 - (b >> 1 & 3);
                name = format!("MPEG-{version} audio layer {}", "I".repeat(layer as usize));
                if layer == 3 {
                    name = format!("MP3 ({name})")
                }
                channels = speakers(if d >> 6 == 3 { 1 } else { 2 })
            }
        }
        Codec::Dolby => {
            if let Some((r, _)) = ac3::header(first)
                && let [_, _, _, _, e, f, g, ..] = *first
            {
                rate = r;
                let (mode, low) = if f >> 3 > 10 {
                    name = "Dolby Digital Plus (E-AC-3)".into();
                    (e >> 1 & 7, e & 1)
                } else {
                    name = "Dolby Digital (AC-3)".into();
                    let mode = g >> 5;
                    let skip = 2
                        * (u8::from(mode & 1 != 0 && mode != 1)
                            + u8::from(mode & 4 != 0)
                            + u8::from(mode == 2));
                    (mode, g >> (4 - skip) & 1)
                };
                let n = [2, 1, 2, 3, 3, 4, 4, 5][mode as usize];
                channels = if low != 0 {
                    format!("{n}.1")
                } else {
                    speakers(n)
                }
            }
        }
        Codec::Dts => {
            if let Some(a) = dts::about(first) {
                name = a.name.into();
                rate = a.rate;
                channels = if a.low && a.channels > 1 {
                    format!("{}.1", a.channels - 1)
                } else {
                    speakers(a.channels)
                };
                if a.depth > 0 {
                    profile = format!("{} bits", a.depth)
                }
            }
        }
        Codec::Opus => {
            rate = 48000;
            if let Some(&n) = t.private.get(9).filter(|_| t.private.starts_with(b"Opus")) {
                channels = speakers(n as usize)
            }
        }
        Codec::Vorbis => {
            if let Some(i) = t.private.windows(7).position(|w| w == b"\x01vorbis") {
                if let Some(&n) = t.private.get(i + 11) {
                    channels = speakers(n as usize)
                }
                rate = le(&t.private, i + 12).unwrap_or(rate)
            }
        }
        Codec::Flac => {
            if let Some(b) = t.private.get(10..14) {
                rate = (demux::number(b) >> 12) as usize;
                channels = speakers((b[2] >> 1 & 7) as usize + 1);
                let bits = (b[2] & 1) << 4 | b[3] >> 4;
                profile = format!("{} bits", bits + 1)
            }
        }
        Codec::Alac => {
            if let Some(d) = alac::Info::new(&t.private) {
                rate = d.rate;
                channels = speakers(d.channels);
                profile = format!("{} bits", d.depth())
            }
        }
        _ => (),
    }
    if t.codec == Codec::Pcm && t.bits > 0 {
        profile = format!("{} bits", t.bits)
    }
    (name, profile, rate, channels)
}
pub(crate) fn read(input: &mut Input, t: &Track, p: &Packet) -> Vec<u8> {
    let n = (p.size as usize).min(1 << 16);
    let b = match &t.joined {
        Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
        None => input.peek(p.pos, n).to_vec(),
    };
    [&t.prefix[..], &b].concat()
}
/// Describe a parsed file. The media adds what decoding has shown.
pub(crate) fn layout(
    out: &mut Details,
    input: &mut Input,
    l: &Layout,
    m: Option<(&Media, f64)>,
    missing: &[(f64, f64)],
) {
    let end = |t: &Track| {
        let p = t.packets.iter().rev().take(32);
        let p = p.filter(|p| p.time.is_finite());
        p.map(|p| p.time + p.length as f64).fold(0., f64::max)
    };
    let start = |t: &Track| {
        let p = t.packets.iter().take(32).filter(|p| p.time.is_finite());
        p.map(|p| p.time).fold(f64::MAX, f64::min)
    };
    let duration = match m {
        Some((_, d)) => d,
        None => l.duration.max(l.tracks.iter().map(end).fold(0., f64::max)),
    };
    let m = m.map(|m| m.0);
    let s = out.sections.first_mut().unwrap();
    s.row("Container", l.format);
    if duration > 0. {
        s.row("Duration", clock(duration));
        s.row("Overall bit rate", pace(input.len as f64 * 8. / duration));
    }
    let lost: u64 = l.holes.ranges().iter().map(|r| r.end - r.start).sum();
    let whole = l.expected.max(input.len);
    if lost > 0 {
        s.row(
            "Missing data",
            format!("{:.1} % of the file", lost as f64 * 100. / whole as f64),
        );
    }
    let list: Vec<_> = missing
        .iter()
        .take(12)
        .map(|r| format!("{} – {}", clock(r.0), clock(r.1)))
        .collect();
    let more = missing.len().saturating_sub(12);
    let more = if more > 0 {
        format!(" and {more} more")
    } else {
        String::new()
    };
    s.row("Missing parts", list.join(", ") + &more);
    if l.damaged && lost == 0 {
        s.row("Condition", "Damaged. Unreadable parts are passed over");
    }
    let mut origin = Section {
        title: "Origin".into(),
        rows: vec![],
    };
    let mut tags = Section {
        title: "Tags".into(),
        rows: vec![],
    };
    for (key, value) in &l.tags {
        let low = key.to_lowercase();
        let made = [
            "encod",
            "writing",
            "multiplex",
            "software",
            "tool",
            "creat",
            "brand",
            "handler",
            "maker",
            "make",
            "model",
        ];
        let to = if made.iter().any(|w| low.contains(w)) {
            &mut origin
        } else {
            &mut tags
        };
        to.row(key, value.as_str());
    }
    let mut counts = [0; 2];
    let mut parts = vec![];
    for t in &l.tracks {
        let (kind, unknown) = match &t.codec {
            c if c.video() => ("Video", false),
            c if c.audio() => ("Audio", false),
            c if c.text() => ("Subtitles", false),
            _ if t.size[0] > 0 => ("Video", true),
            _ if t.rate > 0 || t.channels > 0 => ("Audio", true),
            _ => ("Other", true),
        };
        let i = match kind {
            "Video" => 0,
            "Audio" => 1,
            _ => 2,
        };
        let main = i < 2 && counts[i] == 0 && !unknown;
        if i < 2 && !unknown {
            counts[i] += 1
        }
        let mut s = Section {
            title: kind.into(),
            rows: vec![],
        };
        let mut heads: Vec<Vec<u8>> = vec![];
        for p in t.packets.iter().take(3) {
            heads.push(read(input, t, p))
        }
        let first = heads.first().map_or(&[][..], |v| v);
        let note = if unknown { " (cannot be played)" } else { "" };
        match kind {
            "Video" => {
                let (name, profile) = video(t, first);
                let m = m.filter(|_| main);
                s.row("Codec", name.clone() + note);
                s.row("Profile", profile);
                if t.codec == Codec::Prores
                    && let Some(f) = prores::header(first)
                {
                    let name = String::from_utf8_lossy(&f.vendor);
                    s.row("Encoder", name.trim_matches(['\0', ' ']));
                }
                let [w, h] = m.map_or(t.size, |m| [m.w, m.h]);
                if w > 0 {
                    s.row("Picture size", format!("{w} × {h}"));
                }
                let pixel = crate::shape::pixel(t, &heads, [w, h]);
                if pixel != 1. {
                    let whole = (w as f64 * pixel).round();
                    s.row("Shown as", format!("{whole} × {h}"));
                }
                let fps = m.map_or(t.fps, |m| m.fps);
                if fps > 0. {
                    s.row("Frame rate", format!("{} fps", trim(fps)));
                }
                if let Some((depth, chroma, signal)) = m.and_then(|m| m.native) {
                    s.row("Samples", format!("{depth} bit {}", samples(chroma)));
                    if chroma != Chroma::Rgb {
                        color(&mut s, signal)
                    }
                }
                if t.interlaced {
                    s.row("Scan", "Interlaced");
                }
                if t.rotation != 0 {
                    s.row("Rotation", format!("{}°", t.rotation));
                }
                if main {
                    parts.push(name);
                    parts.push(format!("{w} × {h}"));
                    if fps > 0. {
                        parts.push(format!("{} fps", trim(fps)))
                    }
                }
            }
            "Audio" => {
                let output = m.filter(|_| main).map_or(0, |m| m.rate as usize);
                let (name, profile, rate, channels) = sound(t, first, output);
                s.row("Codec", name.clone() + note);
                s.row("Profile", profile);
                s.row("Channels", channels.clone());
                let rate = if rate > 0 { rate } else { output };
                if rate > 0 {
                    s.row("Sample rate", format!("{} kHz", trim(rate as f64 / 1000.)));
                }
                if main {
                    parts.push(format!("{name} {channels}"))
                }
            }
            _ => {
                s.row(
                    "Format",
                    t.codec.name().to_string() + if i == 2 && unknown { "" } else { note },
                );
                if !t.cues.is_empty() && !l.open {
                    s.row("Entries", t.cues.len().to_string());
                }
            }
        }
        if t.language != "und" {
            s.row("Language", t.language.as_str());
        }
        if !matches!(
            t.name.as_str(),
            "VideoHandler" | "SoundHandler" | "SubtitleHandler"
        ) {
            s.row("Title", t.name.as_str());
        }
        let time = end(t) - start(t);
        if i < 2 && time > 0.5 && t.packets.len() > 1 && !l.open {
            s.row("Bit rate", pace(t.bytes() as f64 * 8. / time));
        }
        if i == 0 && !t.packets.is_empty() && !l.open {
            let shown = t.packets.iter().filter(|p| !p.hidden).count();
            s.row("Pictures", shown.to_string());
            let keys = t.packets.iter().filter(|p| p.key).count();
            if keys > 0 && keys < shown {
                s.row(
                    "Key pictures",
                    format!("{keys}, one in {}", (shown as f64 / keys as f64).round()),
                );
            }
        }
        let mut names: Vec<String> = vec![];
        for b in std::iter::once(&t.private).chain(&heads) {
            if let Some(text) = signature(b).filter(|t| !names.contains(t)) {
                names.push(text)
            }
        }
        for text in &names {
            encoder(&mut s, text)
        }
        if let Some(v) = part_2(t, &heads) {
            s.row("Encoder", v.encoder.name());
        }
        s.row("Code in the file", t.tag.as_str());
        out.sections.push(s)
    }
    if !l.chapters.is_empty() {
        tags.row("Chapters", l.chapters.len().to_string());
    }
    if !l.fonts.is_empty() {
        tags.row("Attached fonts", l.fonts.len().to_string());
    }
    for s in [origin, tags] {
        if !s.rows.is_empty() {
            out.sections.push(s)
        }
    }
    parts.retain(|v| !v.is_empty());
    out.summary = parts
}
/// Fields of an ID3 tag, version 2.3 and 2.4.
fn id3(b: &[u8], tags: &mut Vec<(String, String)>) -> Option<usize> {
    let seven = |b: &[u8]| b.iter().fold(0, |n, &v| n << 7 | (v & 127) as usize);
    if !b.starts_with(b"ID3") {
        return None;
    }
    let end = 10 + seven(b.get(6..10)?);
    let mut at = 10;
    while at + 10 < end.min(b.len()) && b[at] != 0 {
        let n = if b[3] == 4 {
            seven(&b[at + 4..at + 8])
        } else {
            demux::number(&b[at + 4..at + 8]) as usize
        };
        let name = match &b[at..at + 4] {
            b"TIT2" => "Title",
            b"TPE1" => "Artist",
            b"TALB" => "Album",
            b"TRCK" => "Track",
            b"TYER" | b"TDRC" => "Date",
            b"TCON" => "Genre",
            b"TSSE" => "Encoder",
            b"TENC" => "Encoded by",
            b"TCOM" => "Composer",
            b"TCOP" => "Copyright",
            _ => "",
        };
        if let (false, Some([kind, text @ ..])) = (name.is_empty(), b.get(at + 10..at + 10 + n)) {
            let text = match kind {
                1 | 2 => {
                    let big = *kind == 2 || text.starts_with(&[254, 255]);
                    let units = text.chunks_exact(2).map(|c| match big {
                        true => u16::from_be_bytes([c[0], c[1]]),
                        false => u16::from_le_bytes([c[0], c[1]]),
                    });
                    String::from_utf16_lossy(&units.filter(|&v| v != 0xfeff).collect::<Vec<_>>())
                }
                3 => String::from_utf8_lossy(text).into_owned(),
                _ => text.iter().map(|&c| c as char).collect(),
            };
            tags.push((name.into(), text.trim_matches('\0').into()))
        }
        at += 10 + n
    }
    Some(end)
}
/// Vendor and fields of a Vorbis comment.
pub(crate) fn comment(b: &[u8], tags: &mut Vec<(String, String)>) -> Option<()> {
    let text = |at: usize| {
        let n = le(b, at)?;
        let v = b.get(at + 4..at + 4 + n)?;
        Some((String::from_utf8_lossy(v).into_owned(), at + 4 + n))
    };
    let (vendor, mut at) = text(0)?;
    tags.push(("Encoder library".into(), vendor));
    let count = le(b, at)?;
    at += 4;
    for _ in 0..count.min(256) {
        let (field, next) = text(at)?;
        at = next;
        if let Some((key, value)) = field.split_once('=').filter(|v| v.1.len() < 1000) {
            let mut name = key.to_lowercase().replace('_', " ");
            if let Some(c) = name.get_mut(..1) {
                c.make_ascii_uppercase()
            }
            tags.push((name, value.into()))
        }
    }
    Some(())
}
fn wave(b: &[u8]) -> Option<(String, Vec<(String, String)>, usize)> {
    let mut at = 12;
    let (mut name, mut tags, mut rate) = (String::new(), vec![], 0);
    while at + 8 <= b.len() {
        let n = le(b, at + 4)?;
        let body = b.get(at + 8..(at + 8 + n).min(b.len()))?;
        if &b[at..at + 4] == b"fmt " {
            let mut tag = short(body, 0)?;
            if tag == 0xfffe {
                tag = short(body, 24)?
            }
            let kind = match tag {
                1 => "PCM",
                2 | 0x11 => "ADPCM",
                3 => "Floating point PCM",
                6 => "A-law",
                7 => "µ-law",
                0x50 | 0x55 => "MPEG audio",
                _ => "Compressed sound",
            };
            let bits = short(body, 14)?;
            name = format!("{kind}, {bits} bits, {}", speakers(short(body, 2)?));
            rate = le(body, 4)?
        }
        if &b[at..at + 4] == b"data"
            && let Some(kind) = crate::pcm::disguised(&body[..body.len().min(1 << 16)])
        {
            // The other kinds are described by their own stream.
            name = format!("{kind} for a digital output (cannot be played)")
        }
        if &b[at..at + 4] == b"LIST" && body.starts_with(b"INFO") {
            let mut i = 4;
            while let Some(n) = le(body, i + 4) {
                let label = match &body[i..i + 4] {
                    b"ISFT" => "Software",
                    b"INAM" => "Title",
                    b"IART" => "Artist",
                    b"ICRD" => "Date",
                    _ => "",
                };
                if let (false, Some(v)) = (label.is_empty(), body.get(i + 8..i + 8 + n)) {
                    let v = String::from_utf8_lossy(v);
                    tags.push((label.into(), v.trim_matches('\0').into()))
                }
                i += 8 + n + n % 2
            }
        }
        at += 8 + n + n % 2
    }
    Some((name, tags, rate))
}
/// Names of codecs in the header of a Windows Media file, and its texts.
fn windows(b: &[u8]) -> (Vec<(usize, String)>, Vec<(String, String)>) {
    let wide = |b: &[u8]| {
        let units = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        String::from_utf16_lossy(&units.take_while(|&v| v != 0).collect::<Vec<_>>())
    };
    let (mut codecs, mut tags) = (vec![], vec![]);
    let mut at = 30;
    while let Some(n) = le(b, at + 16).filter(|&n| n >= 24) {
        let Some(body) = b.get(at + 24..at + n) else {
            break;
        };
        let mut run = || -> Option<()> {
            match b[at..at + 4] {
                // Codec list.
                [0x40, 0x52, 0xd1, 0x86] => {
                    let mut i = 20;
                    for _ in 0..le(body, 16)?.min(16) {
                        let kind = short(body, i)?;
                        let n = 2 * short(body, i + 2)?;
                        let name = wide(body.get(i + 4..i + 4 + n)?);
                        i += 4 + n;
                        let n = 2 * short(body, i)?;
                        let more = wide(body.get(i + 2..i + 2 + n)?);
                        i += 2 + n;
                        i += 2 + short(body, i)?;
                        codecs.push((kind, format!("{name} {more}").trim().to_string()))
                    }
                }
                // Content description.
                [0x33, 0x26, 0xb2, 0x75] => {
                    let mut i = 10;
                    for (k, name) in ["Title", "Artist", "Copyright", "Description"]
                        .iter()
                        .enumerate()
                    {
                        let n = short(body, 2 * k)?;
                        tags.push((name.to_string(), wide(body.get(i..i + n)?)));
                        i += n
                    }
                }
                // Extended content description.
                [0x40, 0xa4, 0xd0, 0xd2] => {
                    let mut i = 2;
                    for _ in 0..short(body, 0)?.min(256) {
                        let n = short(body, i)?;
                        let key = wide(body.get(i + 2..i + 2 + n)?);
                        i += 2 + n;
                        let (kind, n) = (short(body, i)?, short(body, i + 2)?);
                        let value = body.get(i + 4..i + 4 + n)?;
                        i += 4 + n;
                        let label = match key.as_str() {
                            "WMFSDKVersion" => "Encoder library",
                            "WM/ToolName" => "Encoder",
                            "WM/ToolVersion" => "Encoder version",
                            "WM/EncodingTime" => continue,
                            "WM/AlbumTitle" => "Album",
                            "WM/Genre" => "Genre",
                            "WM/Year" => "Date",
                            _ => continue,
                        };
                        if kind == 0 {
                            tags.push((label.into(), wide(value)))
                        }
                    }
                }
                _ => (),
            }
            Some(())
        };
        run();
        at += n
    }
    (codecs, tags)
}
/// Files that are not opened through a container.
fn loose(out: &mut Details, input: &mut Input, m: Option<&Media>) {
    let b = input.peek(0, 1 << 18).to_vec();
    let mut tags = vec![];
    let mut kind = "Audio";
    let mut encoder_name = None;
    let mut channels = String::new();
    let mut rate = m.map_or(0, |m| m.rate as usize);
    let start = id3(&b, &mut tags).unwrap_or(0);
    let body = if start < b.len() {
        b[start..].to_vec()
    } else {
        input.peek(start as u64, 1 << 16).to_vec()
    };
    let track = |codec| Track::new(codec, "");
    let mut frame = |codec: Codec, b: &[u8]| {
        let (name, profile, r, c) = sound(&track(codec), b, rate);
        channels = c;
        if r > 0 {
            rate = r
        }
        if profile.is_empty() {
            name
        } else {
            format!("{name}, {profile}")
        }
    };
    let (format, codec) = match &body[..body.len().min(16)] {
        h if h.starts_with(b"fLaC") => {
            let mut at = 4;
            while let Some(h) = body.get(at..at + 4) {
                let n = demux::number(&h[1..4]) as usize;
                if h[0] & 127 == 4 {
                    comment(body.get(at + 4..at + 4 + n).unwrap_or_default(), &mut tags);
                }
                at += 4 + n;
                if h[0] & 128 != 0 {
                    break;
                }
            }
            let mut t = track(Codec::Flac);
            t.private = body.get(8..42).unwrap_or_default().to_vec();
            let (name, profile, r, c) = sound(&t, &[], 0);
            (channels, rate) = (c, r);
            ("FLAC", format!("{name}, {profile}"))
        }
        h if h.starts_with(b"OggS") => {
            let find = |key: &[u8]| body.windows(key.len()).position(|w| w == key);
            if let Some(i) = find(b"OpusTags") {
                comment(&body[i + 8..], &mut tags);
            } else if let Some(i) = find(b"\x03vorbis") {
                comment(&body[i + 7..], &mut tags);
            }
            let codec = if let Some(i) = find(b"OpusHead") {
                channels = speakers(*body.get(i + 9).unwrap_or(&0) as usize);
                "Opus"
            } else if let Some(i) = find(b"\x01vorbis") {
                channels = speakers(*body.get(i + 11).unwrap_or(&0) as usize);
                "Vorbis"
            } else if find(b"\x7fFLAC").is_some() {
                "FLAC"
            } else {
                "Unknown"
            };
            ("Ogg", codec.into())
        }
        h if h.starts_with(b"RIFF") || h.starts_with(b"RF64") => {
            let (name, more, r) = wave(&body).unwrap_or_default();
            tags.extend(more);
            rate = rate.max(r);
            ("WAVE", name)
        }
        h if h.starts_with(b"FORM") => ("AIFF", "PCM".into()),
        h if h.starts_with(&[0x30, 0x26, 0xb2, 0x75]) => {
            let (codecs, more) = windows(&body);
            tags.extend(more);
            for (k, name) in codecs {
                let s = out.section(if k == 1 { "Video" } else { "Audio" });
                s.row("Codec", name.clone());
                if let Some(m) = m {
                    if k == 1 && m.w > 0 {
                        s.row("Picture size", format!("{} × {}", m.w, m.h));
                        s.row("Frame rate", format!("{} fps", trim(m.fps)));
                    } else if k != 1 {
                        s.row(
                            "Sample rate",
                            format!("{} kHz", trim(m.rate as f64 / 1000.)),
                        );
                    }
                }
                out.summary.push(name)
            }
            ("Windows Media (ASF)", String::new())
        }
        h if h.starts_with(b"\x89PNG") => {
            kind = "Picture";
            if let Some(i) = body.windows(9).position(|w| w == b"Software\0") {
                encoder_name = body[i + 9..].split(|&c| c == 0 || c > 126).next()
            }
            ("PNG", "PNG".into())
        }
        h if h.starts_with(&[0xff, 0xd8, 0xff]) => {
            kind = "Picture";
            ("JPEG", "JPEG".into())
        }
        h if h.starts_with(b"GIF8") => {
            kind = "Picture";
            ("GIF", "GIF".into())
        }
        h if h.starts_with(b"BM") => {
            kind = "Picture";
            ("BMP", "Uncompressed or run length".into())
        }
        h if h.starts_with(b"YUV4MPEG2") => {
            kind = "Video";
            ("YUV4MPEG2", "Uncompressed".into())
        }
        _ if aac::header(&body).is_some() => ("ADTS", frame(Codec::Aac, &body)),
        _ if ac3::header(&body).is_some() => ("Sound stream", frame(Codec::Dolby, &body)),
        _ if crate::mp3::header(&body).is_some() || crate::mp2::header(&body).is_some() => {
            ("MPEG audio", frame(Codec::Mpa, &body))
        }
        _ => ("Unknown", String::new()),
    };
    let duration = m.map_or(0., Media::duration);
    let s = out.sections.first_mut().unwrap();
    s.row("Container", format);
    if duration > 0. && kind != "Picture" {
        s.row("Duration", clock(duration));
        s.row("Overall bit rate", pace(input.len as f64 * 8. / duration));
    }
    if !codec.is_empty() {
        let s = out.section(kind);
        s.row("Codec", codec.clone());
        s.row("Channels", channels.clone());
        if kind == "Audio" && rate > 0 {
            s.row("Sample rate", format!("{} kHz", trim(rate as f64 / 1000.)));
        }
        if let Some(m) = m.filter(|m| m.w > 0) {
            s.row("Picture size", format!("{} × {}", m.w, m.h));
            if kind == "Video" {
                s.row("Frame rate", format!("{} fps", trim(m.fps)));
            }
            if let Some((depth, chroma, _)) = m.native {
                s.row("Samples", format!("{depth} bit {}", samples(chroma)));
            }
        }
        if let Some(name) = signature(&body[..body.len().min(1 << 14)]) {
            encoder(s, &name)
        }
        if let Some(name) = encoder_name {
            s.row("Encoder", String::from_utf8_lossy(name));
        }
        out.summary = vec![codec, channels];
        if let Some(m) = m.filter(|m| m.w > 0) {
            out.summary.push(format!("{} × {}", m.w, m.h))
        }
        out.summary.retain(|v| !v.is_empty())
    }
    if !tags.is_empty() {
        let s = out.section("Tags");
        for (name, value) in tags {
            s.row(&name, value);
        }
    }
}
/// Describe a file. Media that is open already saves reading it again.
pub fn details(path: &Path, media: Option<&mut Media>) -> Details {
    let mut out = Details::default();
    let s = out.section("File");
    s.location(path);
    if !crate::network::remote(path) {
        if let Ok(meta) = File::open(path).and_then(|f| f.metadata()) {
            s.row("Size", bytes(meta.len()));
        }
    }
    let mut media = media;
    if let Some(m) = &mut media
        && let Some(mut movie) = m.movie.take()
    {
        movie.describe(&mut out, m);
        m.movie = Some(movie);
        return out;
    }
    let input = File::open(path).ok().and_then(|f| Input::new(Box::new(f)));
    let Some(mut input) = input else {
        if let Some(m) = media.filter(|m| m.w > 0) {
            let s = out.section("Video");
            s.row("Picture size", format!("{} × {}", m.w, m.h));
        }
        return out;
    };
    let name = path.to_string_lossy();
    if media.is_none() {
        match demux::open(&mut input, &name, false) {
            Ok(Some(l)) => {
                layout(&mut out, &mut input, &l, None, &[]);
                return out;
            }
            Err(e) => {
                out.sections[0].row("Condition", e);
            }
            _ => (),
        }
    }
    loose(&mut out, &mut input, media.as_deref());
    out
}
#[test]
fn encoder_names() {
    let b = b"\x05\xffx264 - core 164 r3095 baee400 - H.264/MPEG-4 AVC codec - Copyleft \
              2003-2022 - http://www.videolan.org/x264.html - options: cabac=1 ref=3\0";
    let mut s = Section {
        title: String::new(),
        rows: vec![],
    };
    encoder(&mut s, &signature(b).unwrap());
    assert_eq!(s.rows[0].1, "x264 core 164 r3095 baee400");
    assert_eq!(
        s.rows[1],
        ("Encoder settings".into(), "cabac=1 ref=3".into())
    );
    assert_eq!(signature(b"\0\0LAME3.100UUU").as_deref(), Some("LAME3.100"));
    assert_eq!(signature(b"nothing here"), None);
    assert_eq!(bytes(1234567), "1.23 MB (1,234,567 bytes)");
}
#[test]
fn tag_readers() {
    let mut tags = vec![];
    let mut b = b"ID3\x04\0\0\0\0\0\x1aTSSE\0\0\0\x06\0\0\x03Lavf6".to_vec();
    b.extend([0; 16]);
    assert_eq!(id3(&b, &mut tags), Some(36));
    assert_eq!(tags, [("Encoder".into(), "Lavf6".into())]);
    tags.clear();
    let mut b = vec![3, 0, 0, 0];
    b.extend(b"lib\x01\0\0\0\x0a\0\0\0TITLE=Song");
    comment(&b, &mut tags).unwrap();
    assert_eq!(tags[0], ("Encoder library".into(), "lib".into()));
    assert_eq!(tags[1], ("Title".into(), "Song".into()));
    // Lengths that lead past the end are no harm.
    assert_eq!(comment(&[255; 8], &mut tags), None);
}
