// Linear DVD-Video titles. Sector addresses are relative to the title VOBS,
// never to the VIDEO_TS directory, the menu VOB, or a raw device.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
fn u16at(b: &[u8], i: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(i..i + 2)?.try_into().ok()?) as usize)
}
fn u32at(b: &[u8], i: usize) -> Option<usize> {
    Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize)
}
fn table(b: &[u8], i: usize) -> Option<&[u8]> {
    let t = b.get(u32at(b, i)?.checked_mul(2048)?..)?;
    t.get(..u32at(t, 4)?.checked_add(1)?)
}
fn read(path: &Path) -> Option<Vec<u8>> {
    let f = File::open(path).ok()?;
    if f.metadata().ok()?.len() > 16 << 20 {
        return None;
    }
    let mut b = Vec::new();
    f.take(16 << 20).read_to_end(&mut b).ok()?;
    Some(b)
}
fn sibling(path: &Path, name: String) -> PathBuf {
    let p = path.with_file_name(&name);
    if p.is_file() {
        p
    } else {
        path.with_file_name(name.to_ascii_lowercase())
    }
}
pub fn titles(path: &Path) -> Option<Vec<PathBuf>> {
    let b = read(path)?;
    let mut out = vec![];
    if b.starts_with(b"DVDVIDEO-VMG") {
        let t = table(&b, 0xc4)?;
        for i in 0..u16at(t, 0)?.min(99) {
            let set = *t.get(14 + 12 * i)?;
            let n = *t.get(15 + 12 * i)?;
            let ifo = sibling(path, format!("VTS_{set:02}_0.IFO"));
            if ifo.is_file() && set > 0 && set <= 99 && n > 0 && n <= 99 {
                out.push(ifo.join(format!("Title {n:02}.dvd")))
            }
        }
    } else if b.starts_with(b"DVDVIDEO-VTS") {
        for n in 1..=u16at(table(&b, 0xc8)?, 0)?.min(99) {
            out.push(path.join(format!("Title {n:02}.dvd")))
        }
    }
    (!out.is_empty()).then_some(out)
}
fn seconds(b: &[u8]) -> Option<f64> {
    let bcd = |x: u8| ((x >> 4) < 10 && (x & 15) < 10).then_some(((x >> 4) * 10 + (x & 15)) as f64);
    let rate = if b[3] >> 6 == 3 { 30000. / 1001. } else { 25. };
    Some(3600. * bcd(b[0])? + 60. * bcd(b[1])? + bcd(b[2])? + bcd(b[3] & 63)? / rate)
}
#[derive(Default)]
struct Title {
    angles: usize,
    ranges: Vec<(u64, u64, bool)>,
    chapters: Vec<(f64, String)>,
}
fn selection(path: &Path) -> Option<(usize, usize)> {
    let stem = path.file_stem()?.to_str()?.strip_prefix("Title ")?;
    let (title, angle) = stem.split_once(" Angle ").unwrap_or((stem, "1"));
    Some((title.parse().ok()?, angle.parse().ok()?))
}

