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
pub fn trim(input: &mut Input, t: &Track, list: &[Packet]) -> Option<Vec<Packet>> {
    let list = decodable_start(input, t, list)?;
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
fn count_intact(input: &mut Input, t: &Track, v: &mut Viewer, head: &[Packet]) -> Option<usize> {
    let mut good = 0;
    for (i, p) in head.iter().enumerate() {
        let fine = v.intact(&t.data(input, p)?);
        if i == 0 && !fine {
            break;
        }
        good += fine as usize;
    }
    Some(good)
}

fn decodable_start<'a>(
    input: &mut Input,
    t: &Track,
    mut list: &'a [Packet],
) -> Option<&'a [Packet]> {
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
        let good = count_intact(input, t, &mut v, head)?;
        if good * 4 >= head.len() * 3 {
            break;
        }
        room -= if good == 0 { 1 } else { 100 };
        if room < 0 {
            return None;
        }
        list = &list[1..]
    }
    Some(list)
}

fn span(list: &[Packet]) -> f64 {
    let ends = list.iter().map(|p| p.time + p.length as f64);
    let first = list.iter().map(|p| p.time).fold(f64::MAX, f64::min);
    ends.fold(first, f64::max) - first
}
mod alignment;
pub use alignment::lag;
/// Length of a part of the new movie, in seconds, and where it was found.
pub struct Clip {
    pub place: Range<u64>,
    pub length: f64,
}
mod arrangement;
pub use arrangement::arrange;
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
        out.push(selected_run(t, &mut list, &all, (run, start))?);
    }
    Some(out)
}

fn selected_run(
    t: &Track,
    list: &mut [Packet],
    all: &[(u64, Packet)],
    window: (Range<u64>, u64),
) -> Option<Run> {
    let (run, start) = window;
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
    let whole = run.start < start.saturating_add(64) && within(all, &run)[0].0 == shown[0].0;
    Some(Run {
        range: if whole { run.start } else { shown[0].0 }..next.min(run.end),
        shown,
    })
}

/// Divide runs at places where something was passed over and the pictures
/// around are not whole.
fn divide(
    input: &mut Input,
    t: &Track,
    places: &[(u64, Packet)],
    found: &Found,
) -> Option<Vec<Range<u64>>> {
    let mut cuts = Cuts {
        input,
        track: t,
        fine: 0,
        spans: vec![],
    };
    for run in &found.runs {
        let list = within(places, run);
        cuts.inspect(run, list, &found.doubts)?;
    }
    Some(cuts.spans)
}

struct Cuts<'a> {
    input: &'a mut Input,
    track: &'a Track,
    // Common pieces that turned out to be harmless.
    fine: usize,
    spans: Vec<Range<u64>>,
}

impl Cuts<'_> {
    fn apply_split(&mut self, start: &mut u64, split: Option<u64>) {
        self.fine += 1;
        if let Some(pos) = split {
            cut(&mut self.spans, start, pos);
            self.fine = 0;
        }
    }
    fn inspect(
        &mut self,
        run: &Range<u64>,
        list: &[(u64, Packet)],
        doubts: &[(u64, bool)],
    ) -> Option<()> {
        let mut start = run.start;
        let mut done = 0;
        for &(d, common) in doubts.iter().filter(|d| run.contains(&d.0)) {
            index::active()?;
            let i = list.partition_point(|p| p.0 < d);
            if (common && self.fine > 8) || i < done {
                continue;
            }
            let Some(from) = list[..i].iter().rposition(is_key) else {
                continue;
            };
            let Some(mut viewer) = Viewer::new(self.track) else {
                break;
            };
            let source = (&mut *self.input, self.track);
            let (checked, split) = scan_neighbours(source, &mut viewer, list, from..i)?;
            done = checked;
            self.apply_split(&mut start, split);
        }
        self.spans.push(start..run.end);
        Some(())
    }
}
fn cut(out: &mut Vec<Range<u64>>, start: &mut u64, pos: u64) {
    if pos > *start {
        out.push(*start..pos);
    }
    *start = pos;
}
fn is_key(p: &(u64, Packet)) -> bool {
    p.1.key && !p.1.hidden
}

/// Inspect through the next key picture, stopping at an incomplete frame.
fn scan_neighbours(
    (input, t): (&mut Input, &Track),
    viewer: &mut Viewer,
    list: &[(u64, Packet)],
    window: Range<usize>,
) -> Option<(usize, Option<u64>)> {
    for (k, p) in list.iter().enumerate().skip(window.start) {
        let whole = viewer.intact(&t.data(input, &p.1)?);
        if k > window.end + 1 && is_key(p) {
            return Some((k, None));
        }
        if !whole && p.1.time >= list[window.start].1.time {
            return Some((k, Some(p.0)));
        }
    }
    Some((list.len(), None))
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
