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
            let lead = recent >= 2 || closed[i];
            keys.push(if lead { key } else { previous });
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
// The sliding window carries a start code and its four payload bytes across
// reads. A pending header belongs to the next picture, even across a group.
#[derive(Default)]
struct Scanner {
    window: u64,
    offset: u64,
    lead: Option<u64>,
    sequence: Option<u64>,
    progressive: bool,
    closed: Vec<bool>,
    shut: bool,
    end: Option<u64>,
    entries: Vec<Entry>,
    headers: Vec<(u64, usize)>,
}

impl Scanner {
    fn consume(&mut self, bytes: &[u8]) -> Option<()> {
        for &byte in bytes {
            self.window = self.window << 8 | byte as u64;
            self.offset += 1;
            if self.window >> 40 == 1 {
                let payload = (self.window as u32).to_be_bytes();
                self.code((self.window >> 32) as u8, self.offset - 8, payload)?;
            }
        }
        Some(())
    }

    fn code(&mut self, code: u8, start: u64, b: [u8; 4]) -> Option<()> {
        match code {
            0xb3 => {
                self.lead.get_or_insert(start);
                self.sequence = Some(start);
                self.progressive = true;
            }
            0xb8 => {
                self.lead.get_or_insert(start);
                self.shut = b[3] & 64 != 0;
            }
            0xb7 => self.end = Some(start),
            0 => self.picture(start, (b[1] >> 3 & 7) as usize)?,
            0xb5 if b[0] >> 4 == 1 && self.sequence.is_some() => {
                self.progressive = b[1] & 8 != 0;
            }
            0xb5 if b[0] >> 4 == 8 && !self.entries.is_empty() => {
                self.coding_extension(b)?;
            }
            _ => (),
        }
        Some(())
    }

    fn picture(&mut self, start: u64, kind: usize) -> Option<()> {
        let at = self.lead.take().unwrap_or(start);
        if let Some(p) = self.sequence.take() {
            self.headers.push((p, (start - p) as usize));
        }
        if self.entries.len() >= 16_000_000 {
            return None;
        }
        // Nothing can be decoded before the first header.
        if self.headers.is_empty() || !(1..=3).contains(&kind) {
            return Some(());
        }
        if let Some(e) = self.entries.last_mut()
            && e.len == 0
        {
            e.len = (at - e.pos) as usize;
        }
        self.entries.push(Entry {
            pos: at,
            len: 0,
            kind,
            header: self.headers.len() - 1,
            key: 0,
            fields: FRAME,
            ticks: 2,
        });
        self.closed.push(self.shut);
        Some(())
    }

    fn coding_extension(&mut self, b: [u8; 4]) -> Option<()> {
        let n = self.entries.len();
        let structure = (b[2] & 3) as usize;
        let e = self.entries.last_mut()?;
        e.fields = structure;
        if b[3] & 2 != 0 {
            e.ticks = match (self.progressive, b[3] & 128 != 0) {
                (true, true) => 6,
                (true, false) => 4,
                _ => 3,
            }
        }
        // Two fields of opposite parity form one entry.
        let bidirectional = e.kind == 3;
        if n > 1
            && structure != 0
            && self.entries[n - 2].fields == FRAME - structure
            && (self.entries[n - 2].kind == 3) == bidirectional
        {
            self.entries.pop();
            self.closed.pop();
            let e = self.entries.last_mut()?;
            e.fields = FRAME;
            e.len = 0;
        }
        Some(())
    }

    fn finish(mut self) -> Option<Indexed> {
        // Flush start codes at the very end without counting the padding.
        let total = self.offset;
        self.consume(&[0xff; 8])?;
        let e = self.entries.last_mut()?;
        let end = self.end.filter(|&p| p > e.pos).unwrap_or(total);
        e.len = (end - e.pos) as usize;
        // Streams without intra pictures refresh gradually.
        let first = self.entries.iter().position(|e| e.kind == 1)?;
        self.entries.drain(..first);
        self.closed.drain(..first);
        let kinds: Vec<_> = self.entries.iter().map(|e| e.kind).collect();
        let (keys, order) = arrange(&kinds, &self.closed);
        for (e, key) in self.entries.iter_mut().zip(keys) {
            e.key = key;
        }
        Some(Indexed {
            decoder: Decoder::default(),
            varied: self.entries.iter().any(|e| e.ticks != 2),
            entries: self.entries,
            headers: self.headers,
            order,
            next: 0,
            held: [None, None],
        })
    }
}

