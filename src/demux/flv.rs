// Flash Video: AVC, HEVC, VVC, AV1 and VP9 pictures with AAC, MP3 and PCM sound,
// including the extended tags of Enhanced RTMP.
use super::{start::Walk, *};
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

        script_value(layout, key, value);
        i += 2 + n
    }
}

fn script_value(layout: &mut Layout, key: &[u8], value: &[u8]) {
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
}
/// Reads a file tag by tag, from any of them on.
#[derive(Clone)]
pub struct Reader {
    layout: Layout,
    pos: u64,
    end: u64,
    gaps: usize,
    /// What the time stamps lack once they have passed their limit.
    wide: i64,
    /// Track numbers of sound and pictures and the gaps each has seen.
    audio: Option<(usize, usize)>,
    video: Option<(usize, usize)>,
    /// The latest time stamps of sound and pictures.
    last: [i64; 2],
    count: usize,
}
struct Tag<'a> {
    h: &'a [u8],
    body: u64,
    n: u64,
    time: f64,
}

fn video_header(h: &[u8]) -> Option<(Codec, String, u8, u64)> {
    let first = h[11];
    Some(if first & 128 != 0 {
        let four = h.get(12..16)?;
        let codec = match four {
            b"avc1" => Codec::Avc,
            b"hvc1" => Codec::Hevc,
            b"av01" => Codec::Av1,
            b"vp09" => Codec::Vp9,
            b"vp08" => Codec::Vp8,
            b"vvc1" => Codec::Vvc,
            _ => Codec::Other("Unknown video".into()),
        };
        let tag = String::from_utf8_lossy(four).into_owned();
        (codec, tag, first & 15, 5)
    } else {
        legacy_video(first, h[12])
    })
}
fn legacy_video(first: u8, second: u8) -> (Codec, String, u8, u64) {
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
        7 | 12 => (second, 2),
        // A byte tells what to trim.
        4 | 5 => (1, 2),
        _ => (1, 1),
    };
    (codec, format!("{}", first & 15), packet, at)
}
fn configure(t: &mut Track, b: &[u8]) {
    let mut data = b.to_vec();
    if t.codec == Codec::Av1 {
        data.drain(..4.min(data.len()));
    }
    if t.private.is_empty() {
        t.private = data
    } else if t.private != data && t.changes.last().is_none_or(|c| c.1 != data) && !data.is_empty()
    {
        t.changes.push((t.packets.len(), data))
    }
}
fn audio_header(h: &[u8]) -> Option<(Codec, u8, u64)> {
    let first = h[11];
    let format = first >> 4;
    Some(match format {
        10 => (Codec::Aac, h[12], 2),
        2 | 14 => (Codec::Mpa, 1, 1),
        0 | 1 | 3 | 7 | 8 => (Codec::Pcm, 1, 1),
        9 => {
            let codec = extended_audio(h.get(12..16)?);
            (codec, first & 15, 5)
        }
        4..=6 => (Codec::Other("Nellymoser".into()), 1, 1),
        11 => (Codec::Other("Speex".into()), 1, 1),
        _ => (Codec::Other("Unknown audio".into()), 1, 1),
    })
}

fn extended_audio(four: &[u8]) -> Codec {
    match four {
        b"Opus" => Codec::Opus,
        b"fLaC" => Codec::Flac,
        b"ac-3" | b"ec-3" => Codec::Dolby,
        b".mp3" => Codec::Mpa,
        b"mp4a" => Codec::Aac,
        _ => Codec::Other("Unknown audio".into()),
    }
}
fn sound(first: u8, codec: Codec) -> Track {
    let format = first >> 4;
    let mut t = Track::new(codec, format!("{format}"));
    t.id = 1;
    t.rate = [5512, 11025, 22050, 44100][(first >> 2 & 3) as usize];
    t.channels = 1 + (first & 1) as usize;
    if t.codec == Codec::Pcm {
        let (kind, bits) = match format {
            7 => (6, 8),
            8 => (7, 8),
            _ => (1, 8 << (first >> 1 & 1)),
        };
        if kind != 1 {
            t.rate = 8000
        }
        t.bits = bits;
        t.pcm = pcm::Encoding::new(bits, kind, false).format(t.rate, mix::wave_order(t.channels));
        if format == 1 {
            t.codec = Codec::Other("Flash ADPCM".into())
        }
    }

    t
}

