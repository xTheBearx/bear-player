//! Read title VOB files as a single seekable sequence of selected sectors.
use super::*;
struct Span {
    start: u64,
    end: u64,
    file: usize,
    offset: u64,
}
pub(crate) struct Disc {
    files: Vec<File>,
    spans: Vec<Span>,
    pos: u64,
}
fn navigation(
    files: &mut [impl Read + Seek],
    boundaries: &[u64],
    pos: u64,
) -> Option<((usize, u8), u64)> {
    let mut nav = [0; 2048];
    let i = boundaries.partition_point(|&n| n <= pos).checked_sub(1)?;
    let file = files.get_mut(i)?;
    file.seek(SeekFrom::Start(pos - boundaries[i])).ok()?;
    file.read_exact(&mut nav).ok()?;
    if nav[1024..1031] != [0, 0, 1, 0xbf, 3, 0xfa, 1] {
        return None;
    }
    let dsi = &nav[1031..];
    let cell = (u16at(dsi, 24)?, dsi[27]);
    let next = pos + (u32at(dsi, 8)? as u64 + 1) * 2048;
    Some((cell, next))
}
// The first NAV pack identifies the selected cell. Interleaving places
// other VOB/cell pairs inside the same sector interval. Walk complete
// video object units (VOBUs), never the compressed picture payload.
pub(super) fn units(
    files: &mut [impl Read + Seek],
    boundaries: &[u64],
    (mut pos, end): (u64, u64),
    budget: &mut usize,
) -> Option<Vec<(u64, u64)>> {
    let mut ranges: Vec<(u64, u64)> = vec![];
    let mut selected = None;
    while pos < end {
        *budget = budget.checked_sub(1)?;
        crate::index::active()?;
        let (cell, next) = navigation(files, boundaries, pos)?;
        if cell.0 == 0 || cell.1 == 0 || next > end {
            return None;
        }
        if *selected.get_or_insert(cell) == cell {
            if let Some(last) = ranges.last_mut().filter(|r| r.1 == pos) {
                last.1 = next
            } else {
                ranges.push((pos, next))
            }
        }
        pos = next;
    }
    Some(ranges)
}

fn sources(ifo: &Path, set: u8) -> Option<(Vec<File>, Vec<u64>)> {
    let mut files = vec![];
    let mut boundaries = vec![0u64];
    for k in 1..=9 {
        let Ok(f) = File::open(sibling(ifo, format!("VTS_{set:02}_{k}.VOB"))) else {
            break;
        };
        let size = f.metadata().ok()?.len();
        if size == 0 || size % 2048 != 0 || size > 1 << 32 {
            return None;
        }
        boundaries.push(boundaries.last()? + size);
        files.push(f)
    }
    Some((files, boundaries))
}

fn ranges(
    files: &mut [File],
    boundaries: &[u64],
    cells: Vec<(u64, u64, bool)>,
) -> Option<Vec<(u64, u64)>> {
    let mut budget = 131072;
    let mut ranges = Vec::new();
    for (lo, hi, interleaved) in cells {
        if hi > *boundaries.last()? {
            return None;
        }
        if interleaved {
            ranges.extend(units(files, boundaries, (lo, hi), &mut budget)?)
        } else {
            ranges.push((lo, hi))
        }
    }
    Some(ranges)
}

fn spans(ranges: Vec<(u64, u64)>, boundaries: &[u64]) -> Option<Vec<Span>> {
    let mut spans = vec![];
    let mut pos = 0;
    for (lo, hi) in ranges {
        for (file, w) in boundaries.windows(2).enumerate() {
            let start = lo.max(w[0]);
            let end = hi.min(w[1]);
            if start >= end {
                continue;
            }
            spans.push(Span {
                start: pos,
                end: pos + (end - start),
                file,
                offset: start - w[0],
            });
            pos += end - start;
            if pos > 16 << 30 {
                return None;
            }
        }
    }
    Some(spans)
}
impl Disc {
    pub fn open(path: &Path) -> Option<(Self, Vec<(f64, String)>)> {
        if path.extension()?.eq_ignore_ascii_case("ifo") {
            return Self::open(&titles(path)?.into_iter().next()?);
        }
        let ifo = path.parent()?;
        let (n, angle) = selection(path)?;
        let name = ifo.file_name()?.to_str()?.to_ascii_uppercase();
        if name.len() != 12 || !name.starts_with("VTS_") || !name.ends_with("_0.IFO") {
            return None;
        }
        let set = name.get(4..6)?.parse::<u8>().ok()?;
        let title = parse(&read(ifo)?, n, angle)?;
        let (mut files, boundaries) = sources(ifo, set)?;
        let selected = ranges(&mut files, &boundaries, title.ranges)?;
        let spans = spans(selected, &boundaries)?;
        Some((
            Self {
                files,
                spans,
                pos: 0,
            },
            title.chapters,
        ))
    }
}
impl Read for Disc {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        let i = self.spans.partition_point(|s| s.end <= self.pos);
        let Some(s) = self.spans.get(i) else {
            return Ok(0);
        };
        let f = &mut self.files[s.file];
        f.seek(SeekFrom::Start(s.offset + (self.pos - s.start)))?;
        let max = (s.end - self.pos).min(b.len() as u64) as usize;
        let n = f.read(&mut b[..max])?;
        self.pos += n as u64;
        Ok(n)
    }
}
impl Seek for Disc {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
            SeekFrom::End(n) => self.spans.last().map_or(0, |s| s.end).checked_add_signed(n),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.pos)
    }
}
