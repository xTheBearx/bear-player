// Matroska and WebM. Clusters are walked block by block, so neither an index
// nor known sizes are needed, and the walk resumes at the next cluster after
// missing data.
use super::{
    start::{Index, Walk},
    *,
};
use crate::{
    chapters,
    containers::{element, elements, vint},
    mix, text,
};
mod cluster;
mod tracks;
use tracks::describe;
pub use tracks::{entries, guess};
const SEGMENT: usize = 0x18538067;
const CLUSTER: usize = 0x1f43b675;
fn uint(b: &[u8]) -> Option<u64> {
    (b.len() <= 8).then(|| number(b))
}
fn float(b: &[u8]) -> Option<f64> {
    match b.len() {
        4 => Some(f32::from_bits(number(b) as u32) as f64),
        8 => Some(f64::from_bits(number(b))),
        _ => None,
    }
}
fn string(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.len().min(4096)])
        .trim_matches('\0')
        .to_string()
}
/// Identifier, body and end. An unknown length is reported as `None`.
pub fn header(input: &mut Input, pos: u64) -> Option<(usize, u64, Option<u64>)> {
    let b = input.peek(pos, 16);
    let whole = b.len();
    let mut s = b;
    let id = vint(&mut s, true)?;
    let width = s.first()?.leading_zeros() + 1;
    let len = vint(&mut s, false)? as u64;
    let start = pos + (whole - s.len()) as u64;
    let unknown = len == (1u64 << (7 * width)) - 1;
    Some((id, start, (!unknown).then(|| start.saturating_add(len))))
}
fn xiph_size(s: &mut &[u8]) -> Option<usize> {
    let mut n = 0;
    loop {
        let v = *s.split_off_first()?;
        n += v as usize;
        if v != 255 {
            return Some(n);
        }
    }
}
fn ebml_sizes(s: &mut &[u8], count: usize) -> Option<Vec<usize>> {
    let mut sizes = Vec::with_capacity(count);
    let mut n = 0i64;
    for i in 0..count {
        let width = s.first()?.leading_zeros() as i64 + 1;
        let v = vint(s, false)? as i64;
        n = if i == 0 {
            v
        } else {
            n + v - ((1 << (7 * width - 1)) - 1)
        };
        sizes.push(usize::try_from(n).ok()?);
    }
    Some(sizes)
}
/// Sizes of the frames which share a block. The last fills what is left.
pub fn lace(b: &[u8], mode: u8) -> Option<(usize, Vec<usize>)> {
    let total = b.len();
    let mut s = b;
    let count = *s.split_off_first()? as usize;
    let mut sizes = match mode {
        2 => (0..count)
            .map(|_| xiph_size(&mut s))
            .collect::<Option<Vec<_>>>()?,
        4 if s.len().is_multiple_of(count + 1) => vec![s.len() / (count + 1); count],
        6 => ebml_sizes(&mut s, count)?,
        _ => return None,
    };
    let last = s.len().checked_sub(sizes.iter().sum())?;
    sizes.push(last);
    sizes
        .iter()
        .all(|&n| n > 0)
        .then_some((total - s.len(), sizes))
}
#[derive(Clone, Default)]
struct State {
    id: usize,
    delay: f64,
    /// Default duration of a frame.
    step: f64,
    zipped: bool,
    /// Gaps in the file seen by this track.
    gaps: usize,
    styles: std::collections::HashMap<String, String>,
}
/// Reads a file element by element, from any cluster on. What it knows by then
/// can be used at any time.
#[derive(Clone)]
pub(crate) struct Reader {
    layout: Layout,
    states: Vec<State>,
    scale: f64,
    end: u64,
    /// The next element, and the first one of the segment.
    pos: u64,
    base: u64,
    budget: usize,
    total: usize,
    clusters: usize,
    /// The latest time so far.
    last: f64,
    lost: std::collections::HashSet<usize>,
    gaps: usize,
}
impl Reader {
    fn new(input: &Input) -> Self {
        Self {
            layout: Layout::new("Matroska"),
            states: vec![],
            scale: 1e-3,
            end: input.len,
            pos: 0,
            base: 0,
            budget: 64 << 20,
            total: 0,
            clusters: 0,
            last: 0.,
            lost: Default::default(),
            gaps: 0,
        }
    }
    fn finish(self) -> Option<Layout> {
        let Self {
            mut layout,
            states,
            end,
            clusters,
            last,
            ..
        } = self;
        apply_delays(&mut layout, &states);
        if clusters == 0 {
            return None;
        }
        if layout.duration > 0. && layout.expected > end {
            layout.duration = layout.duration.max(last)
        } else if layout.duration < last || layout.duration > last + 60. && !layout.damaged {
            layout.duration = 0.
        }
        let missing_start = layout
            .tracks
            .iter()
            .flat_map(|t| t.packets.first())
            .all(|p| p.time > 1.);
        layout.origin = (layout.damaged && missing_start).then_some(0.);
        layout
            .tracks
            .iter()
            .any(|t| !t.packets.is_empty())
            .then_some(layout)
    }
}
fn apply_delays(layout: &mut Layout, states: &[State]) {
    for (t, s) in layout.tracks.iter_mut().zip(states) {
        t.skip = s.delay;
        // The Opus header repeats the delay for files without the element.
        if t.codec == Codec::Opus && s.delay == 0. {
            t.skip = t
                .private
                .get(10..12)
                .map_or(0., |b| u16::from_le_bytes([b[0], b[1]]) as f64 / 48000.);
            for p in &mut t.packets {
                p.time -= t.skip
            }
        }
    }
}
fn top_level(id: usize) -> bool {
    matches!(
        id,
        SEGMENT | CLUSTER | 0x114d9b74 | 0x1c53bb6b | 0xec | 0xbf
    ) || metadata(id)
}
fn metadata(id: usize) -> bool {
    matches!(
        id,
        0x1a45dfa3 | 0x1549a966 | 0x1654ae6b | 0x1941a469 | 0x1043a770 | 0x1254c367
    )
}

