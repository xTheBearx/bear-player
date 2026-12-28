// Give a movie file whose index was never written a new one. The packets are
// found by their own structure. A healthy file from the same camera or program
// supplies what the media data does not tell: codecs, their parameters and the
// length of a sample. The damaged file is only read.
use crate::{
    Media, aac, alac, be,
    codec::Picture,
    containers::{atom, atoms},
    demux::{Codec, Input, Packet, Track, frames, mp4, number, raw},
    index,
};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};
/// How the packets of a track are recognised.
enum Kind {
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
struct Part {
    kind: Kind,
    track: Track,
    /// Description of the track in the healthy file.
    model: Vec<u8>,
    /// Usual length of a packet in seconds, and whether it varies.
    step: f64,
    uneven: bool,
}
fn divisor(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { divisor(b, a % b) }
}
/// Bytes looked at to recognise a packet.
const HEAD: usize = 1 << 14;
fn part(t: Track, model: &[u8]) -> Option<Part> {
    let sizes = || t.packets.iter().map(|p| p.size as usize);
    let kind = match t.codec {
        Codec::Avc | Codec::Hevc => {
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
            // The last run is cut short.
            let mut runs: Vec<(u64, u64)> = vec![];
            for p in &t.packets {
                match runs.last_mut() {
                    Some((end, n)) if *end == p.pos => {
                        *end += p.size as u64;
                        *n += p.size as u64
                    }
                    _ => runs.push((p.pos + p.size as u64, p.size as u64)),
                }
            }
            runs.pop();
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
    })
}
impl Part {
    /// Bytes of the packet at `b`, which may show only its beginning.
    fn measure(&mut self, b: &[u8]) -> Option<u64> {
        let n = match &mut self.kind {
            Kind::Units(..) => {
                if !frames::plausible(&self.track.codec, b) {
                    return None;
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
    fn distinct(&self) -> bool {
        !matches!(self.kind, Kind::Fixed(_) | Kind::Pcm(..))
    }
    fn add(&mut self, pos: u64, n: u64, head: &[u8]) -> Option<()> {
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
    fn finish(&mut self) -> Option<()> {
        let kind = std::mem::replace(&mut self.kind, Kind::Jpeg);
        if let Kind::Units(framer, chunks, _) = kind {
            self.track.fps = 1. / self.step;
            framer.finish(&mut self.track, 25.)?;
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
        }
        (!self.track.packets.is_empty()).then_some(())
    }
    fn seconds(&self) -> f64 {
        let ends = self.track.packets.iter();
        ends.map(|p| p.time + p.length as f64).fold(0., f64::max)
    }
}
/// A run of units that other data does not contain by chance.
fn certain(codec: &Codec, b: &[u8]) -> bool {
    frames::plausible(codec, b)
        && (b
            .get(4 + number(&b[..4]) as usize..)
            .is_some_and(|next| frames::plausible(codec, next))
            || frames::slice(codec, b))
}
/// The end of a JPEG picture, whose coded data never contains a marker.
fn picture(input: &mut Input, start: u64, end: u64) -> Option<u64> {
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
/// Assign the media data to tracks. Returns how much remained unexplained.
fn collect(input: &mut Input, parts: &mut [Part], mut pos: u64, end: u64) -> Option<u64> {
    let mut skipped = 0;
    let units = parts.iter().position(|p| matches!(p.kind, Kind::Units(..)));
    let codec = units.map(|i| parts[i].track.codec.clone());
    let mut count = 0u64;
    'data: while pos < end {
        count += 1;
        if count % 1024 == 0 {
            index::active()?
        }
        let head = input.peek(pos, HEAD).to_vec();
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
                || parts
                    .iter_mut()
                    .any(|p| p.distinct() && p.measure(&next).is_some())
                || next.starts_with(&[255, 216, 255]);
            if known {
                choice = Some((i, n));
                break;
            }
            if Some(i) == units && frames::slice(&parts[i].track.codec, &head) && choice.is_none() {
                choice = Some((i, n))
            }
        }
        if let Some((i, n)) = choice {
            parts[i].add(pos, n, &head)?;
            pos += n;
            continue;
        }
        // The rest up to the next picture may be plain samples.
        let grid = parts.iter().find_map(|p| match p.kind {
            Kind::Pcm(_, _, grid) => Some(grid as u64),
            _ => None,
        });
        let next = match (&codec, grid) {
            (Some(c), Some(grid)) if head.iter().any(|&v| v != 0) => {
                let mut at = pos + grid;
                loop {
                    if at >= end || at - pos > 1 << 26 {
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
            }
            (Some(c), _) => input.find(pos + 1, end, HEAD, |b| certain(c, b)),
            (None, _) => {
                let prores = parts.iter().any(|p| matches!(p.kind, Kind::ProRes));
                input.find(pos + 1, end, 16, |b| {
                    if prores {
                        b.get(4..8) == Some(b"icpf")
                    } else {
                        b.starts_with(&[255, 216, 255])
                    }
                })
            }
        };
        index::active()?;
        let next = next.unwrap_or(end);
        for p in parts.iter_mut() {
            if let Kind::Pcm(stride, ..) = p.kind
                && head.iter().any(|&v| v != 0)
            {
                // Padding would follow whole samples.
                let mut at = pos;
                while next - at >= stride as u64 {
                    let n = ((next - at) / stride as u64).min((1 << 16) / stride as u64);
                    p.add(at, n * stride as u64, &head)?;
                    at += n * stride as u64
                }
                pos = next;
                continue 'data;
            }
        }
        skipped += next - pos;
        pos = next
    }
    Some(skipped)
}
fn boxed(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let body: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = ((8 + body) as u32).to_be_bytes().to_vec();
    out.extend(kind);
    for p in parts {
        out.extend(*p)
    }
    out
}
fn list(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_be_bytes).collect()
}
/// Equal neighbours as counts and values.
fn runs(values: impl Iterator<Item = i64>) -> Vec<u8> {
    let mut runs: Vec<(u32, i64)> = vec![];
    for v in values {
        match runs.last_mut() {
            Some((n, last)) if *last == v => *n += 1,
            _ => runs.push((1, v)),
        }
    }
    let pairs = runs.iter().flat_map(|&(n, v)| [n, v as u32]);
    [list([0, runs.len() as u32]), list(pairs)].concat()
}
/// Replace the length in a header box, of either version. Dates belong to the
/// healthy file and are removed.
fn header(b: &[u8], field: usize, ticks: u64) -> Option<Vec<u8>> {
    let mut b = b.to_vec();
    let wide = *b.first()? == 1;
    // Behind the flags, two dates, and the numbers in between.
    let (dates, width) = if wide { (16, 8) } else { (8, 4) };
    b.get_mut(4..4 + dates)?.fill(0);
    let at = 4 + dates + field;
    let value = if wide {
        ticks
    } else {
        ticks.min(u32::MAX as u64 - 1)
    };
    b.get_mut(at..at + width)?
        .copy_from_slice(&value.to_be_bytes()[8 - width..]);
    Some(b)
}
/// The track description with new tables. `places` has the packets in decoding
/// order with their new positions.
fn describe(part: &Part, places: &[(u64, u32)], movie: u64) -> Option<Vec<u8>> {
    let model = &part.model;
    let media = atom(model, b"mdia")?;
    let info = atom(media, b"minf")?;
    let head = atom(media, b"mdhd")?;
    let scale = be(head, if *head.first()? == 1 { 20 } else { 12 })? as f64;
    let packets = &part.track.packets;
    let ticks = |t: f64| (t * scale).round() as i64;
    let pcm = match part.kind {
        Kind::Pcm(stride, unit, _) => Some((stride, unit)),
        _ => part.track.pcm.as_ref().map(|f| (f.stride, f.unit)),
    };
    // Decoding times are the display times in ascending order.
    let mut decode: Vec<i64> = packets.iter().map(|p| ticks(p.time)).collect();
    decode.sort();
    let end = ticks(part.seconds()).max(decode.last()? + 1);
    let shift: Vec<i64> = packets
        .iter()
        .zip(&decode)
        .map(|(p, d)| ticks(p.time) - d)
        .collect();
    let early = -shift.iter().min()?;
    let count = packets.len() as u32;
    let mut tables = boxed(b"stsd", &[atom(atom(info, b"stbl")?, b"stsd")?]);
    if let Some((stride, unit)) = pcm {
        // Every sample frame counts as one packet.
        let frames = |n: u32| n / stride as u32 * unit as u32;
        let total: u32 = places.iter().map(|p| frames(p.1)).sum();
        let step = scale as i64 / part.track.rate.max(1) as i64;
        tables.extend(boxed(b"stts", &[&list([0, 1, total, step.max(1) as u32])]));
        let old = atom(atom(info, b"stbl")?, b"stsz")?;
        let size = be(old, 4).filter(|&n| n > 0).unwrap_or(stride / unit);
        tables.extend(boxed(b"stsz", &[&list([0, size as u32, total])]));
        let chunks: Vec<u32> = places
            .iter()
            .enumerate()
            .flat_map(|(i, p)| [i as u32 + 1, frames(p.1), 1])
            .collect();
        tables.extend(boxed(
            b"stsc",
            &[&list([0, places.len() as u32]), &list(chunks)],
        ))
    } else {
        let next = decode.iter().skip(1).chain([&end]);
        let steps = decode.iter().zip(next).map(|(a, b)| (b - a).max(0));
        tables.extend(boxed(b"stts", &[&runs(steps)]));
        if shift.iter().any(|&s| s != 0) {
            tables.extend(boxed(b"ctts", &[&runs(shift.iter().map(|s| s + early))]))
        }
        if part.track.codec.video() && packets.iter().any(|p| !p.key) {
            let keys: Vec<u32> = (1..)
                .zip(packets)
                .filter(|p| p.1.key)
                .map(|p| p.0)
                .collect();
            tables.extend(boxed(
                b"stss",
                &[&list([0, keys.len() as u32]), &list(keys)],
            ))
        }
        tables.extend(boxed(
            b"stsz",
            &[&list([0, 0, count]), &list(places.iter().map(|p| p.1))],
        ));
        tables.extend(boxed(b"stsc", &[&list([0, 1, 1, 1, 1])]))
    }
    let offsets: Vec<u8> = places.iter().flat_map(|p| p.0.to_be_bytes()).collect();
    tables.extend(boxed(b"co64", &[&list([0, places.len() as u32]), &offsets]));
    // Everything apart from the tables stays as it is in the model.
    let mut inner = vec![];
    for (kind, data) in atoms(info).filter(|(k, _)| *k != b"stbl") {
        inner.extend(boxed(kind.try_into().ok()?, &[data]))
    }
    inner.extend(boxed(b"stbl", &[&tables]));
    let mut body = boxed(b"mdhd", &[&header(head, 4, end as u64)?]);
    for (kind, data) in atoms(media).filter(|(k, _)| !matches!(*k, b"mdhd" | b"minf")) {
        body.extend(boxed(kind.try_into().ok()?, &[data]))
    }
    body.extend(boxed(b"minf", &[&inner]));
    let length = (part.seconds() * movie as f64) as u64;
    let mut out = boxed(b"tkhd", &[&header(atom(model, b"tkhd")?, 8, length)?]);
    if early > 0 {
        let edit = list([0, 1, length as u32, early as u32, 0x10000]);
        out.extend(boxed(b"edts", &[&boxed(b"elst", &[&edit])]))
    }
    out.extend(boxed(b"mdia", &[&body]));
    Some(boxed(b"trak", &[&out]))
}
fn open(path: &Path) -> Result<Input, String> {
    let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Input::new(Box::new(file)).ok_or_else(|| format!("{} cannot be read", path.display()))
}
/// The tracks of the healthy file and the box that describes them all.
fn learn(input: &mut Input) -> Result<(Vec<u8>, Vec<Part>), String> {
    const NO: &str = "The healthy file must be an MP4 or MOV file that plays";
    let (moov, tracks) = mp4::model(input).ok_or(NO)?;
    let mut parts = vec![];
    for (t, model) in tracks {
        parts.extend(part(t, &model))
    }
    if !parts
        .iter()
        .any(|p| p.track.codec.video() || p.track.codec.audio() || p.distinct())
    {
        return Err("Files with these codecs cannot be repaired yet".into());
    }
    // Pictures are the easiest to recognise, plain numbers the hardest.
    parts.sort_by_key(|p| match p.kind {
        Kind::Units(..) | Kind::ProRes | Kind::Jpeg | Kind::Telemetry => 0,
        Kind::Fixed(_) => 2,
        _ => 1,
    });
    Ok((moov, parts))
}
/// Write a playable copy of `damaged` to `out` and describe the result.
pub fn repair(
    damaged: &Path,
    healthy: &Path,
    out: &Path,
    cancel: Arc<AtomicBool>,
) -> Result<String, String> {
    const STOP: &str = "Repair cancelled";
    if out.exists() {
        return Err(format!("{} exists already", out.display()));
    }
    index::interruptible(cancel, || {
        let (moov, mut parts) = learn(&mut open(healthy)?)?;
        let mut input = open(damaged)?;
        let (start, end) = mp4::media(&mut input);
        let lost = collect(&mut input, &mut parts, start, end).ok_or(STOP)?;
        parts.retain_mut(|p| p.finish().is_some());
        parts.retain(|p| p.track.size[0] > 0 || p.track.codec.audio());
        let sound = parts.iter().filter(|p| p.track.codec.audio());
        let sound = sound.map(|p| p.seconds()).fold(0., f64::max);
        let shown = |p: &Part| p.track.packets.iter().filter(|p| !p.hidden).count();
        let pictures = parts
            .iter()
            .find(|p| !p.track.codec.audio())
            .map_or(0, shown);
        if pictures == 0 && sound == 0. {
            return Err("No pictures or sound that match the healthy file were found".into());
        }
        // Phones vary the rate of their pictures. The sound knows the pace.
        for p in parts
            .iter_mut()
            .filter(|p| p.uneven && !p.track.codec.audio())
        {
            let factor = sound / p.seconds();
            if (0.25..4.).contains(&factor) {
                for q in &mut p.track.packets {
                    q.time *= factor;
                    q.length *= factor as f32
                }
            }
        }
        for p in parts.iter().filter(|p| p.track.codec.video()) {
            const NO: &str = "The healthy file was made with other settings than the damaged one";
            check(&mut input, &p.track).ok_or(NO)?
        }
        let folder = out.parent().filter(|p| !p.as_os_str().is_empty());
        let file = tempfile::NamedTempFile::new_in(folder.unwrap_or(Path::new(".")))
            .map_err(|e| e.to_string())?;
        write(&mut input, &moov, &parts, file.as_file())?;
        index::active().ok_or(STOP)?;
        file.persist_noclobber(out).map_err(|e| e.to_string())?;
        let seconds = parts.iter().map(Part::seconds).fold(0., f64::max).round();
        let mut text = format!(
            "Repaired {}:{:02} with {pictures} pictures",
            seconds as u64 / 60,
            seconds as u64 % 60
        );
        if sound == 0. {
            text += " and no sound"
        }
        if lost > (end - start) / 100 {
            text += &format!(", {}% was unreadable", lost * 100 / (end - start).max(1))
        }
        Ok(text)
    })
}
/// Whether the parameters of the healthy file fit the pictures found.
fn check(input: &mut Input, t: &Track) -> Option<()> {
    let mut m = Media {
        w: t.size[0],
        h: t.size[1],
        ..Default::default()
    };
    let Some(mut d) = Picture::new(&mut m, t) else {
        // Not every format that can be repaired can be played.
        return Some(());
    };
    let first = t.packets.iter().position(|p| p.key)?;
    let packets = &t.packets[first..(first + 24).min(t.packets.len())];
    let mut good = 0;
    for p in packets {
        m.frames.clear();
        let data = t.data(input, p)?;
        good += d.packet(&mut m, &data).is_some() as usize
    }
    (good * 2 > packets.len()).then_some(())
}
fn write(input: &mut Input, moov: &[u8], parts: &[Part], file: &File) -> Result<(), String> {
    let fail = |e: std::io::Error| e.to_string();
    let mut file = BufWriter::with_capacity(1 << 20, file);
    let brand = boxed(b"ftyp", &[b"isom\0\0\x02\0isomiso2mp41"]);
    file.write_all(&brand).map_err(fail)?;
    let mut order: Vec<(f64, usize, usize)> = vec![];
    for (i, p) in parts.iter().enumerate() {
        let mut times: Vec<f64> = p.track.packets.iter().map(|p| p.time).collect();
        times.sort_by(f64::total_cmp);
        order.extend(times.into_iter().enumerate().map(|(k, t)| (t, i, k)))
    }
    // Half a second of each track at a time keeps reading sequential.
    order.sort_by_key(|&(t, i, k)| ((t * 2.) as u64, i, k));
    let size: u64 = parts.iter().map(|p| p.track.bytes()).sum();
    file.write_all(&[0, 0, 0, 1, b'm', b'd', b'a', b't'])
        .map_err(fail)?;
    file.write_all(&(16 + size).to_be_bytes()).map_err(fail)?;
    let mut pos = brand.len() as u64 + 16;
    let mut places = vec![vec![]; parts.len()];
    for (_, i, k) in order {
        let packet = &parts[i].track.packets[k];
        let data = parts[i].track.data(input, packet);
        let data = data.ok_or("The damaged file cannot be read")?;
        file.write_all(&data).map_err(fail)?;
        places[i].push((pos, packet.size));
        pos += packet.size as u64;
        index::active().ok_or("Repair cancelled")?
    }
    let bad = "The healthy file has an unusual index";
    let head = atom(moov, b"mvhd").ok_or(bad)?;
    let scale = be(head, if head.first() == Some(&1) { 20 } else { 12 }).ok_or(bad)? as u64;
    let length = parts.iter().map(Part::seconds).fold(0., f64::max);
    let mut body = boxed(
        b"mvhd",
        &[&header(head, 4, (length * scale as f64) as u64).ok_or(bad)?],
    );
    for (p, places) in parts.iter().zip(&places) {
        body.extend(describe(p, places, scale).ok_or(bad)?)
    }
    file.write_all(&boxed(b"moov", &[&body])).map_err(fail)?;
    file.flush().map_err(fail)
}
#[test]
fn sound_gets_a_new_index() {
    let file = crate::codec_tests::fixture(include_str!("../tests/fixtures/ps.m4a.b64"));
    let folder = tempfile::tempdir().unwrap();
    let [healthy, damaged, out] =
        ["healthy.m4a", "damaged.m4a", "out.m4a"].map(|n| folder.path().join(n));
    std::fs::write(&healthy, &file).unwrap();
    // Only the media data is left, without its size.
    let place = file.windows(4).position(|w| w == b"mdat").unwrap() - 4;
    let size = number(&file[place..place + 4]) as usize;
    let mut data = file[place..place + size].to_vec();
    data[..4].fill(0);
    std::fs::write(&damaged, &data).unwrap();
    assert!(Media::playback(&damaged).is_err());
    let text = repair(&damaged, &healthy, &out, Default::default()).unwrap();
    assert!(text.starts_with("Repaired 0:0"), "{text}");
    assert!(repair(&damaged, &healthy, &out, Default::default()).is_err());
    let load = |p: &Path| {
        let mut input = open(p).unwrap();
        let t = mp4::model(&mut input).unwrap().1.remove(0).0;
        let list = t.packets.iter();
        list.map(|p| t.data(&mut input, p).unwrap())
            .collect::<Vec<_>>()
    };
    let (old, new) = (load(&healthy), load(&out));
    assert!(!old.is_empty() && old == new, "{} {}", old.len(), new.len());
}
