// Films that play before all of the file has been read. A walk goes through a
// file piece by piece and can begin anywhere. Where to begin for a time comes
// from an index or from the time stamps found on the way.
use super::*;
/// Reads a file from some place on. What it knows by then can be used at any
/// time.
pub(crate) trait Walk: Send {
    /// Read a little more. False at the end of the file.
    fn step(&mut self, input: &mut Input) -> Option<bool>;
    /// The latest time so far, or NaN.
    fn last(&self) -> f64;
    /// How far the file has been read.
    fn place(&self) -> u64;
    fn damaged(&self) -> bool;
    /// Whether all times count from the same moment.
    fn steady(&self) -> bool {
        true
    }
    /// The packets so far. The last ones may be incomplete.
    fn layout(&self, input: &mut Input) -> Option<Layout>;
    /// Go through the same streams from about another place on.
    fn enter(&self, _: &mut Input, _: u64) -> Option<Box<dyn Walk>> {
        None
    }
    /// The list of all packets that the file may have.
    fn index(&self, _: &mut Input) -> Option<Box<dyn Index>> {
        None
    }
    /// The length that the file claims to have.
    fn length(&self) -> Option<f64> {
        None
    }
}
/// Places of key pictures and their times.
pub(crate) trait Index: Send {
    /// Reads from the last key picture before a time on, and whether that is
    /// not the beginning of the film.
    fn from(&self, input: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)>;
    fn end(&self) -> f64;
}
enum Way {
    Index(Box<dyn Index>),
    /// Positions whose time is known, in order.
    Search(Box<dyn Walk>, Vec<(u64, f64)>),
    /// Only from the beginning.
    Nothing,
}
pub(crate) struct Start {
    way: Way,
    /// Time stamp of the end.
    end: f64,
}
/// Read a file of a known format from its beginning.
pub(crate) fn begin(input: &mut Input) -> Option<(Box<dyn Walk>, Option<mkv::Head>)> {
    let head = input.peek(0, 4096).to_vec();
    if head.starts_with(&[26, 69, 223, 163]) {
        let head = mkv::Head::read(input)?;
        return Some((Box::new(head.first()), Some(head)));
    }
    let walk: Box<dyn Walk> = if head.starts_with(b"FLV") {
        Box::new(flv::Reader::new(input))
    } else if head.starts_with(b"OggS") && ogg::video(&head) {
        Box::new(ogg::Reader::new(input))
    } else if head.starts_with(b"RIFF") && head.get(8..12) == Some(b"AVI ") {
        Box::new(avi::Reader::new(input))
    } else if mp4::matches(&head) {
        return None;
    } else if head.starts_with(&[0, 0, 1, 0xba]) {
        Box::new(ts::Program::new(input))
    } else {
        let step = ts::step(input, false)?;
        Box::new(ts::Transport::new(input, step)?)
    };
    Some((walk, None))
}
/// The time at a place.
fn stamp(input: &mut Input, seed: &dyn Walk, pos: u64) -> Option<f64> {
    let mut walk = seed.enter(input, pos)?;
    while walk.last().is_nan() {
        if walk.place() > pos + (16 << 20) || !walk.step(input)? {
            return None;
        }
    }
    Some(walk.last())
}
/// Tracks with something to play.
fn played(layout: &Layout) -> impl Iterator<Item = &Track> {
    let kinds = |t: &&Track| t.codec.video() || t.codec.audio();
    layout
        .tracks
        .iter()
        .filter(kinds)
        .filter(|t| !t.packets.is_empty())
}

