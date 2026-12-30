//! Read tags and codec identifiers from standalone media files.

use super::*;

/// Fields of an ID3 tag, version 2.3 and 2.4.
pub(super) fn id3(b: &[u8], tags: &mut Vec<(String, String)>) -> Option<usize> {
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
pub(super) fn wave(b: &[u8]) -> Option<(String, Vec<(String, String)>, usize)> {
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
pub(super) fn windows(b: &[u8]) -> (Vec<(usize, String)>, Vec<(String, String)>) {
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