fn parse(b: &[u8], n: usize, angle: usize) -> Option<Title> {
    if !(1..=9).contains(&angle) {
        return None;
    }
    if !b.starts_with(b"DVDVIDEO-VTS") || !(1..=99).contains(&n) {
        return None;
    }
    let ptt = table(b, 0xc8)?;
    let pgci = table(b, 0xcc)?;
    let count = u16at(ptt, 0)?;
    if n > count {
        return None;
    }
    let start = u32at(ptt, 4 + 4 * n)?;
    let end = if n < count {
        u32at(ptt, 8 + 4 * n)?
    } else {
        ptt.len()
    };
    let parts = ptt.get(start..end)?;
    if parts.is_empty() || parts.len() % 4 != 0 || parts.len() > 4 * 999 {
        return None;
    }
    let mut title = Title::default();
    let mut elapsed = 0.;
    for (i, p) in parts.chunks_exact(4).enumerate() {
        let chain = u16at(p, 0)?;
        let program = u16at(p, 2)?;
        if chain == 0 || chain > u16at(pgci, 0)? {
            return None;
        }
        let pgc = pgci.get(u32at(pgci, 4 + chain * 8)?..)?;
        let programs = *pgc.get(2)? as usize;
        let cells = *pgc.get(3)? as usize;
        if program == 0 || program > programs {
            return None;
        }
        let map = pgc.get(u16at(pgc, 0xe6)?..)?.get(..programs)?;
        let info = pgc.get(u16at(pgc, 0xe8)?..)?.get(..cells * 24)?;
        let first = map[program - 1] as usize;
        let last = if parts.get((i + 1) * 4..).and_then(|v| u16at(v, 0)) == Some(chain) {
            let next = u16at(parts, (i + 1) * 4 + 2)?;
            *map.get(next.checked_sub(1)?)? as usize
        } else {
            cells + 1
        };
        if first == 0 || first >= last || last > cells + 1 {
            return None;
        }
        title.chapters.push((elapsed, format!("Chapter {}", i + 1)));
        let mut cells = info[(first - 1) * 24..(last - 1) * 24].chunks_exact(24);
        while let Some(mut c) = cells.next() {
            // An angle block is a set of alternatives, not consecutive
            // playback time. Never concatenate interleaved sector ranges.
            match c[0] & 0xf0 {
                0 => {}
                0x50 => {
                    let mut count = 1;
                    loop {
                        let alt = cells.next()?;
                        count += 1;
                        if count > 9 {
                            return None;
                        }
                        if count == angle {
                            c = alt
                        }
                        match alt[0] & 0xf0 {
                            0x90 => {}
                            0xd0 => break,
                            _ => return None,
                        }
                    }
                    if angle > count || (title.angles != 0 && title.angles != count) {
                        return None;
                    }
                    title.angles = count;
                }
                _ => return None,
            }
            let lo = u32at(c, 8)? as u64 * 2048;
            let hi = (u32at(c, 20)? as u64 + 1) * 2048;
            if hi <= lo || title.ranges.len() >= 4096 {
                return None;
            }
            title.ranges.push((lo, hi, c[0] & 4 != 0));
            elapsed += seconds(&c[4..8])?;
        }
    }
    (angle <= title.angles.max(1)).then_some(title)
}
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
// The first NAV pack identifies the selected cell. Interleaving places
// other VOB/cell pairs inside the same sector interval. Walk complete
// video object units (VOBUs), never the compressed picture payload.
fn units(
    files: &mut [impl Read + Seek],
    boundaries: &[u64],
    mut pos: u64,
    end: u64,
    budget: &mut usize,
) -> Option<Vec<(u64, u64)>> {
    let mut ranges: Vec<(u64, u64)> = vec![];
    let mut selected = None;
    let mut nav = [0; 2048];
    while pos < end {
        *budget = budget.checked_sub(1)?;
        crate::index::active()?;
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
        let mut spans = vec![];
        let mut pos = 0;
        let mut budget = 131072;
        let mut ranges = Vec::new();
        for (lo, hi, interleaved) in title.ranges {
            if hi > *boundaries.last()? {
                return None;
            }
            if interleaved {
                ranges.extend(units(&mut files, &boundaries, lo, hi, &mut budget)?)
            } else {
                ranges.push((lo, hi))
            }
        }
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

// DVD VM class 1 jump conditions compare two registers in bytes 6-7.
// An unavailable operand must never make even a "not equal" test succeed.
#[derive(Default)]
struct Registers {
    angle: usize,
    title: usize,
    volume_title: Option<usize>,
    chapter: usize,
}
impl Registers {
    fn read(&self, code: u8, button: usize) -> Option<usize> {
        match code {
            0x83 => Some(self.angle),
            0x84 => self.volume_title,
            0x85 => Some(self.title),
            0x87 => Some(self.chapter),
            0x88 => Some(button << 10),
            _ => None,
        }
    }
    fn allows(&self, cmd: &[u8], button: usize) -> bool {
        let op = cmd[1] >> 4;
        if op == 0 {
            return true;
        }
        let (Some(a), Some(b)) = (self.read(cmd[6], button), self.read(cmd[7], button)) else {
            return false;
        };
        match op {
            1 => a & b != 0,
            2 => a == b,
            3 => a != b,
            4 => a >= b,
            5 => a > b,
            6 => a <= b,
            7 => a < b,
            _ => false,
        }
    }
}

pub fn menu(path: &Path) -> Vec<(String, PathBuf, f64)> {
    menu_at(path, 0.)
}

/// Resolve direct menu jumps against the playback state at menu open.
pub fn menu_at(path: &Path, seconds: f64) -> Vec<(String, PathBuf, f64)> {
    let mut rows = Vec::new();
    let Some(ifo) = path
        .parent()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("ifo")))
    else {
        return rows;
    };
    let Some((n, current)) = selection(path) else {
        return rows;
    };
    let Some(title) = read(ifo).and_then(|b| parse(&b, n, current)) else {
        return rows;
    };
    let mut registers = Registers {
        angle: current,
        title: n,
        volume_title: None,
        chapter: title
            .chapters
            .partition_point(|(t, _)| *t <= seconds.max(0.)),
    };
    for angle in 1..=title.angles {
        let name = if angle == 1 {
            format!("Title {n:02}.dvd")
        } else {
            format!("Title {n:02} Angle {angle}.dvd")
        };
        rows.push((format!("Title {n} · Angle {angle}"), ifo.join(name), 0.));
    }
    let manager = sibling(ifo, "VIDEO_TS.IFO".into());
    for (global, source) in [(true, manager.as_path()), (false, ifo)] {
        let Some(titles) = titles(source) else {
            continue;
        };
        if global {
            // Do not renumber titles when a referenced title set is absent.
            registers.volume_title = read(source).and_then(|vmg| {
                let table = table(&vmg, 0xc4)?;
                if u16at(table, 0)? != titles.len() {
                    return None;
                }
                titles
                    .iter()
                    .position(|p| p.parent() == Some(ifo) && selection(p).map(|v| v.0) == Some(n))
                    .map(|i| i + 1)
            });
        }
        let Some(stem) = source.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let vob = sibling(source, format!("{}.VOB", stem.to_ascii_uppercase()));
        let Ok(file) = File::open(vob) else { continue };
        let mut data = vec![];
        if file.take(4 << 20).read_to_end(&mut data).is_err() {
            continue;
        }
        for sector in data.chunks_exact(2048) {
            if sector.get(38..45) != Some(&[0, 0, 1, 0xbf, 3, 0xd4, 0]) || sector[0x8e] & 3 == 0 {
                continue;
            }
            for (i, b) in sector[0xbb..]
                .chunks_exact(18)
                .take((sector[0x9e] & 63).min(36) as usize)
                .enumerate()
            {
                let cmd = &b[10..];
                if !registers.allows(cmd, i + 1) {
                    continue;
                }
                let chapter = match (global, cmd[0], cmd[1] & 15) {
                    (true, 0x30, 2) | (false, 0x30, 3) => 1,
                    (false, 0x30, 5) => u16::from_be_bytes([cmd[2] & 3, cmd[3]]) as usize,
                    _ => continue,
                };
                let title = cmd[5] as usize;
                if title == 0 || chapter == 0 {
                    continue;
                }
                let Some(target) = titles.get(title - 1) else {
                    continue;
                };
                // A chapter button within this title keeps the selected angle.
                let destination = if target.parent() == Some(ifo)
                    && selection(path).map(|p| p.0) == selection(target).map(|p| p.0)
                {
                    path
                } else {
                    target.as_path()
                };
                let Some(time) = destination
                    .parent()
                    .and_then(read)
                    .and_then(|data| {
                        let (n, angle) = selection(destination)?;
                        parse(&data, n, angle)
                    })
                    .and_then(|t| t.chapters.get(chapter - 1).map(|x| x.0))
                else {
                    continue;
                };
                rows.push((
                    format!(
                        "{} {} · Title {title} / Chapter {chapter}",
                        if global { "Disc" } else { "Root" },
                        i + 1
                    ),
                    destination.to_owned(),
                    time,
                ))
            }
            break;
        }
    }
    rows
}