impl Reader {
    pub fn new(input: &mut Input) -> Self {
        Self {
            layout: Layout::new("Flash Video"),
            pos: match input.peek(0, 9) {
                h if h.starts_with(b"FLV") && h.len() == 9 => number(&h[5..9]) + 4,
                _ => 0,
            },
            end: input.len,
            gaps: 0,
            wide: 0,
            audio: None,
            video: None,
            last: [0; 2],
            count: 0,
        }
    }

    fn tag(&mut self, input: &mut Input) -> Option<()> {
        let h = input.peek(self.pos, 32).to_vec();
        if !plausible(&h) {
            self.resync(input);
            return Some(());
        }
        let n = number(&h[1..4]);
        let body = self.pos + 11;
        self.pos = body + n + 4;
        if body + n > self.end {
            self.layout.damaged = true;
            return Some(());
        }
        self.count += 1;

        (self.count <= COUNT).then_some(())?;
        let time = self.timestamp(&h);
        let tag = Tag {
            h: &h,
            body,
            n,
            time,
        };
        match h[0] {
            18 => script(&mut self.layout, input.get(body, n as usize)?),
            9 => self.video_tag(input, tag)?,
            _ => self.audio_tag(input, tag)?,
        }
        Some(())
    }
    fn resync(&mut self, input: &mut Input) {
        self.layout.damaged = true;
        self.gaps += 1;
        self.pos = input
            .find(self.pos + 1, self.end, 32, |b| {
                plausible(b) && matches!(b[0], 8 | 9) && number(&b[1..4]) > 4
            })
            .unwrap_or(self.end);
    }
    fn timestamp(&mut self, h: &[u8]) -> f64 {
        let Self { wide, last, .. } = self;
        let stamp = (h[7] as i64) << 24 | number(&h[4..7]) as i64;
        let kind = (h[0] == 9) as usize;
        let mut ms = stamp + *wide;
        if ms < last[kind] - (1 << 30) {
            *wide += 1 << 32;
            ms += 1 << 32
        }
        last[kind] = ms;
        ms as f64 / 1000.
    }