impl Reader {
    /// Look for a cluster with a time or another expected child near its start.
    fn recover(&mut self, input: &mut Input) -> bool {
        self.layout.damaged = true;
        self.gaps += 1;
        let next = input.find(self.pos + 1, self.end, 32, |b| {
            b.starts_with(&[0x1f, 0x43, 0xb6, 0x75])
                && b.len() >= 14
                && (5..14).any(|i| matches!(b[i], 0xe7 | 0xec | 0xbf | 0xab))
        });
        if let Some(next) = next {
            self.pos = next;
        }
        next.is_some()
    }

    fn segment(&mut self, body: u64, stop: Option<u64>) {
        self.pos = body;
        self.base = body;
        if let Some(stop) = stop {
            self.layout.truncated(self.end, stop)
        }
    }

    fn metadata(&mut self, input: &mut Input, id: usize, range: Range<u64>) -> Option<()> {
        self.pos = range.end;
        let n = range.end.saturating_sub(range.start) as usize;
        if range.end > self.end || !metadata(id) || n > 64 << 20 {
            return Some(());
        }
        let data = input.get(range.start, n)?;
        match id {
            0x1a45dfa3 if element(data, 0x4282) == Some(b"webm") => self.layout.format = "WebM",
            0x1549a966 => self.info(data),
            0x1654ae6b => self.tracks(data),
            0x1941a469 => fonts(&mut self.layout, data),
            0x1043a770 => self.layout.chapters = chapters::mkv(data).unwrap_or_default(),
            0x1254c367 => tags(&mut self.layout, data),
            _ => (),
        }
        Some(())
    }
    fn info(&mut self, data: &[u8]) {
        let layout = &mut self.layout;
        if let Some(v) = element(data, 0x2ad7b1).and_then(uint) {
            self.scale = v as f64 / 1e9
        }
        if let Some(d) = element(data, 0x4489).and_then(float) {
            layout.duration = d * self.scale
        }
        for (key, name) in [
            (0x7ba9, "Title"),
            (0x5741, "Writing application"),
            (0x4d80, "Multiplexer"),
        ] {
            if let Some(v) = element(data, key) {
                layout.tag(name, string(v))
            }
        }
    }
    fn tracks(&mut self, data: &[u8]) {
        if !self.layout.tracks.is_empty() && !self.states.is_empty() {
            return;
        }
        let layout = &mut self.layout;
        for (_, track) in elements(data).filter(|x| x.0 == 0xae) {
            if let Some((mut t, s)) = describe(track) {
                t.id = layout.tracks.len();
                layout.tracks.push(t);
                self.states.push(s)
            }
        }
    }
}

fn fonts(layout: &mut Layout, data: &[u8]) {
    for (_, entry) in elements(data).filter(|v| v.0 == 0x61a7).take(64) {
        if let Some(font) = element(entry, 0x465c)
            && font.len() <= 4 << 20
            && layout.fonts.len() < 8
            && (font.starts_with(&[0, 1, 0, 0]) || font.starts_with(b"OTTO"))
        {
            layout.fonts.push(font.to_vec())
        }
    }
}

