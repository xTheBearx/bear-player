//! Seekable elementary stream and RCV access.

use super::*;
/// Random access to elementary streams and to RCV files, which store Simple
/// and Main profile with sizes in front of the pictures.
pub(crate) struct Indexed {
    decoder: Decoder,
    /// Position, size and type.
    entries: Entries,
    keys: Vec<usize>,
    order: Vec<usize>,
    next: usize,
    /// Entries of the two references and pictures to show for them.
    held: [Option<(usize, Decoder)>; 2],
    fps: f64,
}
/// Whether a file starts like either kind.
pub(crate) fn probe(h: &[u8]) -> bool {
    h.starts_with(&[0, 0, 1, 15])
        || h.len() >= 16
            && matches!(h[3], 0x85 | 0xc5)
            && (4..=32).contains(&word(h, 4).unwrap_or(0))
            && h[8] >> 6 < 2
}
fn word(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}
use std::io::{Read, Seek, SeekFrom};

type Entries = Vec<(u64, usize, usize)>;

/// Keep the start-code window across read boundaries, including the first
/// sequence or entry header belonging to a not-yet-seen picture.
struct StartCodes {
    window: u64,
    offset: u64,
    lead: Option<u64>,
}

impl StartCodes {
    fn byte(&mut self, byte: u8, decoder: &Decoder, entries: &mut Entries) -> Option<()> {
        self.window = self.window << 8 | byte as u64;
        self.offset += 1;
        if self.window >> 16 & 0xff_ffff != 1 {
            return Some(());
        }
        let start = self.offset - 5;
        match self.window >> 8 & 0xff {
            14 | 15 => {
                self.lead.get_or_insert(start);
            }
            13 => {
                let at = self.lead.take().unwrap_or(start);
                if entries.len() >= 16_000_000 {
                    return None;
                }
                if let Some(e) = entries.last_mut() {
                    e.1 = (at - e.0) as usize
                }
                let kind = decoder.kind(&[0, 0, 1, 13, byte])?;
                entries.push((at, 0, kind))
            }
            _ => (),
        }

        Some(())
    }
}

impl Indexed {
    pub(crate) fn scan<R: Read + Seek>(reader: &mut R) -> Option<Self> {
        reader.rewind().ok()?;
        let mut head = vec![];
        reader.by_ref().take(4096).read_to_end(&mut head).ok()?;
        let mut entries = vec![];

        let (decoder, fps) = if head.starts_with(&[0, 0, 1]) {
            let decoder = Decoder::new(&head, 0, 0)?;
            reader.rewind().ok()?;
            Self::codes(reader, &decoder, &mut entries)?;
            (decoder, 0.)
        } else {
            Self::rcv(reader, &head, &mut entries)?
        };
        Self::from_entries(decoder, entries, fps)
    }

    fn from_entries(decoder: Decoder, mut entries: Entries, mut fps: f64) -> Option<Self> {
        // Nothing can be decoded before the first intra picture.
        let first = entries.iter().position(|e| e.2 == 1)?;
        entries.drain(..first);
        let kinds: Vec<_> = entries.iter().map(|e| e.2).collect();
        let (keys, order) = crate::mpeg::arrange(&kinds, &vec![false; kinds.len()]);
        if fps == 0. {
            fps = decoder.fps()
        }
        Some(Self {
            decoder,
            entries,
            keys,
            order,
            next: 0,
            held: [None, None],
            fps: if fps > 0. { fps } else { 25. },
        })
    }

    fn rcv<R: Read + Seek>(
        reader: &mut R,
        head: &[u8],
        entries: &mut Entries,
    ) -> Option<(Decoder, f64)> {
        let mut fps = 0.;
        let private = word(head, 4)?;
        let private_data = head.get(8..8 + private)?;
        let size = 8 + private;
        let decoder = Decoder::new(private_data, word(head, size + 4)?, word(head, size)?)?;
        let mut pos = size + 8;
        let newer = head[3] & 64 != 0;
        if newer {
            let more = word(head, pos)?;
            // The last field is the frame rate, if known.
            fps = word(head, pos + more)
                .filter(|n| more == 12 && (1..=120).contains(n))
                .unwrap_or(0) as f64;
            pos += 4 + more
        }

        let step = if newer { 8 } else { 4 };
        Self::rcv_packets(reader, &decoder, entries, (pos as u64, step))?;
        Some((decoder, fps))
    }

