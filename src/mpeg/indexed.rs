//! Build and seek a display-order index for MPEG elementary streams.
use super::*;

// Random access to an elementary stream. Pictures are numbered in display
// order. Any intra picture is an entry point: the sequence header in force
// is read again before it.
use std::io::{Read, Seek, SeekFrom};
struct Entry {
    pos: u64,
    len: usize,
    kind: usize,
    /// Sequence header in force, and the entry point to start from.
    header: usize,
    key: usize,
    fields: usize,
    /// Display time in fields.
    ticks: usize,
}
pub(crate) struct Indexed {
    decoder: Decoder,
    entries: Vec<Entry>,
    headers: Vec<(u64, usize)>,
    /// Entries in display order.
    order: Vec<usize>,
    varied: bool,
    next: usize,
    /// Entries of the two references.
    held: [Option<(usize, Arc<Picture>)>; 2],
}
// From the types of pictures in decoding order and whether their groups are
// closed, find the entry point each needs and the display order.
pub(crate) fn arrange(kinds: &[usize], closed: &[bool]) -> (Vec<usize>, Vec<usize>) {
    let (mut keys, mut order) = (vec![], vec![]);
    let (mut key, mut previous) = (0, 0);
    let mut waiting = None;
    // References in total and since the last entry point.
    let (mut references, mut recent) = (0, 0);
    for (i, &kind) in kinds.iter().enumerate() {
        if kind == 3 {
            // Pictures shown before an entry point need the one before it.
            // Only closed groups can start with such pictures.
            keys.push(if recent >= 2 || closed[i] {
                key
            } else {
                previous
            });
            if references >= 2 || closed[i] {
                order.push(i)
            }
            continue;
        }
        if kind == 1 {
            previous = key;
            key = i;
            recent = 0
        }
        keys.push(key);
        recent += 1;
        references += 1;
        order.extend(waiting.replace(i));
    }
    order.extend(waiting);
    (keys, order)
}
impl Indexed {
    pub(crate) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut s = Self {
            decoder: Decoder::default(),
            entries: vec![],
            headers: vec![],
            order: vec![],
            varied: false,
            next: 0,
            held: [None, None],
        };
        let mut buf = vec![0u8; 256 * 1024];
        let mut window = u64::MAX;
        let mut offset = 0u64;
        // Start of the headers before the next picture, and whether they
        // include a sequence header.
        let mut lead: Option<u64> = None;
        let mut sequence = None;
        let mut progressive = true;
        let mut closed = vec![];
        let mut shut = false;
        let mut end = None;
        loop {
            crate::index::active()?;
            let n = reader.read(&mut buf).ok()?;
            // Codes at the very end still need to leave the window.
            let last = n == 0;
            let tail = [0xffu8; 8];
            for &byte in if last { &tail[..] } else { &buf[..n] } {
                window = window << 8 | byte as u64;
                offset += 1;
                if window >> 40 != 1 {
                    continue;
                }
                let start = offset - 8;
                let b = (window as u32).to_be_bytes();
                match (window >> 32) as u8 {
                    0xb3 => {
                        lead.get_or_insert(start);
                        sequence = Some(start);
                        progressive = true;
                    }
                    0xb8 => {
                        lead.get_or_insert(start);
                        shut = b[3] & 64 != 0
                    }
                    0xb7 => end = Some(start),
                    0 => {
                        let kind = (b[1] >> 3 & 7) as usize;
                        let at = lead.take().unwrap_or(start);
                        if let Some(p) = sequence.take() {
                            s.headers.push((p, (start - p) as usize))
                        }
                        if s.entries.len() >= 16_000_000 {
                            return None;
                        }
                        if s.headers.is_empty() || !(1..=3).contains(&kind) {
                            // Nothing can be decoded before the first header.
                            continue;
                        }
                        if let Some(e) = s.entries.last_mut()
                            && e.len == 0
                        {
                            e.len = (at - e.pos) as usize
                        }
                        s.entries.push(Entry {
                            pos: at,
                            len: 0,
                            kind,
                            header: s.headers.len() - 1,
                            key: 0,
                            fields: FRAME,
                            ticks: 2,
                        });
                        closed.push(shut);
                    }
                    0xb5 if b[0] >> 4 == 1 && sequence.is_some() => progressive = b[1] & 8 != 0,
                    0xb5 if b[0] >> 4 == 8 && !s.entries.is_empty() => {
                        let n = s.entries.len();
                        let structure = (b[2] & 3) as usize;
                        let e = s.entries.last_mut()?;
                        e.fields = structure;
                        if b[3] & 2 != 0 {
                            e.ticks = match (progressive, b[3] & 128 != 0) {
                                (true, true) => 6,
                                (true, false) => 4,
                                _ => 3,
                            }
                        }
                        // Two fields of opposite parity form one entry.
                        if n > 1
                            && structure != 0
                            && s.entries[n - 2].fields == FRAME - structure
                            && (s.entries[n - 2].kind == 3) == (s.entries[n - 1].kind == 3)
                        {
                            s.entries.pop();
                            closed.pop();
                            let e = s.entries.last_mut()?;
                            e.fields = FRAME;
                            e.len = 0;
                        }
                    }
                    _ => (),
                }
            }
            if last {
                break;
            }
        }
        let total = offset - 8;
        let e = s.entries.last_mut()?;
        e.len = (end.filter(|&p| p > e.pos).unwrap_or(total) - e.pos) as usize;
        // Streams without intra pictures refresh gradually.
        let first = s.entries.iter().position(|e| e.kind == 1)?;
        s.entries.drain(..first);
        closed.drain(..first);
        let kinds: Vec<_> = s.entries.iter().map(|e| e.kind).collect();
        let (keys, order) = arrange(&kinds, &closed);
        for (e, key) in s.entries.iter_mut().zip(keys) {
            e.key = key
        }
        s.order = order;
        s.varied = s.entries.iter().any(|e| e.ticks != 2);
        Some(s)
    }
    pub(crate) fn count(&self) -> usize {
        self.order.len()
    }
    fn timeline(&self, fps: f64) -> Option<Timeline> {
        let mut t = 0;
        let mut starts = Vec::with_capacity(self.order.len());
        for &i in &self.order {
            starts.push(t as f64 / 2. / fps);
            t += self.entries[i].ticks
        }
        let tail = self.entries[*self.order.last()?].ticks as f64 / 2. / fps;
        Timeline::ordered(starts, tail).map(|t| t.0)
    }
    pub(crate) fn load<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let goal = *self.order.get(n)?;
        m.frames.clear();
        if let Some((_, p)) = self.held.iter().flatten().find(|h| h.0 == goal) {
            let p = p.clone();
            return self.decoder.present(m, &p);
        }
        let key = self.entries[goal].key;
        let mut read = |pos: u64, len: usize| {
            if len > 64 << 20 {
                return None;
            }
            let mut data = vec![0; len];
            reader.seek(SeekFrom::Start(pos)).ok()?;
            reader.read_exact(&mut data).ok()?;
            Some(data)
        };
        if goal < self.next || self.next < key {
            self.decoder.reset();
            self.held = [None, None];
            self.next = key;
        }
        loop {
            crate::index::active()?;
            let i = self.next;
            let e = &self.entries[i];
            self.next += 1;
            if e.kind == 3 && i != goal {
                continue;
            }
            let start = self.held.iter().all(Option::is_none);
            if start {
                let (pos, len) = self.headers[e.header];
                let data = read(pos, len)?;
                // Only headers: there is nothing to show yet.
                let _ = self.decoder.unit(m, &data);
            }
            let data = read(e.pos, e.len)?;
            let before = self.decoder.concealed;
            let ok = self.decoder.unit(m, &data).is_some();
            let damaged = !ok || self.decoder.concealed > before;
            if damaged {
                m.recovered += 1
            }
            let picture = if ok {
                self.decoder.last.clone()?
            } else if m.recovery {
                // Repeat the latest picture.
                self.held.iter().flatten().last()?.1.clone()
            } else {
                return None;
            };
            if e.kind != 3 {
                self.held.swap(0, 1);
                self.held[1] = Some((i, picture.clone()));
            }
            if i == goal {
                self.decoder.present(m, &picture)?;
                if self.varied && m.timeline.start(usize::MAX, m.fps).is_finite() {
                    m.timeline = self.timeline(m.fps)?
                }
                return Some(());
            }
        }
    }
}
