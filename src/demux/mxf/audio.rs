//! Interpret MXF PCM and compressed audio, group voices and timestamp sound packets.
use super::*;
/// Codec of the sound from its label, nothing for samples.
fn compression(about: Option<&Set>) -> Option<Codec> {
    let coding = label(about, 0x3d06);
    let container = label(about, 0x3004);
    let other = |s: &str| Some(Codec::Other(s.into()));
    match (coding, container) {
        ([4, 2, 2, 2, 3, 2, 1, _], _) => Some(Codec::Dolby),
        ([4, 2, 2, 2, 3, 2, 0x1c, _], _) => other("Dolby E"),
        ([4, 2, 2, 2, 3, 2, ..], _) => Some(Codec::Mpa),
        ([4, 2, 2, 2, 3, 3, ..] | [4, 2, 2, 2, 4, 3 | 4, ..], _) => Some(Codec::Aac),
        (_, [0x0d, 1, 3, 1, 2, 4, 0x40..=0x5f, _]) => Some(Codec::Mpa),
        (_, [0x0d, 1, 3, 1, 2, 0x16..=0x18, ..]) => Some(Codec::Aac),
        _ => None,
    }
}
/// The sound of a track. Several voices in one track become pairs.
pub(super) fn sound(input: &mut Input, f: &Found, e: &Entry) -> Option<Vec<Track>> {
    let s = &f.streams[e.stream];

    let (mut t, digital, bits) = description(s, e);
    if s.secret {
        t.codec = Codec::Other("Encrypted audio".into());
        return Some(vec![t]);
    }
    if let Some(codec) = compression(e.about) {
        t.codec = codec;

        return compressed(input, s, e, t);
    }
    t.bits = bits;

    Some(voices(input.len, s, e, (digital, t)))
}
fn voices(end: u64, s: &Stream, e: &Entry, (digital, mut t): (bool, Track)) -> Vec<Track> {
    let channels = t.channels;
    let (pairs, format) = formats(&t, e, digital);
    let Some(first) = format(0) else {
        t.codec = Codec::Other("Unusual PCM".into());
        return vec![t];
    };
    let stride = first.stride as u64;
    t.pcm = Some(first);

    let pcm = Samples {
        end,
        digital,
        stride,
    };
    pcm.read(s, e, &mut t);
    if !pairs || channels < 3 {
        return vec![t];
    }
    let list = (0..channels).step_by(2).filter_map(|i| {
        let mut t = t.clone();
        t.pcm = Some(format(i)?);
        t.channels = (channels - i).min(2);
        t.name = format!("Channels {} and {}", i + 1, i + 2);
        Some(t)
    });
    list.collect()
}

fn description(s: &Stream, e: &Entry) -> (Track, bool, usize) {
    let word = |tag| e.about.and_then(|a| a.word(tag));
    let rate = |tag| e.about.and_then(|a| a.ratio(tag));
    let rate = rate(0x3d03).or(rate(0x3001).filter(|r| *r > 4000.));
    let rate = rate.unwrap_or(48000.).round() as usize;
    // Elements of D-10 hold eight channels in the words of AES3.
    let digital = s.key[12] == 6 && s.key[14] == 0x10;
    // Without a description the size of a unit tells what it holds.
    let per = |p: &Piece| p.size as f64 * if e.rate > 0. { e.rate } else { 25. } / rate as f64;
    let whole = s.pieces.first().map_or(0, |p| (per(p) + 0.01) as usize);
    let (voices, guess) = match whole {
        n if digital || n == 0 => (if digital { 8 } else { 1 }, 16),
        n if n % 3 == 0 => (n / 3, 24),
        n => (n.div_ceil(2), 16),
    };
    let channels = word(0x3d07).unwrap_or(voices).clamp(1, 64);
    let bits = word(0x3d01).filter(|n| (8..=32).contains(n));
    let bits = bits.unwrap_or(if e.about.is_some() { 16 } else { guess });
    let mut t = Track::new(Codec::Pcm, "");
    t.name = e.name.clone();
    (t.rate, t.channels) = (rate, channels);

    (t, digital, bits)
}
fn units(e: &Entry, unit: u64) -> f64 {
    let fps = if e.rate > 0. { e.rate } else { 25. };
    (unit as f64 - e.origin) / fps
}
fn compressed(input: &mut Input, s: &Stream, e: &Entry, mut t: Track) -> Option<Vec<Track>> {
    let end = input.len;
    let mut base = 0;
    let (mut chunks, mut times) = (vec![], vec![]);
    for p in s.pieces.iter().filter(|p| p.pos + p.size <= end) {
        let one = !clipped(e, s);
        let time = if one { units(e, p.unit) } else { f64::NAN };
        let mut at = p.pos;
        while at < p.pos + p.size {
            let n = (p.pos + p.size - at).min(1 << 20);
            chunks.push((base, at, n as u32));
            times.push((if at == p.pos { time } else { f64::NAN }, p.broken));
            (at, base) = (at + n, base + n)
        }
    }
    t.joined = Some(Joined::Chunks(chunks));
    if t.codec.audio() {
        frames::sound(input, &mut t, &times, false)?
    }
    Some(vec![t])
}
fn formats(
    t: &Track,
    e: &Entry,
    digital: bool,
) -> (bool, impl Fn(usize) -> Option<pcm::Format> + use<>) {
    let (rate, channels, bits) = (t.rate, t.channels, t.bits);
    let word = |tag| e.about.and_then(|a| a.word(tag));
    let coding = label(e.about, 0x3d06);
    let (tag, big) = match coding {
        [4, 2, 2, 2, 3, 1, 1, _] => (6, false),
        [4, 2, 2, 1, 0x7e, ..] => (1, true),
        _ => (1, false),
    };
    let align = word(0x3d0a).filter(|n| *n > 0 && n.is_multiple_of(channels) && !digital);
    let size = align.map_or(bits.div_ceil(8), |n| n / channels).min(4);
    let size = if tag == 6 { 1 } else { size };
    let stored = if digital { 8 } else { channels };
    // Voices of a tape belong together in twos. Six are those of cinema.
    let pairs = digital || !matches!(channels, 1 | 2 | 6);
    let format = move |first: usize| {
        if digital {
            pcm::Format::digital(rate, first)
        } else if pairs {
            pcm::Format::pair(rate, size * 8, tag, big, stored, first)
        } else {
            pcm::Format::new(rate, size * 8, tag, big, mix::wave_order(channels))
        }
    };
    (pairs, format)
}

