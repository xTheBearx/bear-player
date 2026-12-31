//! Recover cluster boundaries and turn Matroska blocks into timed packets and cues.
use super::*;
/// Elements inside a cluster.
fn child(id: usize) -> bool {
    matches!(
        id,
        0xe7 | 0xa3 | 0xa0 | 0xab | 0xa7 | 0xec | 0xbf | 0x5854 | 0xaf
    )
}
/// The next block after damage inside a cluster.
fn resume(input: &mut Input, mut from: u64, limit: u64) -> Option<u64> {
    loop {
        index::active()?;
        let p = input.find(from, limit, 16, |b| {
            // A block, or a group which begins with one.
            b[0] == 0xa3 && b.len() > 12
                || b[0] == 0xa0 && b[1..].iter().take(9).any(|&v| v == 0xa1)
                || b.starts_with(&[0x1f, 0x43, 0xb6, 0x75])
        })?;
        if input.peek(p, 1) == [0x1f] {
            return Some(p);
        }
        if let Some((_, _, Some(e))) = header(input, p)
            && e <= limit
            && (e == limit || header(input, e).is_some_and(|h| child(h.0)))
        {
            return Some(p);
        }
        from = p + 1
    }
}
struct Cluster {
    at: u64,
    limit: u64,
    whole: bool,
    clock: f64,
}
impl Cluster {
    fn new(range: Range<u64>, end: u64) -> Self {
        Self {
            at: range.start,
            limit: range.end.min(end),
            whole: range.end <= end,
            clock: 0.,
        }
    }

    fn child(&self, input: &mut Input) -> Option<(usize, u64, Option<u64>)> {
        let (id, start, end) = header(input, self.at)?;
        // A level-one element ends a cluster whose length is unknown.
        if matches!(
            id,
            CLUSTER | 0x1c53bb6b | 0x1254c367 | 0x1941a469 | 0x1043a770 | 0x114d9b74
        ) {
            return None;
        }
        let stop = end.filter(|&e| {
            e <= self.limit
                && (child(id) || e == self.limit || header(input, e).is_some_and(|h| child(h.0)))
        });
        Some((id, start, stop))
    }

    fn resync(&mut self, input: &mut Input, reader: &mut Reader) -> bool {
        reader.gaps += 1;
        if self.whole
            && let Some(next) = resume(input, self.at + 1, self.limit)
        {
            reader.layout.damaged = true;
            self.at = next;
            return true;
        }
        if self.limit < reader.end || !self.whole {
            reader.layout.damaged = true;
        }
        reader.pos = if self.limit == reader.end {
            reader.end
        } else {
            self.at + 1
        };
        false
    }
}

impl Reader {
    pub(super) fn cluster(&mut self, input: &mut Input, range: Range<u64>) -> Option<()> {
        self.clusters += 1;
        let mut c = Cluster::new(range, self.end);
        self.pos = c.limit;
        while c.at < c.limit {
            let Some((id, start, end)) = c.child(input) else {
                self.pos = c.at;
                break;
            };
            let Some(end) = end else {
                if c.resync(input, self) {
                    continue;
                }
                break;
            };
            c.at = end;
            if id == 0xe7 {
                if let Some(v) = input
                    .get(start, (end - start).min(9) as usize)
                    .and_then(uint)
                {
                    c.clock = v as f64;
                }
            } else if let Some(block) = Block::read(input, id, start..end, c.clock) {
                self.record(input, block)?;
            }
        }
        Some(())
    }

    fn record(&mut self, input: &mut Input, block: Block) -> Option<()> {
        let Some(i) = self.track(input, &block)? else {
            self.total += 1;
            return Some(());
        };
        let time = block.ticks * self.scale;
        let state = &mut self.states[i];
        let broken = std::mem::replace(&mut state.gaps, self.gaps) != self.gaps;
        self.last = self.last.max(time);
        self.total += 1;
        if self.total > COUNT {
            return None;
        }
        let t = &mut self.layout.tracks[i];
        let mut target = Target {
            track: t,
            state,
            time,
            broken,
            scale: self.scale,
        };
        if target.track.codec.text() {
            target.text(input, &block, &mut self.budget)?;
        } else if !target.packets(input, &block)? {
            self.layout.damaged = true;
        }
        Some(())
    }

    /// Unknown tracks may be recovered where the track list was lost.
    fn track(&mut self, input: &mut Input, block: &Block) -> Option<Option<usize>> {
        let number = block.number;
        if let Some(i) = self.states.iter().position(|s| s.id == number) {
            return Some(Some(i));
        }
        if self.lost.contains(&number) {
            return Some(None);
        }
        let first = input.get(block.data, block.size)?;
        if let Some(t) = guess(first).filter(|_| block.flags & 6 == 0) {
            let i = self.states.len();
            self.layout.tracks.push(t);
            self.layout.damaged = true;
            self.states.push(State {
                id: number,
                ..State::default()
            });
            return Some(Some(i));
        }
        if self.lost.len() >= 64 || self.total >= 4096 {
            self.lost.insert(number);
        }
        Some(None)
    }
}

