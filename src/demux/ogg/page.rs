//! Reassemble packets across page boundaries and handle gaps and chained streams.
use super::*;
impl Reader {
    fn recover(&mut self, input: &mut Input) {
        self.layout.damaged |= self.pos > 0;
        let end = input.len;
        self.pos = input
            .find(self.pos + 1, end, 4, |b| b.starts_with(b"OggS"))
            .unwrap_or(end);
    }
    pub(super) fn page(&mut self, input: &mut Input) -> Option<()> {
        let Some(page) = read(input, self.pos) else {
            self.recover(input);
            return Some(());
        };
        let offset = 27 + page[26] as usize;
        let body = self.pos + offset as u64;
        self.pos += page.len() as u64;
        let id = le(&page, 14)?;
        let first = page[5] & 2 != 0;
        if first {
            self.begin(id, &page[offset..]);
        }
        let Some(s) = self.states.iter_mut().rev().find(|s| s.serial == id) else {
            return Some(());
        };
        s.sequence(le(&page, 18)?, &mut self.layout);
        let mut stream = Stream {
            state: s,
            layout: &mut self.layout,
            total: &mut self.total,
            chained: self.chained,
        };
        let fresh = stream.packets(input, &page, offset, body)?;
        s.complete(&page, &mut self.layout, fresh)?;
        self.link(first);
        Some(())
    }
    fn begin(&mut self, id: usize, head: &[u8]) {
        let states = &mut self.states;
        if !states.iter().any(|s| s.serial == id && !s.closed) {
            self.chained |= self.begun;
            if states.len() < 256 {
                let mut s = State::new(head);
                s.serial = id;
                s.first = (states.len() as u64) << 40;
                states.push(s)
            }
        }
    }
    fn link(&mut self, first: bool) {
        let Self {
            layout,
            states,
            begun,
            chained,
            joint,
            ..
        } = self;
        if !first {
            *begun = true;
            *joint = None
        } else if *chained {
            // A chain begins where everything before it ended.
            let end = layout
                .tracks
                .iter()
                .flat_map(|t| t.packets.last().map(|p| (t, p)));
            let end = end.map(|(t, p)| (p.time + p.length as f64).min(t.end));
            let end = end.filter(|e| e.is_finite()).fold(0., f64::max);
            let end = *joint.get_or_insert(end);
            for t in &mut layout.tracks {
                t.end = f64::INFINITY
            }
            for s in states.iter_mut().filter(|s| s.heads.len() < s.need) {
                s.offset = end
            }
        }
    }
}
struct Stream<'a> {
    state: &'a mut State,
    layout: &'a mut Layout,
    total: &'a mut usize,
    chained: bool,
}
impl Stream<'_> {
    fn join_page(&mut self, page: &[u8], offset: usize, body: u64) -> (u64, bool, u64) {
        let base = self
            .state
            .chunks
            .last()
            .map_or(self.state.first, |c| c.0 + c.2 as u64);
        self.state
            .chunks
            .push((base, body, (page.len() - offset) as u32));
        // The first packet continues one whose beginning was lost.
        let orphan = page[5] & 1 != 0 && self.state.open.is_none();
        let start = if page[5] & 1 != 0 {
            self.state.open
        } else {
            None
        }
        .unwrap_or(base);
        self.state.open = None;

        (base, orphan, start)
    }
    fn packets(
        &mut self,
        input: &mut Input,
        page: &[u8],
        offset: usize,
        body: u64,
    ) -> Option<bool> {
        let (mut base, mut orphan, mut start) = self.join_page(page, offset, body);
        let mut fresh = false;
        for (k, &v) in page[27..offset].iter().enumerate() {
            base += v as u64;
            if v == 255 {
                if k + 28 == offset && !orphan {
                    self.state.open = Some(start)
                }
                continue;
            }
            let n = (base - start) as usize;
            let at = std::mem::replace(&mut start, base);
            if std::mem::take(&mut orphan) || n > 64 << 20 {
                continue;
            }

            fresh |= self.packet(input, at, n)?;
        }
        Some(fresh)
    }
    fn packet(&mut self, input: &mut Input, at: u64, n: usize) -> Option<bool> {
        let s = &mut *self.state;
        if s.heads.len() < s.need {
            let head = s.load(input, at, n)?;
            s.heads.push(head);

            if s.heads.len() == s.need {
                s.register(self.layout, self.chained);
            }
            return Some(false);
        }
        let Some(i) = s.track else { return Some(false) };
        *self.total += 1;
        if *self.total > COUNT {
            return None;
        }
        let head = s.load(input, at, n.min(16))?;
        let t = &mut self.layout.tracks[i];

        if s.skip(&head, n) {
            return Some(false);
        }
        s.record(t, &head, at, n);
        Some(true)
    }
}
impl State {
    fn load(&mut self, input: &mut Input, at: u64, n: usize) -> Option<Vec<u8>> {
        let chunks = &mut self.chunks;
        let joined = Joined::Chunks(std::mem::take(chunks));
        let data = joined.read(input, at, n);
        if let Joined::Chunks(c) = joined {
            *chunks = c
        }
        data
    }
    fn sequence(&mut self, sequence: usize, layout: &mut Layout) {
        if self.sequence != Some(sequence) && !std::mem::take(&mut self.entered) {
            self.open = None;
            self.broken = !self.heads.is_empty();
            if self.broken && self.heads.len() == self.need {
                // What came before the gap gets its times from there.
                if let Some(i) = self.track {
                    self.place(&mut layout.tracks[i], None, false)
                }
                self.clock = None;
                self.before = 0;
                layout.damaged = true
            }
        }
        self.sequence = Some(sequence.wrapping_add(1) & 0xffff_ffff);
    }
    fn register(&mut self, layout: &mut Layout, chained: bool) {
        let Some(mut t) = self.describe(layout) else {
            self.need = 0;
            return;
        };
        // A chain goes on with the same kind of stream.
        let old = |o: &Track| o.codec == t.codec && (t.codec.video() || o.private == t.private);
        if !chained {
            self.track = Some(layout.tracks.len());
            t.id = self.serial;
            layout.tracks.push(t)
        } else if let Some(i) = layout.tracks.iter().position(old) {
            let o = &mut layout.tracks[i];
            if o.private != t.private {
                o.changes.push((o.packets.len(), t.private))
            }
            self.track = Some(i);
            self.pending = o.packets.len()
        } else {
            layout.damaged = true
        }
    }
    fn skip(&self, head: &[u8], n: usize) -> bool {
        let skip = match (&self.kind, head.first()) {
            (Kind::Theora(..), Some(b)) => b & 128 != 0,
            (Kind::Vp8, _) => head.starts_with(b"OVP80"),
            (Kind::Flac, b) => b != Some(&255),
            (Kind::Vorbis(_), b) => b.is_none_or(|b| b & 1 != 0),
            (Kind::Other, _) | (_, None) => true,
            (Kind::Old(_) | Kind::Text, Some(b)) => b & 1 != 0,
            _ => false,
        };
        // A packet without data repeats the last picture.
        skip && !(n == 0 && matches!(self.kind, Kind::Theora(..)))
    }
    fn record(&mut self, t: &mut Track, head: &[u8], at: u64, n: usize) {
        let mut p = Packet::new(at, n, f64::NAN);
        p.first = head.first().copied().unwrap_or(0);
        p.broken = std::mem::take(&mut self.broken);
        p.key = t.codec.audio() || t.codec.intra();
        let mut units = 0;
        match self.kind {
            Kind::Theora(..) => p.key = theora::key(head, false),
            Kind::Vp8 => p.key = p.first & 1 == 0,
            Kind::Old(_) | Kind::Text => {
                // A byte of flags and the length of the packet precede it.
                let k = (p.first >> 6 | (p.first & 2) << 1) as usize;
                p.key |= p.first & 8 != 0;
                let len = head.get(1..1 + k).unwrap_or_default();
                units = len.iter().rev().fold(0, |n, &v| n << 8 | v as i64);
                p.pos += 1 + k as u64;
                p.size = p.size.saturating_sub(1 + k as u32)
            }
            _ => (),
        }
        if units == 0 {
            units = self.length(t, head)
        }
        p.length = (units as f64 / self.rate) as f32;
        t.packets.push(p)
    }
    fn complete(&mut self, page: &[u8], layout: &mut Layout, fresh: bool) -> Option<()> {
        let granule = i64::from_le_bytes(page[6..14].try_into().ok()?);
        let last = page[5] & 4 != 0;
        self.closed |= last;
        if let Some(i) = self.track
            && self.heads.len() == self.need
        {
            let t = &mut layout.tracks[i];
            let end = self.position(t, granule);
            if fresh && granule >= 0 {
                self.place(t, Some(end), last)
            }
            if last {
                self.place(t, None, false)
            }
        }
        Some(())
    }
    fn position(&self, t: &Track, granule: i64) -> i64 {
        let end = match self.kind {
            Kind::Theora(shift, early) => {
                (granule >> shift) + (granule & ((1 << shift) - 1)) + early as i64
            }
            Kind::Vp8 => granule >> 32,
            _ => granule,
        };
        // Old files number the packet that begins, new ones what ended.
        match self.kind {
            Kind::Old(true) => end + 1,
            Kind::Old(false) | Kind::Text => {
                end + t.packets[self.pending..]
                    .last()
                    .map_or(0, |p| (p.length as f64 * self.rate) as i64)
            }
            _ => end,
        }
    }
}
