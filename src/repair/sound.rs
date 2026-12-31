// Recognise sound between pictures, or in a file of its own.
use super::{
    boxes,
    guess::plain,
    parts::{self, Kind, Part},
    sample::Sample,
};
use crate::{
    aac, ac3, alac,
    demux::{Codec, Input, Track, frames, number},
    index, mix, mp3, pcm,
};
use std::ops::Range;
#[derive(Clone, Debug, PartialEq)]
pub enum Sound {
    /// Index of the rate and number of channels.
    Aac(usize, usize),
    /// Header of the first packet.
    Mpa(Vec<u8>),
    Dolby(Vec<u8>),
    /// Settings and rate.
    Alac(Vec<u8>),
    /// Rate, channels, bits, and whether the first byte counts most. Then the
    /// longest piece and what divides the length of all.
    Pcm(usize, usize, usize, bool, [u64; 2]),
}
/// Rates of AAC by how common they are. The first of each group stands for
/// others that share its tables.
const GROUPS: [&[usize]; 5] = [&[3, 4], &[6, 7], &[5], &[8, 9, 10], &[0, 1]];
/// Rates that the packets of a part could have as well.
pub fn twins(p: &Part) -> Vec<usize> {
    let mut out = vec![p.track.rate];
    match p.track.codec {
        Codec::Aac => {
            let group = GROUPS
                .iter()
                .find(|g| g.iter().any(|&i| aac::RATES[i] == p.track.rate));
            for &i in group.into_iter().copied().flatten() {
                out.push(aac::RATES[i])
            }
        }
        Codec::Alac | Codec::Pcm => out.extend([48000, 44100, 96000, 32000]),
        _ => (),
    }
    let mut seen = vec![];
    out.retain(|r| {
        !seen.contains(r) && {
            seen.push(*r);
            true
        }
    });
    out
}
/// Settings of Apple's encoder, which others keep.
fn lossless(rate: usize, channels: usize, bits: usize) -> Vec<u8> {
    let mut b = boxes::list([4096]);
    b.extend([0, bits as u8, 40, 10, 14, channels as u8, 0, 255]);
    b.extend(boxes::list([0, 0, rate as u32]));
    b
}
impl Sound {
    pub fn matches(&self, p: &Part) -> bool {
        match (self, &p.kind) {
            (Self::Aac(i, n), Kind::Aac(_, (k, m))) => {
                let group = |i: &usize| GROUPS.iter().position(|g| g.contains(i));
                n == m && (i == k || group(i) == group(k))
            }
            (Self::Mpa(b), Kind::Frames) => {
                p.track.codec == Codec::Mpa && mp3::header(b).is_some_and(|h| h.0 == p.track.rate)
            }
            (Self::Dolby(b), Kind::Frames) => {
                p.track.codec == Codec::Dolby && ac3::header(b).is_some_and(|h| h.0 == p.track.rate)
            }
            (Self::Alac(_), Kind::Alac(_)) => true,
            (Self::Pcm(_, _, bits, big, _), Kind::Pcm(..)) => {
                let f = p.track.pcm.as_ref();
                let own =
                    f.is_some_and(|f| f.stride / p.track.channels.max(1) / f.unit * 8 == *bits);
                own && (*bits == 8 || p.track.tag != if *big { "sowt" } else { "twos" })
            }
            _ => false,
        }
    }
    pub fn part(&self) -> Part {
        let track = |codec, rate, channels| {
            let mut t = Track::new(codec, "");
            t.rate = rate;
            t.channels = channels;
            t
        };
        let framed = |codec: Codec, b: &[u8]| {
            let (rate, _, unit) = frames::sync(&codec, &mut None, b).unwrap_or((48000, 0, 1152));
            let mut t = track(codec, rate, 2);
            t.private = b.to_vec();
            plain(t, Kind::Frames, unit as f64 / rate as f64)
        };
        match self {
            &Self::Aac(i, n) => {
                let mut t = track(Codec::Aac, aac::RATES[i], n);
                t.private = boxes::aac(i, n);
                let step = 1024. / t.rate as f64;
                plain(t, Kind::Aac(Box::default(), (i, n)), step)
            }
            Self::Mpa(b) => framed(Codec::Mpa, b),
            Self::Dolby(b) => framed(Codec::Dolby, b),
            Self::Alac(b) => {
                let rate = number(&b[20..24]) as usize;
                let mut t = track(Codec::Alac, rate, b[9] as usize);
                t.private = b.clone();
                let info = alac::Info::new(b).unwrap();
                plain(t, Kind::Alac(info), 4096. / rate as f64)
            }
            &Self::Pcm(rate, n, bits, big, [longest, grid]) => {
                let mut t = track(Codec::Pcm, rate, n);
                t.pcm = pcm::Format::new(rate, bits, 1, big, mix::wave_order(n));
                t.bits = bits;
                t.tag = if big { "twos" } else { "sowt" }.into();
                let stride = n * bits / 8;
                let grid = (grid as usize).next_multiple_of(stride);
                let mut p = plain(t, Kind::Pcm(stride, 1, grid.max(stride)), 0.);
                p.longest = longest;
                p
            }
        }
    }
}
/// The description of a track made by `part`, whose rate may have changed.
pub fn model(t: &Track) -> Option<Vec<u8>> {
    let mpeg = |kind, private: &[u8]| {
        let extra = boxes::stream(kind, private);
        boxes::sound(b"mp4a", t.rate, t.channels, 16, &extra)
    };
    Some(match t.codec {
        Codec::Aac => {
            let i = aac::RATES.iter().position(|&r| r == t.rate)?;
            mpeg(0x40, &boxes::aac(i, t.channels))
        }
        Codec::Mpa => mpeg(0x6b, &[]),
        Codec::Dolby => boxes::sound(b"ac-3", t.rate, t.channels, 16, &boxes::dolby(&t.private)?),
        Codec::Alac => {
            let b = lossless(t.rate, t.channels, *t.private.get(5)? as usize);
            let extra = boxes::boxed(b"alac", &[&[0; 4], &b]);
            boxes::sound(b"alac", t.rate, t.channels, b[5] as usize, &extra)
        }
        _ => boxes::samples(t.rate, t.channels, t.bits, t.tag == "twos"),
    })
}
/// Pieces of the file that hold no pictures.
fn pieces(
    input: &mut Input,
    codec: Option<&Codec>,
    samples: &[Sample],
    ranges: &[Range<u64>],
) -> Vec<Range<u64>> {
    if codec.is_some() {
        return samples.iter().flat_map(|s| s.between.clone()).collect();
    }
    // Pictures that mark themselves lie in between, or there are none.
    let mut out = vec![];
    for r in ranges.iter().take(4) {
        let mut pos = r.start;
        let mut from = None;
        let end = r.end.min(r.start + (64 << 20));
        let mut seen = false;
        while pos < end && out.len() < 200 {
            let b = input.peek(pos, 16).to_vec();
            let next = if b.starts_with(&[255, 216, 255]) {
                parts::picture(input, pos, r.end)
            } else if b.get(4..8) == Some(b"icpf") {
                Some(pos + number(&b[..4]))
            } else {
                None
            };
            if let Some(next) = next {
                if let Some(from) = from.replace(next)
                    && pos > from
                {
                    out.push(from..pos)
                }
                seen = true;
                pos = next;
                continue;
            }
            let mark = |b: &[u8]| b.starts_with(&[255, 216, 255]) || b.get(4..8) == Some(b"icpf");
            match input.find(pos + 1, end, 16, mark) {
                Some(p) => pos = p,
                None => break,
            }
        }
        if !seen {
            out.push(r.clone())
        }
        if index::active().is_none() {
            break;
        }
    }
    out
}
/// How many bytes of a piece are packets in a row.
fn chain(b: &[u8], mut size: impl FnMut(&[u8]) -> Option<usize>) -> usize {
    let mut at = 0;
    while at < b.len() {
        match size(&b[at..]) {
            Some(n) if n > 0 && at + n <= b.len() => at += n,
            _ => break,
        }
    }
    at
}
/// What kind of sound a file contains.
pub fn listen(
    input: &mut Input,
    codec: Option<&Codec>,
    samples: &[Sample],
    ranges: &[Range<u64>],
) -> Option<Sound> {
    let mut list = pieces(input, codec, samples, ranges);
    let alone = codec.is_none() && list.len() < 5;

    let data = sample_data(input, &mut list, alone);
    if data.is_empty() {
        return None;
    }
    let total: usize = data.iter().map(Vec::len).sum();
    // Boxes may stand in front of the first packet.
    if alone {
        return data.iter().find_map(|b| single(b));
    }
    let whole = |sum: usize| sum * 10 > total * 6;
    for codec in [Codec::Mpa, Codec::Dolby, Codec::Aac] {
        let size = |b: &[u8]| Some(frames::sync(&codec, &mut None, b)?.1);
        if whole(data.iter().map(|b| chain(b, size)).sum()) {
            let head = data.iter().find(|b| size(b).is_some())?;
            let head = head[..head.len().min(16)].to_vec();
            match codec {
                Codec::Mpa => return Some(Sound::Mpa(head)),
                Codec::Dolby => return Some(Sound::Dolby(head)),
                _ => return None,
            }
        }
    }
    let tries: Vec<Sound> = candidates();
    let found = index::race(
        tries.len(),
        index::threads().min(4),
        || (),
        |_, i| {
            let sum: usize = data.iter().map(|b| explained(&tries[i], b)).sum();
            if whole(sum) { Ok(()) } else { Err(()) }
        },
    );
    if let Ok((i, ())) = found {
        return Some(tries[i].clone());
    }
    index::active()?;

    if let Some(sound) = later_candidate(&data, &tries) {
        return Some(sound);
    }
    index::active()?;
    let mut found = samples_of(&data)?;
    if let Sound::Pcm(.., shape) = &mut found {
        let sizes: Vec<u64> = list.iter().map(|r| r.end - r.start).collect();
        *shape = grid(&sizes)
    }
    Some(found)
}