/// Two measured timestamps and the byte offset at the second.
struct Span {
    first: f64,
    place: u64,
    last: f64,
}
impl Span {
    fn tail(
        &self,
        input: &mut Input,
        walk: &dyn Walk,
        seed: &dyn Walk,
        pace: f64,
    ) -> Option<(u64, Layout)> {
        // The end tells the length and which tracks there are.
        let size = (3. / pace) as u64;
        let tail = input.len.saturating_sub(size.clamp(1 << 20, 32 << 20));

        let mut w = seed.enter(input, tail)?;
        while w.step(input)? {}
        (w.steady() && walk.steady() && w.last() > self.last).then_some(())?;
        Some((tail, w.layout(input)?))
    }
    fn finish(
        &self,
        input: &mut Input,
        seed: Box<dyn Walk>,
        mut new: Start,
        (tail, end): (u64, f64),
    ) -> Option<Start> {
        let Self { first, last, place } = *self;
        let mut marks = vec![(0, first), (place, last)];
        input.stride(1 << 16);
        for i in 1..6 {
            let pos = place + (tail - place.min(tail)) / 6 * i;
            let time = stamp(input, &*seed, pos)?;
            // A clock that starts again is no guide.
            if time < marks.last()?.1 || time > end {
                input.read_ahead();
                return Some(new);
            }
            marks.push((pos, time))
        }
        input.read_ahead();
        new.end = end;
        new.way = Way::Search(seed, marks);
        Some(new)
    }
}
fn playable_end(end: &Layout, last: f64) -> f64 {
    let ends = played(end).flat_map(|t| {
        let fps = if t.fps > 0. { t.fps } else { 25. };
        let least = if t.codec.video() { 1. / fps } else { 0. };
        let end = move |p: &Packet| p.time + (p.length as f64).max(least);
        t.packets.iter().map(end).filter(|t| t.is_finite())
    });
    ends.fold(last, f64::max)
}
impl Start {
    /// See what else can be known early, given the first seconds. `first` is
    /// the time where they begin. None if there are tracks without any data
    /// there.
    pub fn new(
        input: &mut Input,
        walk: &dyn Walk,
        head: Option<mkv::Head>,
        (layout, first): (&Layout, f64),
    ) -> Option<Self> {
        let index = match head {
            Some(head) => Some(Box::new(head) as Box<dyn Index>),
            None => walk.index(input),
        };
        if let Some(index) = index {
            return Some(Self {
                end: index.end(),
                way: Way::Index(index),
            });
        }

        Self::estimated(input, walk, layout, first)
    }
    fn estimated(input: &mut Input, walk: &dyn Walk, layout: &Layout, first: f64) -> Option<Self> {
        let (place, last) = (walk.place(), walk.last());
        let pace = (last - first) / place.max(1) as f64;
        let new = Self {
            way: Way::Nothing,
            end: walk.length().unwrap_or(first + input.len as f64 * pace),
        };
        let Some(seed) = walk.enter(input, place) else {
            return Some(new);
        };

        let span = Span { first, place, last };
        let Some((tail, end)) = span.tail(input, walk, &*seed, pace) else {
            return Some(new);
        };
        if played(&end).any(|t| played(layout).all(|o| o.id != t.id)) {
            return None;
        }

        span.finish(input, seed, new, (tail, playable_end(&end, last)))
    }
    /// Time stamp of the end of the file.
    pub fn end(&self) -> f64 {
        self.end
    }
    /// Reads from a place shortly before a time on. Tells as well whether that
    /// is not the beginning of the film.
    pub fn from(&mut self, input: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)> {
        match &mut self.way {
            Way::Index(index) => index.from(input, time),
            Way::Nothing => None,
            Way::Search(seed, marks) => {
                input.stride(1 << 16);
                let limit = (input.len, self.end);
                let place = search(marks, limit, (time, 1.), &mut |pos| {
                    stamp(input, &**seed, pos)
                });
                input.read_ahead();
                let place = place?;
                Some((seed.enter(input, place)?, place > 0))
            }
        }
    }
}
/// The last known place before a time, once there is one that is close.
/// `limit` is the end of the file, `second` that much time, and `stamp` finds
/// the time at a place.
pub(crate) fn search(
    marks: &mut Vec<(u64, f64)>,
    limit: (u64, f64),
    (time, second): (f64, f64),
    stamp: &mut dyn FnMut(u64) -> Option<f64>,
) -> Option<u64> {
    for turn in 0.. {
        let i = marks.partition_point(|m| m.1 <= time);
        let Some(low) = i.checked_sub(1).map(|i| marks[i]) else {
            break;
        };
        let high = marks.get(i).copied().unwrap_or(limit);
        let room = high.0 - low.0;
        if time - low.1 < second || room < 1 << 18 || turn == 24 {
            return Some(low.0);
        }
        // Where it should be if the rate were constant, or else the middle.
        let part = if turn % 3 == 2 {
            0.5
        } else {
            ((time - second / 2. - low.1) / (high.1 - low.1)).clamp(0.02, 0.98)
        };
        let pos = low.0 + (room as f64 * part) as u64;
        let found = stamp(pos);
        index::active()?;
        marks.insert(i, (pos, found.unwrap_or(high.1).clamp(low.1, high.1)))
    }
    Some(0)
}

#[test]
fn seek_marks_use_the_same_clock_as_the_requested_time() {
    for second in [1., 1000.] {
        let mut marks = vec![(0, 0.), (5_000_000, 5. * second)];
        let found = search(
            &mut marks,
            (10_000_000, 10. * second),
            (5.5 * second, second),
            &mut |_| panic!("close enough"),
        );
        assert_eq!(found, Some(5_000_000));
    }
}

#[test]
fn playable_end_adds_one_frame_for_video_without_a_duration() {
    let mut t = Track::new(Codec::Avc, "");
    t.fps = 0.;
    t.packets.push(Packet::new(0, 10, 2.));
    let mut layout = Layout::new("test");
    layout.tracks.push(t);
    assert_eq!(playable_end(&layout, 1.), 2.04);
}
