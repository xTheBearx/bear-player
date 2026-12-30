// The packets of media data without an index, recognised by their own
// structure, and the stretches of a file in which all of them are present.
use super::sample::{Role, owner, role, trailer};
use crate::{
    aac, alac,
    demux::{Codec, Input, Packet, Track, frames, number, raw},
    index,
};
use std::ops::Range;
/// How the packets of a track are recognised.
pub enum Kind {
    /// Pictures of units with their length in front.
    Units(Box<frames::Framer>, Vec<(u64, u64, u32)>, u64),
    Aac(Box<aac::Decoder>, (usize, usize)),
    Alac(alac::Info),
    /// Sound with a header at every frame.
    Frames,
    /// Samples without structure, up to the next picture.
    /// Bytes and samples of a frame, and what the length of a run divides by.
    Pcm(usize, usize, usize),
    ProRes,
    Jpeg,
    /// Telemetry of action cameras.
    Telemetry,
    /// Packets that all have one size.
    Fixed(usize),
}
pub struct Part {
    pub kind: Kind,
    pub track: Track,
    /// Description of the track in the healthy file, or one made for it.
    pub model: Vec<u8>,
    /// Usual length of a packet in seconds, and whether it varies.
    pub step: f64,
    pub uneven: bool,
    /// Longest run of plain samples between pictures, in bytes.
    pub longest: u64,
    /// Bytes of trailing PCM in the reference, including delayed audio.
    pub pcm_tail: u64,
    /// Whether the length of a packet is only assumed.
    pub open: bool,
    /// Numbers of the picture parameter sets, for units.
    pub ids: Vec<u32>,
}
pub fn divisor(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { divisor(b, a % b) }
}
/// Bytes looked at to recognise a packet.
const HEAD: usize = 1 << 14;
fn pcm_runs(packets: &[Packet]) -> Vec<(u64, u64)> {
    let mut runs = vec![];
    for p in packets {
        let size = p.size as u64;
        match runs.last_mut() {
            Some((end, n)) if *end == p.pos => {
                *end += size;
                *n += size;
            }
            _ => runs.push((p.pos + size, size)),
        }
    }
    runs
}