struct Samples {
    end: u64,
    digital: bool,
    stride: u64,
}
impl Samples {
    fn read(&self, s: &Stream, e: &Entry, t: &mut Track) {
        let Self {
            end,
            digital,
            stride,
        } = *self;
        let rate = t.rate;
        let clip = clipped(e, s) && !digital;
        // A length of about 40 ms, so that jumps are quick.
        let step = (rate as u64 / 25).max(1) * stride;
        let mut done = 0;
        for p in &s.pieces {
            let (mut at, stop) = (p.pos, (p.pos + p.size).min(end));
            if digital {
                at += 4
            }
            let mut time = units(e, p.unit);
            if clip {
                time = done as f64 / stride as f64 / rate as f64;
                done += p.size
            }

            self.append(
                t,
                at..stop,
                (time, p.broken),
                if clip { step } else { u64::MAX },
            );
        }
    }
    fn append(
        &self,
        t: &mut Track,
        range: Range<u64>,
        (mut time, mut broken): (f64, bool),
        step: u64,
    ) {
        let (stride, rate) = (self.stride, t.rate);
        let (mut at, stop) = (range.start, range.end);
        while at + stride <= stop {
            let n = (stop - at).min(step) / stride * stride;
            if n > 1 << 26 || t.packets.len() > COUNT {
                break;
            }
            let mut q = Packet::new(at, n as usize, time);
            q.key = true;
            q.broken = std::mem::take(&mut broken);
            q.length = (n / stride) as f32 / rate as f32;
            time += (n / stride) as f64 / rate as f64;
            t.packets.push(q);
            at += n
        }
    }
}
/// Packets of two voices that sound together. Damage may take one of them.
fn mates(a: &Track, b: &Track) -> Option<Vec<(Packet, Packet)>> {
    if (a.rate, a.bits, a.packets.is_empty()) != (b.rate, b.bits, false) {
        return None;
    }
    let mut out = vec![];
    let mut rest = b.packets.iter().peekable();
    let mut broken = false;
    for p in &a.packets {
        while rest.next_if(|q| q.time < p.time - 1e-4).is_some() {
            broken = true
        }
        match rest.next_if(|q| q.time < p.time + 1e-4 && q.size == p.size) {
            Some(q) => {
                let mut p = *p;
                p.broken |= q.broken || broken;
                out.push((p, *q));
                broken = false
            }
            None => broken = true,
        }
    }
    (2 * out.len() > a.packets.len().max(b.packets.len())).then_some(out)
}
/// Join tracks with one voice each to pairs, as recorders write them.
pub(super) fn pair(tracks: Vec<Track>) -> Vec<Track> {
    let single = |t: &Track| t.codec == Codec::Pcm && t.channels == 1 && t.joined.is_none();
    let mut out: Vec<Track> = vec![];
    // The number of the voice that waits for its mate, and its place.
    let mut voices = 0;
    let mut open: Option<usize> = None;
    for t in tracks {
        if !single(&t) {
            out.push(t);
            continue;
        }
        voices += 1;
        let list = open.take().and_then(|i| Some((i, mates(&out[i], &t)?)));
        let Some((i, list)) = list else {
            if voices % 2 == 1 {
                open = Some(out.len())
            }
            out.push(t);
            continue;
        };

        join_voices(&mut out[i], voices, list);
    }
    out
}
fn join_voices(first: &mut Track, voices: usize, list: Vec<(Packet, Packet)>) {
    let mut chunks = Vec::with_capacity(2 * list.len());
    let mut base = 0;
    first.packets.clear();
    for (mut p, q) in list {
        chunks.push((base, p.pos, p.size));
        chunks.push((base + p.size as u64, q.pos, p.size));
        (p.pos, p.size) = (base, 2 * p.size);
        base += p.size as u64;
        first.packets.push(p)
    }
    first.joined = Some(Joined::Chunks(chunks));
    first.pcm = first.pcm.take().map(pcm::Format::split);
    first.channels = 2;
    first.name = format!("Channels {} and {}", voices - 1, voices)
}
