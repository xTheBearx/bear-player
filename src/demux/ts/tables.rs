//! Collect transport tables, select a program and resolve its stream descriptors.
use super::*;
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
/// Codec and language of a stream listed in a program map.
fn describe(kind: u8, mut desc: &[u8], bluray: bool) -> Track {
    let mut language = String::new();
    let mut speakers = 2;
    let mut codec = registered(kind, bluray);
    while desc.len() >= 2 {
        let n = desc[1] as usize;
        let Some(body) = desc.get(2..2 + n) else {
            break;
        };
        match desc[0] {
            0x0a if n >= 3 => language = String::from_utf8_lossy(&body[..3]).to_ascii_lowercase(),
            _ if kind != 6 => (),
            0x7f if n >= 2 && body[0] == 0x80 => speakers = body[1] as usize,
            _ => {
                if let Some(found) = private(desc[0], body.get(..4)) {
                    codec = found;
                }
            }
        }
        desc = &desc[2 + n..]
    }
    let mut t = Track::new(codec, format!("{kind:#04x}"));

    configure_opus(&mut t, speakers);
    t.language = language;
    t
}
fn configure_opus(t: &mut Track, speakers: usize) {
    let name = |s: &str| Codec::Other(s.into());
    if t.codec == Codec::Opus {
        t.channels = speakers.max(2);
        match crate::opus::head(speakers) {
            Some(b) => t.private = b,
            None => t.codec = name("Opus with an unusual channel layout"),
        }
    }
}