pub fn part(t: Track, model: &[u8]) -> Option<Part> {
    let sizes = || t.packets.iter().map(|p| p.size as usize);
    let mut longest = 0;
    let mut pcm_tail = 0;
    let mut ids = vec![];
    let kind = match t.codec {
        Codec::Avc | Codec::Hevc => {
            ids = names(&t);
            if frames::nal_size(&t) != 4 {
                return None;
            }
            let mut f = frames::Framer::new(&t.codec)?;
            let base = f.prime(raw::sets(&t.codec, &t.private))?;
            Kind::Units(Box::new(f), vec![], base)
        }
        Codec::Aac => Kind::Aac(Box::default(), aac::config(&t.private)?),
        Codec::Alac => Kind::Alac(alac::Info::new(&t.private)?),
        Codec::Mpa | Codec::Dolby | Codec::Dts => Kind::Frames,
        Codec::Pcm => {
            let f = t.pcm.as_ref()?;
            let mut runs = pcm_runs(&t.packets);
            // The final run can be partial or carry several frames of
            // delayed audio. It does not tell us the interleaving grid.
            pcm_tail = runs.pop().map_or(0, |r| r.1);
            longest = runs.iter().map(|r| r.1).max().unwrap_or(0);
            let grid = runs.iter().fold(0, |a, r| divisor(a, r.1)) as usize;
            Kind::Pcm(f.stride, f.unit, grid.max(f.stride))
        }
        Codec::Jpeg => Kind::Jpeg,
        _ if t.tag.starts_with("ap4") || t.tag.starts_with("apc") => Kind::ProRes,
        _ if t.tag == "gpmd" => Kind::Telemetry,
        _ => {
            let n = sizes().next().filter(|&n| (1..=1 << 16).contains(&n))?;
            sizes().all(|v| v == n).then_some(Kind::Fixed(n))?
        }
    };
    let mut steps: Vec<f32> = t.packets.iter().map(|p| p.length).collect();
    steps.sort_by(f32::total_cmp);
    let step = *steps.get(steps.len() / 2)? as f64;
    let same = |v: &&f32| (**v as f64 - step).abs() < step * 0.02;
    let uneven = steps.iter().filter(same).count() * 10 < steps.len() * 9;
    let mut track = t;
    track.packets.clear();
    track.changes.clear();
    Some(Part {
        kind,
        track,
        model: model.to_vec(),
        step,
        uneven,
        longest,
        pcm_tail,
        open: false,
        ids,
    })
}
/// Numbers of the picture parameter sets in the description of a track.
pub fn names(t: &Track) -> Vec<u32> {
    let sets = raw::sets(&t.codec, &t.private);
    let kind = |s: &[u8]| match t.codec {
        Codec::Avc => s[0] & 31 == 8,
        _ => s[0] >> 1 == 34,
    };
    let sets = sets.iter().filter(|s| kind(s));
    sets.filter_map(|s| owner(&t.codec, s)).collect()
}
impl Part {
    fn pcm_limit(&self, marked: bool, stride: usize, last: bool) -> u64 {
        let tail = if last { self.pcm_tail } else { 0 };
        match (marked, self.longest) {
            (false, _) => u64::MAX,
            (true, 0) => (self.track.rate * stride * 5 / 4) as u64,
            (true, n) => n.saturating_mul(2).max(tail),
        }
    }
    /// Forget the packets found so far.
    fn clear(&mut self) -> Option<()> {
        self.track.packets.clear();
        if let Kind::Units(framer, list, base) = &mut self.kind {
            let mut f = frames::Framer::new(&self.track.codec)?;
            *base = f.prime(raw::sets(&self.track.codec, &self.track.private))?;
            **framer = f;
            list.clear()
        }
        Some(())
    }
    /// Bytes of the packet at `b`, which may show only its beginning.
    pub fn measure(&mut self, b: &[u8]) -> Option<u64> {
        let n = match &mut self.kind {
            Kind::Units(..) => {
                if !frames::plausible(&self.track.codec, b) {
                    return None;
                }
                // Sound that looks like a slice mostly names another set.
                let unit = &b[4..b.len().min(28)];
                if let Some(id) = owner(&self.track.codec, unit)
                    && !self.ids.contains(&id)
                {
                    if role(&self.track.codec, unit) != Role::Set {
                        return None;
                    }
                    self.ids.push(id)
                }
                4 + number(&b[..4])
            }
            Kind::Aac(d, config) => d.extent(b, *config)? as u64,
            Kind::Alac(d) => d.extent(b)? as u64,
            Kind::Frames => {
                let (rate, n, _) = frames::sync(&self.track.codec, &mut None, b)?;
                if rate != self.track.rate {
                    return None;
                }
                // Extensions follow the core.
                match self.track.codec {
                    Codec::Dts => crate::dts::whole(b)? as u64,
                    _ => n as u64,
                }
            }
            Kind::ProRes => {
                if b.get(4..8)? != b"icpf" {
                    return None;
                }
                number(&b[..4])
            }
            Kind::Telemetry => {
                if !b.starts_with(b"DEVC") {
                    return None;
                }
                8 + (b[5] as u64 * number(b.get(6..8)?)).next_multiple_of(4)
            }
            Kind::Fixed(n) => *n as u64,
            // These end where something else begins.
            Kind::Pcm(..) | Kind::Jpeg => return None,
        };
        (n > 0).then_some(n)
    }
    /// Whether nothing else is likely to look like the start of a packet.
    pub fn distinct(&self) -> bool {
        !matches!(self.kind, Kind::Fixed(_) | Kind::Pcm(..))
    }
    /// A picture can survive even when its following audio is lost.
    /// Keep a short HEVC suffix only if adjacent to a recovered unit.
    fn picture(&self, pos: u64, head: &[u8]) -> bool {
        let Kind::Units(_, chunks, _) = &self.kind else {
            return false;
        };
        let codec = &self.track.codec;
        if frames::slice(codec, head) {
            return true;
        }
        let Some(&(_, start, size)) = chunks.last() else {
            return false;
        };
        start + size as u64 == pos && trailer(codec, head)
    }
    pub fn add(&mut self, pos: u64, n: u64, head: &[u8]) -> Option<()> {
        if let Kind::Units(framer, chunks, base) = &mut self.kind {
            let size = (n - 4) as usize;
            framer.unit(&head[4..head.len().min(4 + size)], n - 4)?;
            chunks.push((*base, pos, n as u32));
            *base += n;
            return Some(());
        }
        let mut p = Packet::new(pos, n as usize, 0.);
        p.key = true;
        self.track.packets.push(p);
        Some(())
    }
    pub fn finish(&mut self) -> Option<()> {
        let kind = std::mem::replace(&mut self.kind, Kind::Jpeg);
        if let Kind::Units(framer, chunks, _) = kind {
            self.track.fps = 1. / self.step;
            framer.finish(&mut self.track, 25.)?;
            for p in self.track.packets.iter_mut().filter(|p| !p.hidden) {
                p.length = self.step as f32
            }
            self.track.join(chunks);
        } else {
            let mut time = 0.;
            for p in &mut self.track.packets {
                p.time = time;
                let length = match kind {
                    Kind::Pcm(stride, unit, _) => {
                        (p.size as usize / stride * unit) as f64 / self.track.rate as f64
                    }
                    _ => self.step,
                };
                time += length;
                p.length = length as f32
            }
            self.kind = kind
        }
        (!self.track.packets.is_empty()).then_some(())
    }
    pub fn seconds(&self) -> f64 {
        let ends = self.track.packets.iter();
        ends.map(|p| p.time + p.length as f64).fold(0., f64::max)
    }
}
/// A run of units that other data does not contain by chance.
pub fn certain(codec: &Codec, b: &[u8]) -> bool {
    frames::plausible(codec, b)
        && (b
            .get(4 + number(&b[..4]) as usize..)
            .is_some_and(|next| frames::plausible(codec, next))
            || frames::slice(codec, b))
}
/// The end of a JPEG picture, whose coded data never contains a marker.
pub fn picture(input: &mut Input, start: u64, end: u64) -> Option<u64> {
    let mut pos = start + 2;
    loop {
        let b = input.get(pos, 4)?;
        if b[0] != 255 {
            return None;
        }
        let (mark, n) = (b[1], number(&b[2..4]));
        match mark {
            0xd9 => return Some(pos + 2),
            0xda => {
                let test = |b: &[u8]| {
                    b.len() > 1 && b[0] == 255 && b[1] != 0 && b[1] != 255 && b[1] >> 3 != 26
                };
                pos = input.find(pos + 2 + n, end, 2, test)?
            }
            0xc0..=0xfe => pos += 2 + n,
            _ => return None,
        }
    }
}
/// Boxes that cameras put between the media data for alignment, and those
/// around the fragments of a movie.
fn filler(head: &[u8]) -> Option<u64> {
    let n = number(head.get(..4)?);
    head.get(..8)?;
    let known = [
        b"free", b"skip", b"wide", b"mdat", b"uuid", b"moof", b"sidx", b"styp", b"emsg", b"prft",
    ];
    let known = known.iter().any(|k| head[4..8] == **k);
    match n {
        _ if !known => None,
        // The length of the media data is unknown or follows.
        _ if &head[4..8] == b"mdat" => Some(if n == 1 { 16 } else { 8 }),
        8.. => Some(n),
        _ => None,
    }
}
/// What the media data turned out to be.
#[derive(Default)]
pub struct Found {
    /// Stretches in which nothing is missing.
    pub runs: Vec<Range<u64>>,
    /// Bytes that belong to no packet.
    pub lost: u64,
    /// Where rows of units begin, in order.
    pub known: Vec<u64>,
    /// Places where something was passed over that may be no damage, and
    /// whether pieces like it are common.
    pub doubts: Vec<(u64, bool)>,
    /// Lengths of short unexplained pieces, as tracks of unknown kind leave.
    pub odd: Vec<u64>,
    /// The shortest of them that ended a run.
    split: Option<u64>,
    /// Searches for sound behind unknown data that found none.
    misses: usize,
}
impl Found {
    /// Whether pieces of about this length are common.
    fn regular(&self, n: u64) -> bool {
        let alike = self.odd.iter().rev().take(64);
        alike.filter(|&&v| v < 4 * n && n < 4 * v).count() > 3
    }
    /// Whether an unexplained piece at `pos` means that packets are missing.
    fn gap(&mut self, pos: u64, n: u64, blank: bool) -> bool {
        let regular = self.regular(n);
        self.odd.push(n);
        // Damage destroys whole sectors.
        let gap = n >= 2048 && (blank || !regular);
        if !gap {
            self.doubts.push((pos, regular))
        } else if !blank {
            self.split = Some(self.split.unwrap_or(n).min(n))
        }
        gap
    }
}
/// Assign the media data in the ranges to tracks.
pub fn collect(
    input: &mut Input,
    parts: &mut [Part],
    ranges: &[Range<u64>],
    known: Vec<u64>,
) -> Option<Found> {
    let mut found = Found {
        known,
        ..Default::default()
    };
    for r in ranges {
        scan(input, parts, r.clone(), &mut found)?
    }
    if !found.split.is_some_and(|n| found.regular(n)) {
        return Some(found);
    }
    // Data of another track was taken for damage before there was enough of it.
    for p in parts.iter_mut() {
        p.clear()?
    }
    let mut again = Found {
        known: found.known,
        odd: found.odd,
        ..Default::default()
    };
    for r in ranges {
        scan(input, parts, r.clone(), &mut again)?
    }
    Some(again)
}
fn scan(input: &mut Input, parts: &mut [Part], range: Range<u64>, found: &mut Found) -> Option<()> {
    let Range { start, end } = range;
    let mut pos = start;
    let units = parts.iter().position(|p| matches!(p.kind, Kind::Units(..)));
    let codec = units.map(|i| parts[i].track.codec.clone());
    let marked = parts.iter().any(|p| !p.track.codec.audio());
    let mut count = 0u64;
    let mut begin = start;
    // Packets since the last gap.
    let mut row = 0;
    if let Some(Kind::Units(framer, ..)) = units.map(|i| &mut parts[i].kind) {
        framer.mark(f64::NAN, true)
    }
    'data: while pos < end {
        count += 1;
        if count % 1024 == 0 {
            index::active()?
        }
        let head = input.peek(pos, HEAD).to_vec();
        if let Some(n) = filler(&head) {
            pos += n;
            continue;
        }
        let mut choice = None;
        for i in 0..parts.len() {
            if matches!(parts[i].kind, Kind::Jpeg) && head.starts_with(&[255, 216, 255]) {
                if let Some(e) = picture(input, pos, end) {
                    choice = Some((i, e - pos));
                    break;
                }
                continue;
            }
            let Some(n) = parts[i].measure(&head).filter(|n| pos + n <= end) else {
                continue;
            };
            // What follows must make sense as well.
            let next = match head.get(n as usize..) {
                Some(b) if b.len() > HEAD / 2 => b.to_vec(),
                _ => input.peek(pos + n, HEAD).to_vec(),
            };
            let marked = matches!(parts[i].kind, Kind::ProRes | Kind::Telemetry);
            let known = marked
                || next.len() < 8
                || next[..8] == [0; 8]
                || filler(&next).is_some()
                || parts
                    .iter_mut()
                    .any(|p| p.distinct() && p.measure(&next).is_some())
                || next.starts_with(&[255, 216, 255]);
            // Random data that looks like a large unit contains others.
            let mut inside = 0;
            if Some(i) == units {
                let place = |v: u64| found.known.partition_point(|&k| k <= v);
                let first = place(pos);
                inside = place(pos + n - 1) - first;
                if inside > 0 && follows(input, parts, found.known[first], end) {
                    continue;
                }
            }
            if known {
                choice = Some((i, n));
                break;
            }
            let video = Some(i) == units && parts[i].picture(pos, &head);
            if video && choice.is_none() && inside < 3 {
                choice = Some((i, n))
            }
        }
        if let Some((i, n)) = choice {
            parts[i].add(pos, n, &head)?;
            pos += n;
            row += 1;
            continue;
        }
        // The rest up to the next picture may be plain samples.
        let blank = head.iter().all(|&v| v == 0);
        let grid = parts.iter().find_map(|p| match p.kind {
            Kind::Pcm(_, _, grid) => Some(grid as u64),
            _ => None,
        });
        let next = match (&codec, grid) {
            (Some(c), Some(grid)) if !blank => {
                let mut at = pos + grid;
                loop {
                    if at >= end || at - pos > 1 << 22 {
                        break None;
                    }
                    if at % 4096 < grid {
                        index::active()?
                    }
                    let b = input.peek(at, HEAD);
                    if certain(c, b) {
                        break Some(at);
                    }
                    at += grid
                }
                .or_else(|| input.find(pos + 1, end, HEAD, |b| certain(c, b)))
            }
            (Some(c), _) => input.find(pos + 1, end, HEAD, |b| certain(c, b)),
            (None, _) if marked => {
                let prores = parts.iter().any(|p| matches!(p.kind, Kind::ProRes));
                input.find(pos + 1, end, 16, |b| {
                    if prores {
                        b.get(4..8) == Some(b"icpf")
                    } else {
                        b.starts_with(&[255, 216, 255])
                    }
                })
            }
            _ if grid.is_some() => input.find(pos, end, 64, |b| b.starts_with(&[0; 64])),
            _ => sound(input, parts, pos + 1, end),
        };
        index::active()?;
        let mut next = next.unwrap_or(end);
        // Data of a track that is not known may lie in front of the sound.
        let steady = std::mem::take(&mut row) > 2;
        let heard = parts.iter().any(|p| p.distinct() && p.track.codec.audio());
        if codec.is_some() && steady && !blank && heard && found.misses < 6 {
            // Few searches in vain are enough.
            let limit = next.min(pos + (1 << 14));
            match sound(input, parts, pos + 1, limit) {
                Some(at) => {
                    next = at;
                    found.misses = 0
                }
                None => found.misses += 1,
            }
        }
        for p in parts.iter_mut() {
            if let Kind::Pcm(stride, _, grid) = p.kind
                && !blank
            {
                // More than that is damaged data.
                let limit = p.pcm_limit(marked, stride, next == end);
                let stop = if next == end { limit } else { u64::MAX };
                if next - pos > limit && next < end {
                    break;
                }
                if grid > stride && (next - pos) % grid as u64 != 0 {
                    found.doubts.push((pos, false))
                }
                // Padding would follow whole samples.
                let last = next.min(pos.saturating_add(stop));
                let mut at = pos;
                while last - at >= stride as u64 {
                    let n = ((last - at) / stride as u64).min((1 << 16) / stride as u64);
                    p.add(at, n * stride as u64, &head)?;
                    at += n * stride as u64
                }
                pos = next;
                continue 'data;
            }
        }
        found.lost += next - pos;
        if found.gap(pos, next - pos, blank) {
            if pos > begin {
                found.runs.push(begin..pos)
            }
            begin = next;
            if let Some(Kind::Units(framer, ..)) = units.map(|i| &mut parts[i].kind) {
                framer.mark(f64::NAN, true)
            }
        }
        pos = next
    }
    if end > begin {
        found.runs.push(begin..end)
    }
    Some(())
}
/// Whether several packets follow each other from `pos` on.
fn follows(input: &mut Input, parts: &mut [Part], mut pos: u64, end: u64) -> bool {
    (0..6).all(|_| {
        let b = input.peek(pos, HEAD).to_vec();
        let mut list = parts.iter_mut().filter(|p| p.distinct());
        let n = list.find_map(|p| p.measure(&b));
        pos += n.unwrap_or(0);
        n.is_some() && pos <= end
    })
}
/// The next place where several sound packets follow each other.
fn sound(input: &mut Input, parts: &mut [Part], mut pos: u64, end: u64) -> Option<u64> {
    let mut tried = 0u32;
    while pos < end {
        index::active()?;
        let b = input.peek(pos, HEAD).to_vec();
        for i in 0..b.len().min(2048) {
            for p in parts.iter_mut().filter(|p| p.distinct()) {
                let mut at = i;
                let chain = (0..3).all(|_| {
                    let n = b.get(at..).and_then(|b| p.measure(b));
                    at += n.unwrap_or(0) as usize;
                    n.is_some()
                });
                if chain {
                    return Some(pos + i as u64);
                }
            }
        }
        // Long damage is searched in larger steps.
        tried += 1;
        pos += 2048 << (tried / 64).min(5)
    }
    None
}