    fn video_track(&mut self, codec: &Codec, tag: String, h: &[u8]) -> Option<(usize, usize)> {
        let (i, seen) = *self.video.get_or_insert_with(|| {
            self.layout.tracks.push(Track::new(codec.clone(), tag));
            (self.layout.tracks.len() - 1, 0)
        });
        let t = &mut self.layout.tracks[i];
        if &t.codec != codec {
            return None;
        }
        if let (Codec::Vp6(_), 0) = (codec, t.packets.len()) {
            t.private = vec![h[12]]
        }

        Some((i, seen))
    }
    fn video_tag(&mut self, input: &mut Input, tag: Tag) -> Option<()> {
        let Tag { h, body, n, time } = tag;
        let first = h[11];
        let key = first >> 4 & 7 == 1;
        let (codec, tag, packet, at) = video_header(h)?;
        if first >> 4 & 7 == 5 {
            return Some(());
        }
        let Some((i, seen)) = self.video_track(&codec, tag, h) else {
            return Some(());
        };
        let t = &mut self.layout.tracks[i];
        let (at, shift) = video_shift(h, &codec, packet, at)?;
        let size = n.saturating_sub(at);
        match packet {
            0 => {
                configure(t, input.get(body + at, size as usize)?);
            }
            1 | 3 if size > 0 => {
                let mut p = Packet::new(body + at, size as usize, time + shift as f64 / 1000.);
                p.key = key;
                p.broken = seen != self.gaps;
                self.video = Some((i, self.gaps));
                t.packets.push(p)
            }
            _ => (),
        }
        Some(())
    }
    fn audio_tag(&mut self, input: &mut Input, tag: Tag) -> Option<()> {
        let Tag { h, body, n, time } = tag;
        let first = h[11];
        let (codec, packet, at) = audio_header(h)?;
        let (i, seen) = *self.audio.get_or_insert_with(|| {
            self.layout.tracks.push(sound(first, codec.clone()));
            (self.layout.tracks.len() - 1, 0)
        });
        let t = &mut self.layout.tracks[i];
        if t.codec != codec || n <= at {
            return Some(());
        }
        let size = (n - at) as usize;

        if packet == 0 {
            return configure_audio(t, input, body + at, size);
        }
        let mut p = Packet::new(body + at, size, time);
        p.key = true;
        p.broken = seen != self.gaps;
        if let Some(f) = &t.pcm {
            p.length = (size / f.stride * f.unit) as f32 / f.rate as f32
        } else if let Some(v) = frames::length(t, input.peek(body + at, size.min(16))) {
            p.length = v as f32
        }
        self.audio = Some((i, self.gaps));
        t.packets.push(p);
        Some(())
    }
    fn finish(mut self) -> Option<Layout> {
        let latest = self.last();
        let layout = &mut self.layout;
        // Not all of it need have been read.
        if self.pos + 11 >= self.end {
            layout.damaged |= layout.duration > latest + 5.
        }
        if !layout.damaged {
            layout.duration = 0.
        }
        let mut tracks = layout.tracks.iter();
        tracks.any(|t| !t.packets.is_empty()).then_some(self.layout)
    }
}
impl Walk for Reader {
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        index::active()?;
        if self.pos + 11 >= self.end {
            return Some(false);
        }
        self.tag(input)?;
        Some(true)
    }
    fn last(&self) -> f64 {
        if self.count == 0 {
            return f64::NAN;
        }
        self.last[0].max(self.last[1]) as f64 / 1000.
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
    fn enter(&self, input: &mut Input, mut pos: u64) -> Option<Box<dyn Walk>> {
        let mut new = self.clone();
        if pos == 0 {
            new.pos = Self::new(input).pos
        } else {
            // The size of a tag follows it once more.
            loop {
                pos = input.find(pos, self.end, 32, plausible)?;
                let n = 11 + number(input.get(pos + 1, 3)?);
                if input.get(pos + n, 4).is_some_and(|b| number(b) == n) {
                    break;
                }
                pos += 1
            }
            new.pos = pos
        }
        new.layout.damaged = false;
        for t in &mut new.layout.tracks {
            t.packets.clear();
            t.changes.clear()
        }
        for seen in [&mut new.audio, &mut new.video].into_iter().flatten() {
            seen.1 = new.gaps
        }
        (new.wide, new.last, new.count) = (0, [0; 2], 0);
        Some(Box::new(new))
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish()
}

#[test]
fn truncated_enhanced_headers_do_not_consume_the_next_tag() {
    let mut h = [0; 15];
    h[11] = 0x91;
    assert!(audio_header(&h).is_none());
    assert!(video_header(&h).is_none());
}

#[test]
fn tag_clock_rolls_forward_independently_of_the_codec() {
    let mut input = Input::new(Box::new(std::io::Cursor::new(Vec::<u8>::new()))).unwrap();
    let mut reader = Reader::new(&mut input);
    let mut header = [0; 12];
    header[0] = 9;
    header[4..8].fill(255);
    let first = reader.timestamp(&header);
    header[4..8].fill(0);
    let second = reader.timestamp(&header);
    assert!((second - first - 0.001).abs() < 1e-8);
}

fn video_shift(h: &[u8], codec: &Codec, packet: u8, mut at: u64) -> Option<(u64, i32)> {
    let first = h[11];
    let mut shift = 0;
    let nals = matches!(codec, Codec::Avc | Codec::Hevc | Codec::Vvc);
    if nals && (first & 128 == 0 || packet == 1) {
        shift = (number(h.get(11 + at as usize..14 + at as usize)?) as i32) << 8 >> 8;
        at += 3
    }

    Some((at, shift))
}
fn configure_audio(t: &mut Track, input: &mut Input, pos: u64, size: usize) -> Option<()> {
    if t.private.is_empty() {
        t.private = input.get(pos, size)?.to_vec();
        if t.codec == Codec::Flac {
            t.private.drain(..8.min(t.private.len()));
        }
    }

    Some(())
}

#[test]
fn video_shift_sign_extends_the_24_bit_composition_offset() {
    let mut tag = [0u8; 16];
    tag[13..].copy_from_slice(&[255, 255, 254]);
    assert_eq!(video_shift(&tag, &Codec::Avc, 1, 2), Some((5, -2)));
    assert_eq!(video_shift(&tag[..15], &Codec::Avc, 1, 2), None);
    assert_eq!(video_shift(&tag, &Codec::Vp9, 1, 2), Some((2, 0)));
}
