// What a file is and what made it, for display. Most of it comes from the
// container. Encoders also leave their name in the streams themselves.
use crate::system::MediaFile as File;
mod audio;
mod loose;
mod tags;
mod tracks;
mod video;
use crate::{
    Media, aac, ac3, alac,
    binary::le,
    binary::short,
    camera::{dv, prores, vc3},
    color::{Chroma, Signal},
    demux::{self, Codec, Input, Layout, Packet, Track, raw},
    dts, mpeg4,
};
use audio::{sound, speakers};
use loose::loose;
use std::path::Path;
pub(crate) use tags::comment;
use tags::{id3, wave, windows};
pub(crate) use tracks::layout;
use video::video;
/// Titled groups of names and values.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default)]
pub struct Details {
    /// Display sections in report order, including file location if known.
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
    /// Format all sections as plain text, including any paths or addresses
    /// supplied by the caller.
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
fn primaries(c: Signal) -> &'static str {
    match c.primaries {
        1 => "BT.709",
        4 => "BT.470 M",
        5 => "BT.601 (625 lines)",
        6 | 7 => "BT.601 (525 lines)",
        9 => "BT.2020",
        11 => "DCI-P3",
        12 => "Display P3",
        _ => "",
    }
}
fn transfer(c: Signal) -> &'static str {
    match c.transfer {
        1 | 6 | 14 | 15 => "SDR",
        13 => "sRGB",
        8 => "linear",
        16 => "HDR (PQ)",
        18 => "HDR (HLG)",
        _ => "",
    }
}
fn matrix(c: Signal) -> &'static str {
    match c.matrix {
        0 if c.primaries == 0 && c.transfer == 0 => "",
        1 if c.primaries != 1 => "BT.709 matrix",
        5 | 6 if !matches!(c.primaries, 5..=7) => "BT.601 matrix",
        8 => "YCgCo matrix",
        9 | 10 if c.primaries != 9 => "BT.2020 matrix",
        _ => "",
    }
}
fn color(s: &mut Section, c: Signal) {
    let list = [primaries(c), transfer(c), matrix(c)];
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
pub(crate) fn read(input: &mut Input, t: &Track, p: &Packet) -> Vec<u8> {
    let n = (p.size as usize).min(1 << 16);
    let b = match &t.joined {
        Some(j) => j.read(input, p.pos, n).unwrap_or_default(),
        None => input.peek(p.pos, n).to_vec(),
    };
    [&t.prefix[..], &b].concat()
}
/// Describe a file. Media that is open already saves reading it again.
pub fn details(path: &Path, media: Option<&mut Media>) -> Details {
    let mut out = Details::default();
    let s = out.section("File");
    s.location(path);
    if !crate::network::remote(path)
        && let Ok(meta) = File::open(path).and_then(|f| f.metadata())
    {
        s.row("Size", bytes(meta.len()));
    }
    let mut media = media;
    if let Some(m) = &mut media
        && let Some(mut movie) = m.movie.take()
    {
        movie.describe(&mut out, m);
        m.movie = Some(movie);
        return out;
    }

    inspect(path, media.as_deref(), out)
}
fn inspect(path: &Path, media: Option<&Media>, mut out: Details) -> Details {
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
                layout(&mut out, (&mut input, &l), None, &[]);
                return out;
            }
            Err(e) => {
                out.sections[0].row("Condition", e);
            }
            _ => (),
        }
    }
    loose(&mut out, &mut input, media);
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
