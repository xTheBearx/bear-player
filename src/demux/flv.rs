// Flash Video: AVC, HEVC, AV1 and VP9 pictures with AAC, MP3 and PCM sound,
// including the extended tags of Enhanced RTMP.
use super::*;
use crate::mix;
fn plausible(b: &[u8]) -> bool {
    b.len() >= 15 && matches!(b[0], 8 | 9 | 18) && b[8..11] == [0, 0, 0] && number(&b[1..4]) > 0
}
/// Script data: only named numbers and strings of the first object.
fn script(layout: &mut Layout, b: &[u8]) {
    let mut i = 0;
    while i + 3 < b.len() {
        let n = number(&b[i..i + 2]) as usize;
        let Some(key) = b.get(i + 2..i + 2 + n).filter(|k| {
            (4..=32).contains(&n) && k.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
        }) else {
            i += 1;
            continue;
        };
        let value = &b[i + 2 + n..];
        match (key, value.first()) {
            (b"duration", Some(0)) if value.len() >= 9 => {
                layout.duration = f64::from_bits(number(&value[1..9]))
            }
            (_, Some(2)) if value.len() >= 3 => {
                let len = number(&value[1..3]) as usize;
                let name = match key {
                    b"encoder" | b"metadatacreator" => "Encoder",
                    b"title" => "Title",
                    _ => "",
                };
                if let Some(v) = value.get(3..3 + len)
                    && !name.is_empty()
                {
                    layout.tag(name, String::from_utf8_lossy(v))
                }
            }
            _ => (),
        }
        i += 2 + n
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut layout = Layout::new("Flash Video");
    let end = input.len;
    let mut pos = match input.peek(0, 9) {
        h if h.starts_with(b"FLV") && h.len() == 9 => number(&h[5..9]) + 4,
        _ => 0,
    };
    let mut gaps = 0;
    let mut wide = 0i64;
    // Track numbers of sound and pictures and the gaps each has seen.
    let (mut audio, mut video) = (None, None);
    let mut last = [0i64; 2];
    let mut count = 0;
    while pos + 11 < end {
        index::active()?;
        let h = input.peek(pos, 32).to_vec();
        if !plausible(&h) {
            layout.damaged = true;
            gaps += 1;
            match input.find(pos + 1, end, 32, |b| {
                plausible(b) && matches!(b[0], 8 | 9) && number(&b[1..4]) > 4
            }) {
                Some(p) => pos = p,
                None => break,
            }
            continue;
        }
        let n = number(&h[1..4]);
        let body = pos + 11;
        pos = body + n + 4;
        if body + n > end {
            layout.damaged = true;
            break;
        }
        count += 1;
        if count > COUNT {
            return None;
        }
        let stamp = (h[7] as i64) << 24 | number(&h[4..7]) as i64;
        let kind = (h[0] == 9) as usize;
        let mut ms = stamp + wide;
        if ms < last[kind] - (1 << 30) {
            wide += 1 << 32;
            ms += 1 << 32
        }
        last[kind] = ms;
        let time = ms as f64 / 1000.;
        let first = h[11];
        if h[0] == 18 {
            let b = input.get(body, n as usize)?.to_vec();
            script(&mut layout, &b);
            continue;
        }
        if h[0] == 9 {
            // Frame type, codec or packet type, and where its data begins.
            let key = first >> 4 & 7 == 1;
            let (codec, tag, packet, mut at) = if first & 128 != 0 {
                let four = &h[12..16];
                let codec = match four {
                    b"avc1" => Codec::Avc,
                    b"hvc1" => Codec::Hevc,
                    b"av01" => Codec::Av1,
                    b"vp09" => Codec::Vp9,
                    b"vp08" => Codec::Vp8,
                    b"vvc1" => Codec::Other("H.266 / VVC".into()),
                    _ => Codec::Other("Unknown video".into()),
                };
                let tag = String::from_utf8_lossy(four).into_owned();
                (codec, tag, first & 15, 5)
            } else {
                let codec = match first & 15 {
                    7 => Codec::Avc,
                    12 => Codec::Hevc,
                    2 => Codec::Mpeg4(Flavour::Flash),
                    4 => Codec::Vp6(Form::Flash),
                    5 => Codec::Vp6(Form::Alpha),
                    3 | 6 => Codec::Other("Screen video".into()),
                    _ => Codec::Other("Unknown video".into()),
                };
                let (packet, at) = match first & 15 {
                    7 | 12 => (h[12], 2),
                    // A byte tells what to trim.
                    4 | 5 => (1, 2),
                    _ => (1, 1),
                };
                (codec, format!("{}", first & 15), packet, at)
            };
            if first >> 4 & 7 == 5 {
                continue;
            }
            let (i, seen) = *video.get_or_insert_with(|| {
                layout.tracks.push(Track::new(codec.clone(), tag));
                (layout.tracks.len() - 1, 0)
            });
            let t = &mut layout.tracks[i];
            if t.codec != codec {
                continue;
            }
            if let (Codec::Vp6(_), 0) = (&codec, t.packets.len()) {
                t.private = vec![h[12]]
            }
            let mut shift = 0;
            let nals = matches!(codec, Codec::Avc | Codec::Hevc);
            if nals && (first & 128 == 0 || packet == 1) {
                shift = (number(&h[11 + at as usize..14 + at as usize]) as i32) << 8 >> 8;
                at += 3
            }
            let size = n.saturating_sub(at);
            match packet {
                0 => {
                    let mut data = input.get(body + at, size as usize)?.to_vec();
                    if codec == Codec::Av1 {
                        data.drain(..4.min(data.len()));
                    }
                    if t.private.is_empty() {
                        t.private = data
                    } else if t.private != data
                        && t.changes.last().is_none_or(|c| c.1 != data)
                        && !data.is_empty()
                    {
                        t.changes.push((t.packets.len(), data))
                    }
                }
                1 | 3 if size > 0 => {
                    let mut p = Packet::new(body + at, size as usize, time + shift as f64 / 1000.);
                    p.key = key;
                    p.broken = seen != gaps;
                    video = Some((i, gaps));
                    t.packets.push(p)
                }
                _ => (),
            }
            continue;
        }
        let format = first >> 4;
        let (codec, packet, at) = match format {
            10 => (Codec::Aac, h[12], 2),
            2 | 14 => (Codec::Mpa, 1, 1),
            0 | 1 | 3 | 7 | 8 => (Codec::Pcm, 1, 1),
            9 => {
                let codec = match &h[12..16] {
                    b"Opus" => Codec::Opus,
                    b"fLaC" => Codec::Flac,
                    b"ac-3" | b"ec-3" => Codec::Dolby,
                    b".mp3" => Codec::Mpa,
                    b"mp4a" => Codec::Aac,
                    _ => Codec::Other("Unknown audio".into()),
                };
                (codec, first & 15, 5)
            }
            4..=6 => (Codec::Other("Nellymoser".into()), 1, 1),
            11 => (Codec::Other("Speex".into()), 1, 1),
            _ => (Codec::Other("Unknown audio".into()), 1, 1),
        };
        let (i, seen) = *audio.get_or_insert_with(|| {
            let mut t = Track::new(codec.clone(), format!("{format}"));
            t.rate = [5512, 11025, 22050, 44100][(first >> 2 & 3) as usize];
            t.channels = 1 + (first & 1) as usize;
            if codec == Codec::Pcm {
                let (kind, bits) = match format {
                    7 => (6, 8),
                    8 => (7, 8),
                    _ => (1, 8 << (first >> 1 & 1)),
                };
                if kind != 1 {
                    t.rate = 8000
                }
                t.bits = bits;
                t.pcm = pcm::Format::new(t.rate, bits, kind, false, mix::wave_order(t.channels));
                if format == 1 {
                    t.codec = Codec::Other("Flash ADPCM".into())
                }
            }
            layout.tracks.push(t);
            (layout.tracks.len() - 1, 0)
        });
        let t = &mut layout.tracks[i];
        if t.codec != codec || n <= at {
            continue;
        }
        let size = (n - at) as usize;
        if packet == 0 {
            if t.private.is_empty() {
                t.private = input.get(body + at, size)?.to_vec();
                if codec == Codec::Flac {
                    t.private.drain(..8.min(t.private.len()));
                }
            }
            continue;
        }
        let mut p = Packet::new(body + at, size, time);
        p.key = true;
        p.broken = seen != gaps;
        if let Some(f) = &t.pcm {
            p.length = (size / f.stride * f.unit) as f32 / f.rate as f32
        } else if let Some(v) = frames::length(t, input.peek(body + at, size.min(16))) {
            p.length = v as f32
        }
        audio = Some((i, gaps));
        t.packets.push(p)
    }
    let latest = last[0].max(last[1]) as f64 / 1000.;
    layout.damaged |= layout.duration > latest + 5.;
    if !layout.damaged {
        layout.duration = 0.
    }
    layout
        .tracks
        .iter()
        .any(|t| !t.packets.is_empty())
        .then_some(layout)
}