impl Walk for Reader {
    /// Read one top-level element, stopping at the first unavailable header.
    fn step(&mut self, input: &mut Input) -> Option<bool> {
        if self.pos >= self.end {
            return Some(false);
        }
        index::active()?;
        let Some((id, body, stop)) = header(input, self.pos).filter(|h| top_level(h.0)) else {
            return Some(self.recover(input));
        };
        match (id, stop) {
            (SEGMENT, _) => self.segment(body, stop),
            (CLUSTER, _) => self.cluster(input, body..stop.unwrap_or(self.end))?,
            (_, Some(end)) => self.metadata(input, id, body..end)?,
            _ => return Some(false),
        }
        Some(true)
    }
    fn last(&self) -> f64 {
        self.last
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
}
/// What an undamaged file tells before its first cluster and in its cues, so
/// that reading can begin anywhere.
pub(crate) struct Head {
    start: Reader,
    /// Times and clusters of key pictures.
    cues: Vec<(f64, u64)>,
}
impl Head {
    fn before_cluster(input: &mut Input) -> Option<(Reader, u64)> {
        let mut start = Reader::new(input);
        let mut place = None;
        loop {
            let (id, body, stop) = header(input, start.pos)?;
            match id {
                CLUSTER => break,
                0x1c53bb6b => place = Some(start.pos),
                0x114d9b74 if place.is_none() => {
                    let n = stop?.checked_sub(body).filter(|&n| n < 1 << 16)?;
                    let list = input.get(body, n as usize)?.to_vec();
                    let mut entries = elements(&list).filter(|e| e.0 == 0x4dbb);
                    let cues = entries.find(|e| element(e.1, 0x53ab) == Some(b"\x1c\x53\xbb\x6b"));
                    let offset = cues.and_then(|e| element(e.1, 0x53ac)).and_then(uint);
                    place = offset.and_then(|v| start.base.checked_add(v))
                }
                _ => (),
            }
            if !start.step(input)? {
                return None;
            }
        }
        Some((start, place?))
    }

    pub fn read(input: &mut Input) -> Option<Self> {
        let (start, place) = Self::before_cluster(input)?;
        let (id, body, stop) = header(input, place)?;
        let n = stop?.checked_sub(body).filter(|&n| n < 32 << 20)?;
        // Nothing lasts longer than a month.
        let sane = start.layout.duration > 0. && start.layout.duration < 3e6;
        if id != 0x1c53bb6b || start.layout.damaged || !sane {
            return None;
        }
        let video = start.layout.tracks.iter().position(|t| t.codec.video())?;
        let track = start.states[video].id as u64;
        let data = input.get(body, n as usize)?.to_vec();
        let mut cues = vec![];
        for (_, point) in elements(&data).filter(|e| e.0 == 0xbb) {
            let time = element(point, 0xb3).and_then(uint)? as f64 * start.scale;
            for (_, at) in elements(point).filter(|e| e.0 == 0xb7) {
                let value = |key| element(at, key).and_then(uint);
                let pos = start.base.checked_add(value(0xf1)?)?;
                if value(0xf7) == Some(track) && pos >= start.pos && pos < input.len {
                    cues.push((time, pos))
                }
            }
        }
        cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!cues.is_empty()).then_some(Self { start, cues })
    }
    /// Reads from the first cluster on.
    pub fn first(&self) -> Reader {
        self.start.clone()
    }
}
impl Index for Head {
    fn from(&self, _: &mut Input, time: f64) -> Option<(Box<dyn Walk>, bool)> {
        let n = self.cues.partition_point(|c| c.0 <= time);
        let place = self.cues[..n].last().map_or(0, |c| c.1);
        let mut reader = self.first();
        let inside = place > reader.pos;
        reader.pos = reader.pos.max(place);
        Some((Box::new(reader), inside))
    }
    fn end(&self) -> f64 {
        self.start.layout.duration
    }
}
pub fn parse(input: &mut Input) -> Option<Layout> {
    let mut reader = Reader::new(input);
    while reader.step(input)? {}
    reader.finish()
}
fn tags(layout: &mut Layout, data: &[u8]) {
    for (_, tag) in elements(data).filter(|v| v.0 == 0x7373) {
        for (_, item) in elements(tag).filter(|v| v.0 == 0x67c8) {
            let (Some(key), Some(value)) = (element(item, 0x45a3), element(item, 0x4487)) else {
                continue;
            };
            let name = match &string(key).to_ascii_uppercase()[..] {
                "ENCODER" => "Encoder",
                "ENCODER_OPTIONS" | "ENCODER_SETTINGS" | "ENCODER_PARAMS" => "Encoder settings",
                "TITLE" => "Title",
                "ARTIST" => "Artist",
                "COMMENT" => "Comment",
                "DATE_RELEASED" | "DATE_RECORDED" => "Date",
                _ => continue,
            };
            layout.tag(name, string(value))
        }
    }
}
#[test]
fn lace_boundaries() {
    let bytes = [2, 255, 1, 3];
    let mut data = bytes.to_vec();
    data.resize(4 + 256 + 3 + 5, 0);
    assert_eq!(lace(&data, 2).unwrap(), (4, vec![256, 3, 5]));
    assert_eq!(lace(&[1, 0, 0, 0, 0], 4).unwrap(), (1, vec![2, 2]));
    assert!(lace(&[1, 0, 0, 0], 4).is_none());
    // Signed differences between sizes.
    let mut data = vec![2, 0x82, 0xc0];
    data.resize(3 + 9, 0);
    assert_eq!(lace(&data, 6).unwrap(), (3, vec![2, 3, 4]));
    assert!(lace(&[2, 200, 200, 1], 2).is_none());
}

#[cfg(test)]
mod tests;
