// The new movie: every stretch without gaps becomes a clip which begins with
// a picture that needs no other, and whose sound keeps in step with it.
use super::{
    parts::{Found, Kind, Part},
    sample::area,
    units,
};
use crate::{
    Media,
    codec::Picture,
    demux::{Codec, Input, Joined, Packet, Track, frames, raw},
    index,
};
use std::ops::Range;
/// Position of packets that are not in the file and consist of zeros.
pub const SILENCE: u64 = u64::MAX;

/// Decodes pictures to see whether they are intact.
pub struct Viewer {
    m: Media,
    decoder: Picture,
    codec: Codec,
    nal: usize,
    /// Size in the parameter sets of the track.
    area: Option<[usize; 2]>,
}
impl Viewer {
    /// Nothing for formats that can be repaired but not played.
    pub fn new(t: &Track) -> Option<Self> {
        let mut m = Media {
            w: t.size[0],
            h: t.size[1],
            ..Default::default()
        };
        let decoder = Picture::new(&mut m, t)?;
        let mut sets = raw::sets(&t.codec, &t.private).into_iter();
        Some(Self {
            m,
            decoder,
            codec: t.codec.clone(),
            nal: frames::nal_size(t),
            area: sets.find_map(|s| area(&t.codec, &s)),
        })
    }
    /// Whether a packet brings settings for pictures of another size, as
    /// pieces of other files do.
    fn foreign(&self, data: &[u8]) -> bool {
        if self.area.is_none() || !matches!(self.codec, Codec::Avc | Codec::Hevc) {
            return false;
        }
        let mut units = units(data, self.nal);
        units.any(|u| area(&self.codec, u).is_some_and(|a| Some(a) != self.area))
    }
    /// Size of the pictures, once there was one.
    pub fn size(&self) -> [usize; 2] {
        [self.m.w, self.m.h]
    }
    /// Slices seen so far.
    pub fn slices(&self) -> usize {
        self.decoder.slices()[0]
    }
    /// Whether every slice of a packet ends exactly with its data.
    pub fn intact(&mut self, data: &[u8]) -> bool {
        self.m.frames.clear();
        if self.foreign(data) {
            return false;
        }
        let old = self.decoder.slices();
        let shown = self.decoder.packet(&mut self.m, data).is_some();
        let new = self.decoder.slices();
        // Packets of the MPEG-4 family can repeat a picture.
        if new[0] == 0 || new[0] == old[0] && matches!(self.codec, Codec::Mpeg4(_)) {
            return shown;
        }
        new[0] > old[0] && new[0] - old[0] == new[1] - old[1]
    }
    /// How much more the pictures of the last packet change at the edges of
    /// blocks than inside them, as a sum and a count. Wrong references leave
    /// such edges.
    pub fn rough(&self) -> (f64, usize) {
        let wide = self.m.w * 3;
        let mut sum = 0.;
        for f in self.m.frames.iter().filter(|f| f.len() == wide * self.m.h) {
            // Green is close to the brightness.
            let row = |y: usize| f[y * wide..][..wide].iter().skip(1).step_by(3);
            let change = |y: usize| {
                let pairs = row(y).zip(row(y - 1));
                pairs.map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() as f64
            };
            for y in (8..self.m.h.saturating_sub(4)).step_by(8) {
                sum += change(y) - (change(y - 3) + change(y + 3)) / 2.
            }
            for y in (4..self.m.h).step_by(8) {
                let line: Vec<i32> = row(y).map(|v| *v as i32).collect();
                for x in (8..line.len().saturating_sub(4)).step_by(8) {
                    let change = |x: usize| (line[x] - line[x - 1]).abs() as f64;
                    sum += 8. * (change(x) - (change(x - 3) + change(x + 3)) / 2.)
                }
            }
        }
        (sum / (wide * self.m.h).max(1) as f64, self.m.frames.len())
    }
}
/// Position of a packet in the file.
pub fn place(t: &Track, p: &Packet) -> u64 {
    let Some(Joined::Chunks(list)) = &t.joined else {
        return p.pos;
    };
    let i = list.partition_point(|e| e.0 <= p.pos).saturating_sub(1);
    list.get(i).map_or(0, |e| e.1 + p.pos.saturating_sub(e.0))
}
/// Leave out pictures that cannot be shown correctly: those before the first
/// key picture, and at the end those which are damaged. The rest stays in
/// decoding order. Fails if no key picture fits the settings.
pub fn trim(input: &mut Input, t: &Track, mut list: &[Packet]) -> Option<Vec<Packet>> {
    // Failing at once costs little.
    let mut room = 1000;
    loop {
        index::active()?;
        let key = list.iter().position(|p| p.key && !p.hidden)?;
        list = &list[key..];
        let Some(mut v) = Viewer::new(t) else {
            break;
        };
        let head = &list[..list.len().min(12)];
        let mut good = 0;
        for (i, p) in head.iter().enumerate() {
            let fine = v.intact(&t.data(input, p)?);
            if i == 0 && !fine {
                break;
            }
            good += fine as usize
        }
        if good * 4 >= head.len() * 3 {
            break;
        }
        room -= if good == 0 { 1 } else { 100 };
        if room < 0 {
            return None;
        }
        list = &list[1..]
    }
    // Pictures shown before the first one need others that are missing.
    let first = list[0].time;
    let mut list: Vec<Packet> = list
        .iter()
        .filter(|p| p.time >= first || p.time.is_nan())
        .copied()
        .collect();
    let last = list.iter().rposition(|p| p.key)?;
    if let Some(mut v) = Viewer::new(t) {
        for i in last..list.len().min(last + 600) {
            index::active()?;
            // Those shown before the key picture may need earlier ones.
            let early = list[i].time < list[last].time;
            if !v.intact(&t.data(input, &list[i])?) && !early {
                list.truncate(i);
                break;
            }
        }
    }
    (!list.is_empty()).then_some(list)
}
fn span(list: &[Packet]) -> f64 {
    let ends = list.iter().map(|p| p.time + p.length as f64);
    let first = list.iter().map(|p| p.time).fold(f64::MAX, f64::min);
    ends.fold(first, f64::max) - first
}
/// Compare the order of pictures and sound in the file. Returns the time of
/// the first sound packet if the first picture is shown at zero, and the
/// number of places that tell. The packets have their places in front.
pub fn lag(video: &[(u64, Packet)], audio: &[(u64, Packet)]) -> Option<(f64, usize)> {
    let mut times: Vec<f64> = video.iter().map(|p| p.1.time).collect();
    times.sort_by(f64::total_cmp);
    let first = *times.first()?;
    // Pictures decoded in advance are stored that much earlier.
    let mut ahead = 0;
    for (k, p) in video.iter().enumerate() {
        let rank = times.partition_point(|t| *t < p.1.time);
        ahead = ahead.max(k.saturating_sub(rank))
    }
    let step = span(&video.iter().map(|p| p.1).collect::<Vec<_>>()) / video.len() as f64;
    let mut found = vec![];
    let mut clock = 0.;
    let mut last = 0;
    for (pos, p) in audio {
        let k = video.partition_point(|v| v.0 < *pos);
        // The first sound after some pictures begins with the first of them,
        // or later, but before the pictures behind it.
        if k > last {
            if last > 0 {
                let early = times[last] - first - ahead as f64 * step - clock;
                let more = times.get(k).map_or(step, |t| t - times[last]);
                found.push((early, 1));
                found.push((early + more.max(step), -1))
            }
            last = k
        }
        clock += p.length as f64
    }
    // The earliest time that agrees with most places.
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut best = (0, 0.);
    let mut now = 0;
    for &(time, change) in &found {
        now += change;
        if now > best.0 {
            best = (now, time)
        }
    }
    (best.0 > 0).then_some((best.1, found.len() / 2))
}
/// Length of a part of the new movie, in seconds, and where it was found.
pub struct Clip {
    pub place: Range<u64>,
    pub length: f64,
}
/// Put sound on the time line of the new file.
struct Tape {
    list: Vec<Packet>,
    end: f64,
}
impl Tape {
    /// `list` begins at zero, of which the time from `from` to `to` is wanted
    /// at `at`.
    fn add(&mut self, part: &Part, list: &[Packet], from: f64, to: f64, at: f64) {
        if let Kind::Pcm(stride, unit, _) = part.kind {
            let rate = part.track.rate as f64 / unit as f64;
            let count = |t: f64| (t * rate).round().max(0.) as u64;
            let have = count(self.end);
            let want = count(at + (-from).max(0.));
            let mut gap = want.saturating_sub(have);
            // Rounding leaves no gaps.
            if gap > 0 && have > 0 && gap < 3 {
                gap = 0
            }
            while gap > 0 {
                let n = gap.min((1 << 16) / stride as u64);
                self.push(SILENCE, n * stride as u64, n as f64 / rate);
                gap -= n
            }
            let (from, to) = (count(from), count(to));
            let mut now = 0;
            for p in list {
                let n = p.size as u64 / stride as u64;
                let a = from.clamp(now, now + n);
                let b = to.clamp(now, now + n);
                if b > a {
                    let pos = p.pos + (a - now) * stride as u64;
                    self.push(pos, (b - a) * stride as u64, (b - a) as f64 / rate)
                }
                now += n
            }
            return;
        }
        let mut first = true;
        for p in list {
            let half = p.length as f64 / 2.;
            if p.time + half < from || p.time + half > to {
                continue;
            }
            let start = at + p.time - from;
            if first && (start - self.end).abs() > p.length as f64 {
                self.end = start.max(self.end)
            }
            first = false;
            let mut p = *p;
            p.time = self.end;
            self.end += p.length as f64;
            self.list.push(p)
        }
    }
    fn push(&mut self, pos: u64, n: u64, length: f64) {
        let mut p = Packet::new(pos, n as usize, self.end);
        p.length = length as f32;
        p.key = true;
        self.end += length;
        self.list.push(p)
    }
}
/// The places of all packets in the file.
fn places(p: &Part) -> Vec<(u64, Packet)> {
    let list = p.track.packets.iter();
    list.map(|q| (place(&p.track, q), *q)).collect()
}
fn within<'a>(list: &'a [(u64, Packet)], r: &Range<u64>) -> &'a [(u64, Packet)] {
    let a = list.partition_point(|p| p.0 < r.start);
    let b = list.partition_point(|p| p.0 < r.end);
    &list[a..b.max(a)]
}
/// The track that the others go along with.
fn main(parts: &[Part]) -> Option<usize> {
    let picture = |p: &Part| p.track.codec.video() || matches!(p.kind, Kind::ProRes);
    parts
        .iter()
        .position(|p| picture(p) && !p.track.packets.is_empty())
}
/// A run with the pictures that can be shown.
pub struct Run {
    pub range: Range<u64>,
    pub shown: Vec<(u64, Packet)>,
}
/// Reduce the runs to what can be shown. `start` is where the media data
/// begins.
pub fn select(input: &mut Input, parts: &[Part], found: &Found, start: u64) -> Option<Vec<Run>> {
    let Some(main) = main(parts) else {
        let all = found.runs.iter().map(|r| Run {
            range: r.clone(),
            shown: vec![],
        });
        return Some(all.collect());
    };
    let t = &parts[main].track;
    let all = places(&parts[main]);
    let mut out = vec![];
    for run in divide(input, t, &all, found)? {
        index::active()?;
        let list: Vec<Packet> = within(&all, &run).iter().map(|p| p.1).collect();
        if list.is_empty() {
            continue;
        }
        let Some(mut list) = trim(input, t, &list) else {
            index::active()?;
            continue;
        };
        // Pictures that were left out took time as well.
        let mut order: Vec<usize> = (0..list.len()).collect();
        order.sort_by(|&a, &b| list[a].time.total_cmp(&list[b].time));
        let mut time = 0.;
        for i in order {
            list[i].time = time;
            if !list[i].hidden {
                time += list[i].length as f64
            }
        }
        let shown: Vec<_> = list.iter().map(|p| (place(t, p), *p)).collect();
        // Sound from outside belongs to other pictures.
        let last = shown.last()?.0;
        let next = all
            .get(all.partition_point(|p| p.0 <= last))
            .map_or(u64::MAX, |p| p.0);
        let whole = run.start < start + 64 && within(&all, &run)[0].0 == shown[0].0;
        out.push(Run {
            range: if whole { run.start } else { shown[0].0 }..next.min(run.end),
            shown,
        })
    }
    Some(out)
}
/// Divide runs at places where something was passed over and the pictures
/// around are not whole.
fn divide(
    input: &mut Input,
    t: &Track,
    places: &[(u64, Packet)],
    found: &Found,
) -> Option<Vec<Range<u64>>> {
    let mut out = vec![];
    // Common pieces that turned out to be harmless.
    let mut fine = 0;
    for run in &found.runs {
        let mut start = run.start;
        let first = places.partition_point(|p| p.0 < run.start);
        let end = places.partition_point(|p| p.0 < run.end);
        let list = &places[first..end.max(first)];
        // Pictures up to this one are checked.
        let mut done = 0;
        for (d, common) in found.doubts.iter().filter(|d| run.contains(&d.0)) {
            index::active()?;
            if *common && fine > 8 {
                continue;
            }
            let i = list.partition_point(|p| p.0 < *d);
            if i < done {
                continue;
            }
            let key = |p: &(u64, Packet)| p.1.key && !p.1.hidden;
            let Some(from) = list[..i].iter().rposition(key) else {
                continue;
            };
            let Some(mut v) = Viewer::new(t) else { break };
            done = list.len();
            fine += 1;
            for (k, p) in list.iter().enumerate().skip(from) {
                let whole = v.intact(&t.data(input, &p.1)?);
                // The next key picture begins anew.
                if k > i + 1 && key(p) {
                    done = k;
                    break;
                }
                if !whole && p.1.time >= list[from].1.time {
                    if p.0 > start {
                        out.push(start..p.0)
                    }
                    start = p.0;
                    done = k;
                    fine = 0;
                    break;
                }
            }
        }
        out.push(start..run.end)
    }
    Some(out)
}
/// Arrange everything found. `bias` is what `lag` reports for sound that is
/// in step, if known. `start` is where the media data begins.
pub fn arrange(
    parts: &mut [Part],
    runs: &[Run],
    start: u64,
    mut bias: Option<f64>,
) -> Option<Vec<Clip>> {
    let places: Vec<Vec<(u64, Packet)>> = parts.iter().map(places).collect();
    let within = |i: usize, r: &Range<u64>| within(&places[i], r);
    let main = main(parts);
    let mut clips: Vec<Clip> = vec![];
    let mut at = 0.;
    let mut video: Vec<Packet> = vec![];
    let mut tapes: Vec<Tape> = parts
        .iter()
        .map(|_| Tape {
            list: vec![],
            end: 0.,
        })
        .collect();
    let count = runs.len();
    for (r, Run { range: run, shown }) in runs.iter().enumerate() {
        index::active()?;
        let sounds = (0..parts.len()).filter(|&i| parts[i].track.codec.audio());
        let sounds: Vec<usize> = sounds.collect();
        // Without pictures the sound is all there is.
        let Some(main) = main else {
            let mut length = 0f64;
            for &i in &sounds {
                let list = rebased(within(i, run));
                length = length.max(span(&list));
                tapes[i].add(&parts[i], &list, 0., f64::INFINITY, at)
            }
            if length > 0. {
                clips.push(Clip {
                    place: run.clone(),
                    length,
                });
                at += length
            }
            continue;
        };
        let mut shown = shown.clone();
        // Phones vary the rate of their pictures. The sound knows the pace.
        if parts[main].uneven {
            let sound = sounds
                .iter()
                .map(|&i| within(i, run).iter().map(|p| p.1.length as f64).sum())
                .fold(0., f64::max);
            scale_to_sound(&mut shown, sound);
        }
        // In a file that begins here nothing is missing before.
        let whole = run.start < start + 64;
        let mut list: Vec<Packet> = shown.iter().map(|p| p.1).collect();
        let first = list.first()?.time;
        let length = span(&list);
        for p in &mut list {
            p.time += at - first;
            p.broken = false
        }
        video.extend(list);
        for &i in &sounds {
            let sound = within(i, run);
            let mut early = 0.;
            if let Some((v, n)) = lag(&shown, sound) {
                if !whole {
                    early = v - bias.unwrap_or(0.)
                } else if n > 8 {
                    bias.get_or_insert(v);
                }
            }
            let from = -early;
            // At the very end sound may outlast the pictures.
            let more = if r + 1 == count && (whole || !matches!(parts[i].kind, Kind::Pcm(..))) {
                1.
            } else {
                0.
            };
            tapes[i].add(&parts[i], &rebased(sound), from, from + length + more, at)
        }
        clips.push(Clip {
            place: run.clone(),
            length,
        });
        at += length
    }
    for (i, (part, tape)) in parts.iter_mut().zip(tapes).enumerate() {
        if Some(i) == main {
            part.track.packets = std::mem::take(&mut video)
        } else if part.track.codec.audio() {
            part.track.packets = tape.list
        } else if clips.len() != 1 {
            // Data between the clips cannot be placed.
            part.track.packets.clear()
        }
    }
    Some(clips)
}