impl Indexed {
    pub(crate) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut scan = Scanner {
            window: u64::MAX,
            progressive: true,
            ..Scanner::default()
        };
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            crate::index::active()?;
            let n = reader.read(&mut buf).ok()?;
            if n == 0 {
                return scan.finish();
            }
            scan.consume(&buf[..n])?;
        }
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
        if goal < self.next || self.next < key {
            self.decoder.reset();
            self.held = [None, None];
            self.next = key;
        }
        self.decode_until(reader, m, goal)
    }
    fn decode_until<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        goal: usize,
    ) -> Option<()> {
        loop {
            crate::index::active()?;
            let i = self.next;
            let e = &self.entries[i];
            self.next += 1;
            if e.kind == 3 && i != goal {
                continue;
            }
            let picture = self.decode_entry(reader, m, i)?;
            if i == goal {
                self.decoder.present(m, &picture)?;
                if self.varied && m.timeline.start(usize::MAX, m.fps).is_finite() {
                    m.timeline = self.timeline(m.fps)?
                }
                return Some(());
            }
        }
    }
    fn decode_entry<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        i: usize,
    ) -> Option<Arc<Picture>> {
        let e = &self.entries[i];
        let start = self.held.iter().all(Option::is_none);
        if start {
            let (pos, len) = self.headers[e.header];
            let data = read(reader, pos, len)?;
            // Only headers: there is nothing to show yet.
            let _ = self.decoder.unit(m, &data);
        }
        let data = read(reader, e.pos, e.len)?;
        let reference = e.kind != 3;
        let picture = self.decode_picture(m, &data)?;
        if reference {
            self.held.swap(0, 1);
            self.held[1] = Some((i, picture.clone()));
        }
        Some(picture)
    }
    fn decode_picture(&mut self, m: &mut Media, data: &[u8]) -> Option<Arc<Picture>> {
        let before = self.decoder.concealed;
        let ok = self.decoder.unit(m, data).is_some();
        let damaged = !ok || self.decoder.concealed > before;
        if damaged {
            m.recovered += 1
        }
        if ok {
            self.decoder.last.clone()
        } else if m.recovery {
            self.held.iter().flatten().next_back().map(|h| h.1.clone())
        } else {
            None
        }
    }
}
fn read<R: Read + Seek>(reader: &mut R, pos: u64, len: usize) -> Option<Vec<u8>> {
    if len > 64 << 20 {
        return None;
    }
    let mut data = vec![0; len];
    reader.seek(SeekFrom::Start(pos)).ok()?;
    reader.read_exact(&mut data).ok()?;
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const HEADER: [u8; 8] = [0, 0, 1, 0xb3, 0xff, 0xff, 0xff, 0xff];
    const INTRA: [u8; 8] = [0, 0, 1, 0, 0, 8, 0xff, 0xff];
    const PREDICTED: [u8; 8] = [0, 0, 1, 0, 0, 16, 0xff, 0xff];

    #[test]
    fn split_prefix_and_short_end_code_use_file_offsets() {
        let start = 256 * 1024 - 2;
        let mut bytes = vec![0xff; start];
        bytes.extend(HEADER);
        bytes.extend(INTRA);
        bytes.extend([0, 0, 1, 0xb7]);
        let index = Indexed::scan(&mut Cursor::new(bytes)).unwrap();
        assert_eq!(index.headers, [(start as u64, 8)]);
        assert_eq!(index.entries[0].pos, start as u64);
        assert_eq!(index.entries[0].len, 16);
        assert_eq!(index.count(), 1);
    }

    #[test]
    fn opposite_fields_share_one_entry_and_keep_the_first_timing() {
        let first = [0, 0, 1, 0xb5, 0x80, 0, 1, 0x82];
        let second = [0, 0, 1, 0xb5, 0x80, 0, 2, 0];
        let data = [HEADER, INTRA, first, PREDICTED, second].concat();
        let index = Indexed::scan(&mut Cursor::new(data)).unwrap();
        assert_eq!(index.count(), 1);
        assert_eq!(index.entries[0].fields, FRAME);
        assert_eq!(index.entries[0].len, 40);
        assert_eq!(index.entries[0].ticks, 6);
        assert!(index.varied);
    }

    #[test]
    fn picture_before_a_sequence_is_ignored_and_intra_is_required() {
        let incomplete = [INTRA, HEADER, PREDICTED].concat();
        assert!(Indexed::scan(&mut Cursor::new(incomplete)).is_none());
        let data = [INTRA, HEADER, PREDICTED, INTRA].concat();
        let index = Indexed::scan(&mut Cursor::new(data)).unwrap();
        assert_eq!(index.order, [0]);
        assert_eq!(index.entries[0].pos, 24);
        assert_eq!(index.headers, [(8, 8)]);
    }
}