#[derive(Default)]
struct Group {
    key: Option<bool>,
    length: Option<u64>,
    padding: f64,
}
impl Group {
    fn read(&mut self, input: &mut Input, range: Range<u64>) -> Option<Range<u64>> {
        let mut cur = range.start;
        let mut block = None;
        self.key = Some(true);
        while cur < range.end {
            let Some((id, a, Some(b))) = header(input, cur) else {
                break;
            };
            let mut value = || {
                let n = b.saturating_sub(a) as usize;
                input.get(a, n.min(8)).map(number)
            };
            match id {
                0xa1 => block = Some(a..b.min(range.end)),
                0xfb => self.key = Some(false),
                0x9b => self.length = value(),
                0x75a2 => {
                    let n = (b - a).clamp(1, 8) as u32;
                    let shift = 64 - 8 * n;
                    let v = value().unwrap_or(0) << shift;
                    self.padding = ((v as i64) >> shift) as f64 * 1e-9;
                }
                _ => (),
            }
            cur = b.max(cur + 1);
        }
        block
    }
}

struct Block {
    group: Group,
    number: usize,
    ticks: f64,
    flags: u8,
    data: u64,
    size: usize,
}
impl Block {
    fn lacing(&self, bytes: Option<&[u8]>) -> Option<(usize, Vec<usize>)> {
        match bytes {
            Some(bytes) => lace(bytes, self.flags & 6),
            None => Some((0, vec![self.size])),
        }
    }

    fn read(input: &mut Input, id: usize, range: Range<u64>, clock: f64) -> Option<Self> {
        let mut group = Group::default();
        let range = match id {
            0xa0 => group.read(input, range)?,
            0xa3 => range,
            _ => return None,
        };
        let n = range.end.checked_sub(range.start)? as usize;
        let head = input.peek(range.start, n.min(64));
        let mut b = head;
        let number = vint(&mut b, false)?;
        if b.len() < 4 {
            return None;
        }
        let ticks = clock + i16::from_be_bytes([b[0], b[1]]) as f64;
        let data = range.start + (head.len() - b.len() + 3) as u64;
        Some(Self {
            group,
            number,
            ticks,
            flags: b[2],
            data,
            size: (range.end - data) as usize,
        })
    }
}

/// The track-specific timing and discontinuity state for a single block.
struct Target<'a> {
    track: &'a mut Track,
    state: &'a State,
    time: f64,
    broken: bool,
    scale: f64,
}
impl Target<'_> {
    fn text(&mut self, input: &mut Input, block: &Block, budget: &mut usize) -> Option<()> {
        if block.size > *budget {
            return Some(());
        }
        *budget -= block.size;
        let data = input.get(block.data, block.size)?;
        let expanded;
        let bytes = if self.state.zipped {
            let Some(v) = crate::inflate::expand(data, 1 << 20) else {
                return Some(());
            };
            expanded = v;
            &expanded[..]
        } else {
            data
        };
        let value = String::from_utf8_lossy(bytes);
        let length = block
            .group
            .length
            .map_or(self.state.step.max(2.), |v| v as f64 * self.scale);
        if let Some(v) = cue(
            &value,
            self.track.codec == Codec::Script,
            &self.state.styles,
        ) {
            self.track.cues.push((self.time, self.time + length, v));
        }
        Some(())
    }

    /// A malformed lace damages the file. A read error aborts the walk.
    fn packets(&mut self, input: &mut Input, block: &Block) -> Option<bool> {
        let bytes = if block.flags & 6 == 0 {
            None
        } else {
            Some(input.get(block.data, block.size)?)
        };
        let Some((skip, sizes)) = block.lacing(bytes) else {
            return Some(false);
        };
        let count = sizes.len();
        let mut at = block.data + skip as u64;
        for (k, n) in sizes.into_iter().enumerate() {
            let time = if k == 0 {
                self.time - self.state.delay
            } else {
                f64::NAN
            };
            let mut p = Packet::new(at, n, time);
            p.broken = self.broken && k == 0;
            let head = input.peek(at, n.min(16));
            self.describe(&mut p, block, head);
            if k + 1 == count {
                p.length = (p.length as f64 - block.group.padding).max(0.) as f32;
            }
            at += n as u64;
            self.track.packets.push(p);
        }
        Some(true)
    }

    fn describe(&self, p: &mut Packet, block: &Block, head: &[u8]) {
        let codec = &self.track.codec;
        p.key = block.group.key.unwrap_or(block.flags & 128 != 0) || codec.intra();
        p.hidden = block.flags & 8 != 0 && codec.video();
        if self.state.step > 0. {
            p.length = self.state.step as f32;
        } else if let Some(v) = block.group.length
            && codec.video()
        {
            p.length = (v as f64 * self.scale) as f32;
        }
        p.first = head.first().copied().unwrap_or(0);
        if codec.audio()
            && let Some(v) = frames::length(self.track, head)
        {
            p.length = v as f32;
        }
    }
}

fn cue(
    value: &str,
    script: bool,
    styles: &std::collections::HashMap<String, String>,
) -> Option<String> {
    if !script {
        return Some(value.to_owned());
    }
    let mut fields = value.splitn(9, ',');
    let name = fields.nth(2)?;
    let style = styles.get(name).map(String::as_str).unwrap_or("");
    Some(format!("{style}{}", fields.nth(5)?.replace(r"\N", "\n")))
}