fn registered(kind: u8, bluray: bool) -> Codec {
    match kind {
        1 | 2 => Codec::Mpeg,
        3 | 4 => Codec::Mpa,
        0x0f | 0x11 => Codec::Aac,
        0x1b => Codec::Avc,
        0x24 => Codec::Hevc,
        0x33 => Codec::Vvc,
        0xea => Codec::Vc1,
        0x10 => Codec::Mpeg4(Flavour::Mpeg4([0; 4])),
        _ => extended(kind, bluray),
    }
}
fn extended(kind: u8, bluray: bool) -> Codec {
    let name = |s: &str| Codec::Other(s.into());
    match kind {
        0x81 | 0x84 | 0x87 | 0xa1 | 0xc1 | 0xc2 => Codec::Dolby,
        0x80 if bluray => name("Blu-ray PCM"),
        0x80 => Codec::Mpeg,
        0x82 | 0x85 | 0x86 | 0x8a | 0xa2 => Codec::Dts,
        0x83 => name("Dolby TrueHD"),
        0x90 | 0x91 => name("Blu-ray subtitles"),
        _ => name("Data"),
    }
}
fn private(tag: u8, code: Option<&[u8]>) -> Option<Codec> {
    let name = |s: &str| Codec::Other(s.into());
    Some(match (tag, code) {
        (0x6a | 0x7a, _) | (5, Some(b"AC-3" | b"EAC3")) => Codec::Dolby,
        (5, Some(b"HEVC")) => Codec::Hevc,
        (5, Some(b"VVC ")) => Codec::Vvc,
        (5, Some(b"VC-1")) => Codec::Vc1,
        (5, Some(b"Opus")) => Codec::Opus,
        (0x7b, _) | (5, Some(b"DTS1" | b"DTS2" | b"DTS3")) => Codec::Dts,
        (0x56, _) => name("Teletext"),
        (0x59, _) => name("DVB subtitles"),
        _ => return data(tag, code),
    })
}
fn data(tag: u8, code: Option<&[u8]>) -> Option<Codec> {
    let name = |s: &str| Codec::Other(s.into());
    Some(match (tag, code) {
        (5, Some(b"AV01")) => name("AV1 in MPEG-TS"),
        (5, Some(b"BSSD")) => name("SMPTE 302M"),
        _ => return None,
    })
}
/// Stream identifiers and tracks of the first program with pictures.
pub(super) fn programs(input: &mut Input, step: usize) -> Option<Vec<(usize, Track)>> {
    let mut tables: std::collections::HashMap<usize, Psi> = Default::default();
    let mut catalog = Catalog::default();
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

        if !catalog.candidate(&c) {
            continue;
        }
        let Some(b) = tables.entry(c.pid).or_default().push(c.data, c.start) else {
            continue;
        };

        if catalog.record(c.pid, &b)? {
            break;
        }
    }
    Some(catalog.choice.unwrap_or_default())
}
#[derive(Default)]
struct Catalog {
    maps: Vec<usize>,
    seen: Vec<usize>,
    choice: Option<Vec<(usize, Track)>>,
}
impl Catalog {
    fn candidate(&self, c: &Cell<'_>) -> bool {
        // Without the first table any stream may hold a program map.
        if c.pid == 8191
            || c.data.is_empty()
            || !self.maps.is_empty() && c.pid != 0 && !self.maps.contains(&c.pid)
        {
            return false;
        }
        if c.start && c.data.starts_with(&[0, 0, 1]) {
            return false;
        }
        true
    }
    fn record(&mut self, pid: usize, b: &[u8]) -> Option<bool> {
        if pid == 0 && b[0] == 0 {
            self.associate(b)?;
            return Some(false);
        }
        if b[0] != 2 || b.len() < 12 {
            return Some(false);
        }
        if self.seen.contains(&pid) {
            // Every program has been looked at once.
            return Some(self.maps.iter().all(|p| self.seen.contains(p)));
        }
        self.seen.push(pid);
        let list = streams(b)?;
        if list.iter().any(|t| t.1.codec.video()) {
            self.choice = Some(list);
            return Some(true);
        }
        if self.choice.is_none() && list.iter().any(|t| t.1.codec.audio()) {
            self.choice = Some(list);
        }
        Some(false)
    }
    fn associate(&mut self, b: &[u8]) -> Option<()> {
        for pair in b.get(8..).unwrap_or_default().as_chunks::<4>().0 {
            let pid = word(pair, 2)? & 8191;
            if word(pair, 0) != Some(0) && !self.maps.contains(&pid) {
                self.maps.push(pid)
            }
        }
        Some(())
    }
}
fn streams(b: &[u8]) -> Option<Vec<(usize, Track)>> {
    let mut i = 12 + (word(b, 10)? & 4095);
    let bluray = b.windows(4).any(|w| w == b"HDMV");
    let mut list = vec![];
    while i + 5 <= b.len() {
        let next = i + 5 + (word(b, i + 3)? & 4095);
        let desc = b.get(i + 5..next.min(b.len()))?;
        list.push((word(b, i + 1)? & 8191, describe(b[i], desc, bluray)));
        i = next
    }
    Some(list)
}

#[test]
fn private_stream_descriptors_preserve_language_and_ignore_truncated_tail() {
    let desc = b"\x0a\x03ENG\x05\x04HEVC\x05\x05DTS1";
    let video = describe(6, desc, false);
    assert_eq!(video.codec, Codec::Hevc);
    assert_eq!(video.language, "eng");
    // Private-stream overrides cannot change a stream with an explicit type.
    let sound = describe(0x0f, desc, false);
    assert_eq!(sound.codec, Codec::Aac);
    assert_eq!(sound.language, "eng");
    assert_eq!(describe(0x80, &[], false).codec, Codec::Mpeg);
    assert_eq!(
        describe(0x80, &[], true).codec,
        Codec::Other("Blu-ray PCM".into())
    );
}

#[test]
fn catalog_waits_for_video_and_keeps_first_audio_fallback() {
    let mut catalog = Catalog::default();
    let mut table = [0; 17];
    table[0] = 2;
    table[12] = 0x0f;
    assert_eq!(catalog.record(4, &table), Some(false));
    table[12] = 0x81;
    assert_eq!(catalog.record(7, &table), Some(false));
    assert_eq!(catalog.choice.as_ref().unwrap()[0].1.codec, Codec::Aac);
    table[12] = 0x1b;
    assert_eq!(catalog.record(9, &table), Some(true));
    assert_eq!(catalog.choice.unwrap()[0].1.codec, Codec::Avc);
}
