//! Shared Ogg page reader for Vorbis and Opus packet streams.

use super::le;
use std::io::{Read, Seek, SeekFrom};

pub(crate) enum Ogg<'a> {
    /// Packet number within its logical stream, data and file ranges.
    Packet(usize, &'a [u8], &'a [(u64, usize)]),
    /// Pages are missing here.
    Gap,
    /// Granule position after the packets so far, given for the first ones
    /// and those that follow a gap.
    Position(u64),
    /// Last granule position if the stream was closed properly.
    End(Option<u64>),
}
static CRC: std::sync::LazyLock<[u32; 256]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| {
        (0..8).fold((i as u32) << 24, |c, _| {
            c << 1 ^ if c >> 31 != 0 { 0x04c11db7 } else { 0 }
        })
    })
});
/// Checksum of a page, whose own field counts as zero.
pub(crate) fn sum(page: &[u8]) -> u32 {
    page.iter().enumerate().fold(0u32, |c, (i, &v)| {
        let v = if (22..26).contains(&i) { 0 } else { v };
        c << 8 ^ CRC[((c >> 24) as u8 ^ v) as usize]
    })
}

#[derive(Default)]
struct Stream {
    serial: Option<usize>,
    seq: Option<usize>,
    packet: Vec<u8>,
    ranges: Vec<(u64, usize)>,
    count: usize,
    open: bool,
    gap: bool,
}

impl Stream {
    fn page(
        &mut self,
        page: &[u8],
        pos: u64,
        visit: &mut impl FnMut(Ogg) -> Option<()>,
    ) -> Option<()> {
        let offset = 27 + page[26] as usize;
        let id = le(page, 14)?;
        // Leave video, text and index streams to their own readers.
        let known = |head: &[u8]| head.starts_with(b"\x01vorbis") || head.starts_with(b"OpusHead");
        if page[5] & 2 != 0 && !self.open && known(&page[offset..]) {
            self.serial = Some(id);
            self.open = true;
            self.count = 0;
            self.seq = None;
            self.packet.clear();
            self.ranges.clear();
        }
        if self.serial != Some(id) || !self.open {
            return Some(());
        }
        self.sequence(page, visit)?;
        self.laces(page, pos, offset, visit)?;
        self.granule(page, visit)
    }
    fn granule(&mut self, page: &[u8], visit: &mut impl FnMut(Ogg) -> Option<()>) -> Option<()> {
        let n = u64::from_le_bytes(page[6..14].try_into().ok()?);
        // Headers end pages whose position is zero.
        if self.gap && n != 0 && n != u64::MAX {
            self.gap = false;
            visit(Ogg::Position(n))?
        }
        if page[5] & 4 != 0 {
            self.open = false;
            visit(Ogg::End((n != u64::MAX).then_some(n)))?;
        }
        Some(())
    }
    fn sequence(&mut self, page: &[u8], visit: &mut impl FnMut(Ogg) -> Option<()>) -> Option<()> {
        let number = le(page, 18)?;
        let joined = self.seq == Some(number) && page[5] & 1 != 0;
        if !joined {
            self.packet.clear();
            self.ranges.clear();
        }
        if self.count > 0 && self.seq != Some(number) {
            self.gap = true;
            visit(Ogg::Gap)?
        }
        self.gap |= self.count == 0;
        self.seq = Some(number.wrapping_add(1));
        Some(())
    }
    fn laces(
        &mut self,
        page: &[u8],
        pos: u64,
        offset: usize,
        visit: &mut impl FnMut(Ogg) -> Option<()>,
    ) -> Option<()> {
        // The first packet continues one whose beginning was lost.
        let mut orphan = page[5] & 1 != 0 && self.packet.is_empty();
        let mut p = offset;
        let mut start = p;
        for &v in &page[27..offset] {
            p += v as usize;
            if v == 255 && p < page.len() {
                continue;
            }
            self.append(page, pos, start, p)?;
            start = p;
            if v == 255 {
                continue;
            }
            if !std::mem::take(&mut orphan) {
                visit(Ogg::Packet(self.count, &self.packet, &self.ranges))?;
                self.count += 1;
            }
            self.packet.clear();
            self.ranges.clear();
        }
        Some(())
    }
    fn append(&mut self, page: &[u8], pos: u64, start: usize, p: usize) -> Option<()> {
        if start < p {
            self.ranges.push((pos + start as u64, p - start));
            self.packet.extend_from_slice(&page[start..p])
        }
        (self.packet.len() <= 16 << 20).then_some(())
    }
}
fn capture<R: Read + Seek>(r: &mut R, pos: u64, len: u64) -> Option<u64> {
    if pos == 0 {
        return None;
    }
    // Look for the next capture pattern.
    let n = (len - pos - 1).min(65536) as usize;
    let mut rest = vec![0; n];
    r.seek(SeekFrom::Start(pos + 1)).ok()?;
    r.read_exact(&mut rest).ok()?;
    Some(
        pos + match rest.windows(4).position(|w| w == b"OggS") {
            Some(i) => 1 + i as u64,
            None => n.saturating_sub(3).max(1) as u64,
        },
    )
}
fn header<R: Read + Seek>(r: &mut R, pos: u64) -> Option<Vec<u8>> {
    r.seek(SeekFrom::Start(pos)).ok()?;
    let mut page = vec![0; 27];
    r.read_exact(&mut page).ok()?;
    Some(page)
}
fn body(r: &mut impl Read, page: &mut Vec<u8>) -> Option<()> {
    let offset = 27 + page[26] as usize;
    page.resize(offset, 0);
    r.read_exact(&mut page[27..]).ok()?;
    let size = offset + page[27..].iter().map(|&v| v as usize).sum::<usize>();
    page.resize(size, 0);
    r.read_exact(&mut page[offset..]).ok()
}

// Visit the packets of the first logical stream and of any streams chained
// after it. Other multiplexed streams and damaged pages are passed over and a
// missing end of stream is accepted, so partial downloads stay playable.
pub(crate) fn scan_ogg<R: Read + Seek>(
    r: &mut R,
    mut visit: impl FnMut(Ogg) -> Option<()>,
) -> Option<()> {
    let len = r.seek(SeekFrom::End(0)).ok()?;
    let mut stream = Stream::default();
    let mut pos = 0;
    while pos + 27 <= len {
        crate::index::active()?;
        let mut page = header(r, pos)?;
        if !page.starts_with(b"OggS\0") {
            pos = capture(r, pos, len)?;
            stream.seq = None;
            continue;
        }
        if body(r, &mut page).is_none() {
            break;
        }
        if sum(&page) != le(&page, 22)? as u32 {
            pos += 4;
            continue;
        }
        stream.page(&page, pos, &mut visit)?;
        pos += page.len() as u64;
    }
    if stream.open {
        visit(Ogg::End(None))?;
    }
    stream.serial.map(|_| ())
}