#[test]
fn interleaved_nav_bounds() {
    use std::io::Cursor;
    let mut bytes = vec![0; 6144];
    for (i, nav) in bytes.chunks_exact_mut(2048).enumerate() {
        nav[1024..1031].copy_from_slice(&[0, 0, 1, 0xbf, 3, 0xfa, 1]);
        nav[1031 + 25] = 1;
        nav[1031 + 27] = if i == 1 { 2 } else { 1 };
    }
    let scan =
        |data: &[u8], mut budget| units(&mut [Cursor::new(data)], &[0, 6144], 0, 6144, &mut budget);
    assert_eq!(scan(&bytes, 3), Some(vec![(0, 2048), (4096, 6144)]));
    assert!(scan(&bytes, 2).is_none());
    assert!(scan(&bytes[..6143], 3).is_none());
    for offset in [1027, 1031 + 25, 1031 + 27, 2048 + 1027] {
        let mut broken = bytes.clone();
        broken[offset] = 0;
        assert!(scan(&broken, 3).is_none())
    }
    bytes[1031 + 8..1031 + 12].fill(255);
    assert!(scan(&bytes, 3).is_none())
}

#[test]
fn jump_conditions() {
    let r = Registers {
        title: 1,
        chapter: 2,
        angle: 1,
        volume_title: Some(3),
    };
    for (op, expected) in [true, false, false, true, false, false, true, true]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            r.allows(&[0x30, (op as u8) << 4 | 5, 0, 2, 0, 1, 0x85, 0x87], 1),
            expected
        );
    }
    assert!(r.allows(&[0x30, 0x12, 0, 0, 0, 1, 0x83, 0x84], 1));
    assert!(r.allows(&[0x30, 0x52, 0, 0, 0, 1, 0x88, 0x87], 1));
    assert!(!r.allows(&[0x30, 0x32, 0, 0, 0, 1, 0x83, 0x00], 1));
    assert!(!r.allows(&[0x30, 0xa2, 0, 0, 0, 1, 0x83, 0x85], 1));
}
