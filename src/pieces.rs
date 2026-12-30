use crate::system::MediaFile as File;
// A stream scattered over a file, readable as if it were one.
use std::{
    io::{self, BufReader, Read, Seek, SeekFrom},
    path::Path,
};
#[derive(Clone, Default)]
pub(crate) struct Track {
    pub length: u64,
    /// Offset in the stream, position of the piece in the file, and bytes to
    /// skip there.
    pub entries: Vec<(u64, u64, usize)>,
}
pub(crate) struct Elementary {
    file: BufReader<File>,
    track: Track,
    pos: u64,
    cache: Vec<u8>,
    base: u64,
}
impl Elementary {
    pub fn open(path: &Path, track: Track) -> Option<Self> {
        Some(Self {
            file: BufReader::new(File::open(path).ok()?),
            track,
            pos: 0,
            cache: Vec::new(),
            base: 0,
        })
    }
    /// Where a byte of the stream is in the file.
    pub fn place(&self, pos: u64) -> Option<u64> {
        let i = self.track.entries.partition_point(|e| e.0 <= pos);
        let e = self.track.entries.get(i.checked_sub(1)?)?;
        Some(e.1 + e.2 as u64 + pos - e.0)
    }
    /// The byte of the stream that is at a place in the file.
    pub fn find(&self, place: u64) -> Option<u64> {
        let i = self.track.entries.partition_point(|e| e.1 <= place);
        let e = self.track.entries.get(i.checked_sub(1)?)?;
        Some(e.0 + (place - e.1).checked_sub(e.2 as u64)?)
    }
    fn refill(&mut self) -> Option<()> {
        let entries = &self.track.entries;
        let i = entries
            .partition_point(|e| e.0 <= self.pos)
            .checked_sub(1)?;
        let (base, physical, skip) = entries[i];
        let end = entries.get(i + 1).map_or(self.track.length, |v| v.0);
        self.base = base;
        self.cache.clear();
        self.cache.resize(usize::try_from(end - base).ok()?, 0);
        self.file
            .seek(SeekFrom::Start(physical + skip as u64))
            .ok()?;
        self.file.read_exact(&mut self.cache).ok()
    }
}
impl Read for Elementary {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.track.length || out.is_empty() {
            return Ok(0);
        }
        if self.pos < self.base || self.pos >= self.base + self.cache.len() as u64 {
            self.refill().ok_or(io::ErrorKind::InvalidData)?;
        }
        let data = &self.cache[(self.pos - self.base) as usize..];
        let n = data.len().min(out.len());
        out[..n].copy_from_slice(&data[..n]);
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Elementary {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.track.length.checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