fn sample_data(input: &mut Input, list: &mut Vec<Range<u64>>, alone: bool) -> Vec<Vec<u8>> {
    let mut data: Vec<Vec<u8>> = vec![];
    // Pictures that were missed make some pieces longer.
    if list.len() > 8 {
        let mut sizes: Vec<u64> = list.iter().map(|r| r.end - r.start).collect();
        sizes.sort();
        let limit = sizes[sizes.len() / 2] * 3;
        list.retain(|r| r.end - r.start <= limit)
    }
    // The middle of a stretch is safer than its edges.
    let skip = if list.len() > 80 { list.len() / 4 } else { 0 };
    for r in list.iter().skip(skip) {
        if data.len() == 48 {
            break;
        }
        let limit = if alone { 1 << 20 } else { 1 << 18 };
        let n = (r.end - r.start).min(limit) as usize;
        let mut from = 0;
        while alone && from + (1 << 20) < r.end - r.start {
            let b = input.peek(r.start + from, 1 << 16);
            if b.iter().any(|&v| v != 0) {
                break;
            }
            from += 1 << 16
        }
        let b = input.peek(r.start + from, n).to_vec();
        if b.iter().any(|&v| v != 0) {
            data.push(b)
        }
    }

    data
}
fn later_candidate(data: &[Vec<u8>], tries: &[Sound]) -> Option<Sound> {
    // Data of other tracks may lie in front of the sound.
    let found = index::race(
        tries.len(),
        index::threads().min(4),
        || (),
        |_, i| {
            let later = |b: &Vec<u8>| -> usize {
                let rest = (1..b.len().min(1 << 12)).map(|at| &b[at..]);
                let whole = |b: &[u8]| explained(&tries[i], &b[..b.len().min(2048)]) > 1024;
                let mut rest = rest.filter(|b| b.len() > 2048 && whole(b)).take(4);
                rest.find(|b| explained(&tries[i], b) == b.len())
                    .map_or(0, <[u8]>::len)
            };
            let list: Vec<usize> = data.iter().take(4).map(later).filter(|n| *n > 0).collect();
            let all: usize = data.iter().take(4).map(Vec::len).sum();
            let sum: usize = list.iter().sum();
            if list.len() > 1 && sum * 5 > all * 2 {
                Ok(())
            } else {
                Err(())
            }
        },
    );
    if let Ok((i, ())) = found {
        return Some(tries[i].clone());
    }

    None
}
/// The longest of these sizes and what divides them, of which some are wrong.
fn grid(sizes: &[u64]) -> [u64; 2] {
    let count = |g: u64| sizes.iter().filter(|&&n| n % g == 0).count();
    let pairs = sizes.windows(2).map(|w| parts::divisor(w[0], w[1]));
    let mut list: Vec<u64> = pairs.filter(|&g| g > 16).collect();
    list.sort_unstable();
    list.dedup();
    // A smaller divisor must explain clearly more of them.
    let (mut g, mut most) = (0, 0);
    for v in list.into_iter().rev() {
        let n = count(v);
        // Damage adds other sizes, which hardly share a large divisor.
        if n * 10 >= sizes.len() * if v < 512 { 9 } else { 4 } && n > most + sizes.len() / 30 {
            (g, most) = (v, n)
        }
    }
    if g == 0 {
        return [0; 2];
    }
    let whole = sizes.iter().filter(|&&n| n % g == 0);
    [whole.copied().max().unwrap_or(0), g]
}
fn candidates() -> Vec<Sound> {
    let mut out = vec![];
    for n in [2, 1, 6] {
        for g in GROUPS {
            out.push(Sound::Aac(g[0], n))
        }
    }
    for (n, bits) in [(2, 16), (2, 24), (1, 16), (1, 24)] {
        out.push(Sound::Alac(lossless(48000, n, bits)))
    }
    out
}
fn explained(s: &Sound, b: &[u8]) -> usize {
    match s {
        &Sound::Aac(i, n) => {
            let mut d = aac::Decoder::default();
            let size = |b: &[u8]| d.extent(b, (i, n)).filter(|_| d.channels == n);
            chain(b, size)
        }
        Sound::Alac(c) => {
            let Some(info) = alac::Info::new(c) else {
                return 0;
            };
            chain(b, |b| info.extent(b))
        }
        _ => 0,
    }
}
/// The kind of sound in data that contains nothing else.
fn single(b: &[u8]) -> Option<Sound> {
    let tries = candidates();
    let starts = b.len().min(1 << 14);
    for from in 0..starts {
        if from % 256 == 0 {
            index::active()?
        }
        for codec in [Codec::Mpa, Codec::Dolby] {
            let size = |b: &[u8]| Some(frames::sync(&codec, &mut None, b)?.1);
            if size(&b[from..]).is_some() && chain(&b[from..], size) > 4096 {
                let head = b[from..].iter().take(16).copied().collect();
                return Some(match codec {
                    Codec::Mpa => Sound::Mpa(head),
                    _ => Sound::Dolby(head),
                });
            }
        }
        for t in &tries {
            let piece = &b[from..b.len().min(from + (1 << 16))];
            if explained(t, piece) > piece.len() / 2 + 512 {
                return Some(t.clone());
            }
        }
    }
    None
}
/// Plain samples. The bytes that count most vary least.
fn samples_of(data: &[Vec<u8>]) -> Option<Sound> {
    let total: usize = data.iter().map(Vec::len).sum();
    // Whole runs hold whole samples.
    let runs = &data[..data.len().max(2) - 1];
    if total < 4096 {
        return None;
    }
    let mut best = (0.2, 0, false);
    for bits in [16, 24] {
        let n = bits / 8;
        for big in [false, true] {
            let top = if big { 0 } else { n - 1 };
            let (mut sum, mut count) = (0u64, 0u64);
            for b in runs {
                for s in b.chunks_exact(n) {
                    sum += (s[top] as i8).unsigned_abs() as u64;
                    count += 1
                }
            }
            let size = sum as f64 / count.max(1) as f64 / 128.;
            // A real sound never uses its range evenly.
            if size < best.0 * 0.8 {
                best = (size, bits, big)
            }
        }
    }
    let (_, bits, big) = best;
    if bits == 0 {
        return None;
    }
    // Differences to the next sample at even and odd places, and to the one
    // after it.
    let mut off = [0u64; 3];
    let n = bits / 8;
    for b in runs {
        let value = |s: &[u8]| {
            let (a, b) = if big {
                (s[0], s[1])
            } else {
                (s[n - 1], s[n - 2])
            };
            i16::from_be_bytes([a, b]) as i64
        };
        let list: Vec<i64> = b.chunks_exact(n).map(value).collect();
        for (i, w) in list.windows(3).enumerate() {
            off[i % 2] += w[0].abs_diff(w[1]);
            off[2] += w[0].abs_diff(w[2])
        }
    }
    let [even, odd, next] = off.map(|v| v as f64);
    // In one channel all neighbours are alike, in two every second one is.
    let same = even < odd * 1.1 && odd < even * 1.1;
    let half = runs.iter().filter(|b| b.len() % (2 * n) != 0).count();
    let mono = half * 4 > runs.len() || same && even + odd < next * 0.9;
    Some(Sound::Pcm(
        48000,
        if mono { 1 } else { 2 },
        bits,
        big,
        [0; 2],
    ))
}
#[test]
fn some_wrong_sizes_do_not_hide_the_grid() {
    let mut sizes = vec![
        12288, 6144, 12288, 6144, 12288, 12288, 6144, 12288, 6144, 12288,
    ];
    assert_eq!(grid(&sizes), [12288, 6144]);
    sizes[4] = 77_777;
    assert_eq!(grid(&sizes), [12288, 6144]);
    assert_eq!(grid(&[100, 333, 1000]), [0; 2]);
}