    fn rcv_packets<R: Read + Seek>(
        reader: &mut R,
        decoder: &Decoder,
        entries: &mut Entries,
        (mut pos, step): (u64, u64),
    ) -> Option<()> {
        let total = reader.seek(SeekFrom::End(0)).ok()?;
        while pos + step <= total && entries.len() < 16_000_000 {
            crate::index::active()?;
            let mut h = [0; 13];
            reader.seek(SeekFrom::Start(pos)).ok()?;
            let n = (total - pos).min(step + 5) as usize;
            reader.read_exact(&mut h[..n]).ok()?;
            let size = word(&h, 0)? & 0xff_ffff;
            pos += step;
            let kind = decoder.kind(&h[step as usize..n]);
            let kind = if size == 0 { Some(2) } else { kind };
            entries.push((pos, size.min((total - pos) as usize), kind.unwrap_or(2)));
            pos += size as u64
        }

        Some(())
    }
    // Find the pictures by their start codes. Headers belong to the next.
    fn codes<R: Read>(reader: &mut R, decoder: &Decoder, entries: &mut Entries) -> Option<()> {
        let mut buf = vec![0u8; 256 * 1024];

        let mut codes = StartCodes {
            window: u64::MAX,
            offset: 0,
            lead: None,
        };
        loop {
            crate::index::active()?;
            let n = reader.read(&mut buf).ok()?;
            // Codes at the very end still need to leave the window.
            let last = n == 0;
            for &byte in if last { &[0xff; 5] } else { &buf[..n] } {
                codes.byte(byte, decoder, entries)?;
            }
            if last {
                break;
            }
        }
        let e = entries.last_mut()?;
        e.1 = (codes.offset - 5 - e.0) as usize;
        Some(())
    }
    pub(crate) fn count(&self) -> usize {
        self.order.len()
    }
    pub(crate) fn load<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        n: usize,
    ) -> Option<()> {
        let goal = *self.order.get(n)?;
        m.frames.clear();
        if m.w == 0 {
            let (w, h) = self.decoder.size();
            m.dimensions(w, h, self.fps)?
        }
        if let Some((_, d)) = self.held.iter().flatten().find(|h| h.0 == goal) {
            return d.present(m);
        }
        let key = self.keys[goal];
        if goal < self.next || self.next < key {
            self.decoder.reset();
            self.held = [None, None];
            self.next = key
        }
        self.advance(reader, m, goal)
    }

    fn advance<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        goal: usize,
    ) -> Option<()> {
        loop {
            crate::index::active()?;
            let i = self.next;
            let (pos, len, kind) = self.entries[i];
            self.next += 1;
            if kind == 3 && i != goal {
                continue;
            }
            self.read_picture(reader, m, pos, len)?;
            if kind != 3 {
                let shown = Decoder {
                    s: self.decoder.s,
                    last: self.decoder.last.clone(),
                    ..Default::default()
                };
                self.held.swap(0, 1);
                self.held[1] = Some((i, shown))
            }
            if i == goal {
                return self.decoder.present(m);
            }
        }
    }

    fn read_picture<R: Read + Seek>(
        &mut self,
        reader: &mut R,
        m: &mut Media,
        pos: u64,
        len: usize,
    ) -> Option<()> {
        if len > 64 << 20 {
            return None;
        }
        let mut data = vec![0; len];
        reader.seek(SeekFrom::Start(pos)).ok()?;
        reader.read_exact(&mut data).ok()?;
        let before = self.decoder.concealed;
        let ok = self.decoder.decode(&data).is_some();
        if !ok || self.decoder.concealed > before {
            m.recovered += 1
        }
        if !ok && (!m.recovery || self.decoder.last.is_none()) {
            return None;
        }

        Some(())
    }
}
pub(crate) fn decode(m: &mut Media, data: &[u8]) -> Option<()> {
    let mut r = std::io::Cursor::new(data);
    let mut s = Indexed::scan(&mut r)?;
    let mut frames = vec![];
    for i in 0..s.count() {
        s.load(&mut r, m, i)?;
        frames.append(&mut m.frames);
        if frames.len() * m.w * m.h * 3 > crate::binary::LIMIT {
            return None;
        }
    }
    m.frames = frames;
    Some(())
}

#[test]
fn start_codes_keep_leading_headers_with_the_next_picture() {
    let mut d = Decoder::default();
    d.s.advanced = true;
    let bytes = [
        0, 0, 1, 15, 42, 0, 0, 1, 13, 0xc0, 8, 9, 0, 0, 1, 14, 15, 0, 0, 1, 13, 0, 0, 0, 1, 13,
        0x80,
    ];
    let mut entries = Vec::new();
    Indexed::codes(&mut &bytes[..], &d, &mut entries).unwrap();
    assert_eq!(entries, [(0, 12, I), (12, 10, P), (22, 5, B)]);
}

#[test]
fn rcv_index_drops_leading_predictions_and_clamps_the_final_packet() {
    let mut data = vec![3, 0, 0, 0xc5, 4, 0, 0, 0, 0x46, 0xa1, 0x80, 0x0d];
    for n in [16u32, 16, 12, 0, 0, 30] {
        data.extend(n.to_le_bytes());
    }
    for (size, byte) in [(1, 0x20), (1, 0), (5, 0x20)] {
        data.extend([size, 0, 0, 0, 0, 0, 0, 0, byte]);
    }
    let mut input = std::io::Cursor::new(data);
    let index = Indexed::scan(&mut input).unwrap();
    assert_eq!(index.entries, [(53, 1, I), (62, 1, P)]);
    assert_eq!(index.fps, 30.);
    assert_eq!(index.count(), 2);
}