fn scale_to_sound(shown: &mut [(u64, Packet)], sound: f64) {
    let factor = sound / span(&shown.iter().map(|p| p.1).collect::<Vec<_>>());
    if (0.25..4.).contains(&factor) {
        for p in shown {
            p.1.time *= factor;
            p.1.length *= factor as f32
        }
    }
}
/// Packets one after the other from zero.
fn rebased(list: &[(u64, Packet)]) -> Vec<Packet> {
    let mut time = 0.;
    let next = |&(pos, mut p): &(u64, Packet)| {
        p.time = time;
        p.pos = pos;
        time += p.length as f64;
        p
    };
    list.iter().map(next).collect()
}
#[test]
fn sound_keeps_its_place() {
    let packet = |pos: usize, time: f64, length: f32| {
        let mut p = Packet::new(pos as u64, 1, time);
        p.length = length;
        (pos as u64, p)
    };
    // One picture and two packets of sound by turns, the sound 0.3 s late.
    let video: Vec<_> = (0..50)
        .map(|i| packet(i * 10, i as f64 * 0.04, 0.04))
        .collect();
    let audio: Vec<_> = (15..100)
        .map(|i| packet(i / 2 * 10 + 1 + i % 2, 0., 0.02))
        .collect();
    let (v, n) = lag(&video, &audio).unwrap();
    assert!(n > 30 && (v - 0.28).abs() < 0.021, "{v}");
}
