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
    Some(
        numbered_titles(path)?
            .into_iter()
            .map(|(_, path)| path)
            .collect(),
    )
}

// Keep the VMG title number even when other title sets are unavailable.
// Queue indices are dense but JumpTT and SPRM 4 use disc numbering.
fn numbered_titles(path: &Path) -> Option<Vec<(usize, PathBuf)>> {
    let b = read(path)?;
    let mut out = vec![];
    if b.starts_with(b"DVDVIDEO-VMG") {
        let t = table(&b, 0xc4)?;
        for i in 0..u16at(t, 0)?.min(99) {
            let set = *t.get(14 + 12 * i)?;
            let n = *t.get(15 + 12 * i)?;
            let ifo = sibling(path, format!("VTS_{set:02}_0.IFO"));
            if ifo.is_file() && set > 0 && set <= 99 && n > 0 && n <= 99 {
                out.push((i + 1, ifo.join(format!("Title {n:02}.dvd"))))
            }
        }
    } else if b.starts_with(b"DVDVIDEO-VTS") {
        for n in 1..=u16at(table(&b, 0xc8)?, 0)?.min(99) {
            out.push((n, path.join(format!("Title {n:02}.dvd"))))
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
#[derive(Default, Clone)]
struct Registers {
    general: [Option<usize>; 16],
    angle: usize,
    title: usize,
    volume_title: Option<usize>,
    chapter: usize,
}
impl Registers {
    fn read(&self, code: u8, button: usize) -> Option<usize> {
        match code {
            0..=15 => self.general[code as usize],
            0x83 => Some(self.angle),
            0x84 => self.volume_title,
            0x85 => Some(self.title),
            0x87 => Some(self.chapter),
            0x88 => Some(button << 10),
            _ => None,
        }
    }
    fn allows(&self, cmd: &[u8], button: usize) -> bool {
        self.condition(cmd, button) == Some(true)
    }
    fn condition(&self, cmd: &[u8], button: usize) -> Option<bool> {
        let op = cmd[1] >> 4 & 7;
        let (left, right) = match cmd[0] {
            0 => (3, 4),
            0x30 if cmd[1] & 128 == 0 => (6, 6),
            0x20 => (3, 4),
            0x60..=0x7f => (2, 6),
            _ => return None,
        };
        if op == 0 {
            return Some(true);
        }
        let a = self.read(cmd[left], button)?;
        let b = if cmd[1] & 128 != 0 {
            u16at(cmd, right)?
        } else {
            self.read(cmd[right + 1], button)?
        };
        Some(match op {
            1 => a & b != 0,
            2 => a == b,
            3 => a != b,
            4 => a >= b,
            5 => a > b,
            6 => a <= b,
            7 => a < b,
            _ => return None,
        })
    }
    // Resolve only a bounded, deterministic path to a direct jump. Values
    // stay in a trial register bank until a valid destination is selected.
    fn run<'a>(&mut self, commands: &'a [u8], button: usize) -> Option<&'a [u8]> {
        self.execute(commands, button).flatten()
    }
    // None rejects an unsupported program, Some(None) means normal fall-through.
    fn execute<'a>(&mut self, commands: &'a [u8], button: usize) -> Option<Option<&'a [u8]>> {
        let mut pc = 0usize;
        for _ in 0..256 {
            if pc * 8 == commands.len() {
                return Some(None);
            }
            let cmd = commands.get(pc * 8..pc * 8 + 8)?;
            pc += 1;
            if !self.condition(cmd, button)? {
                continue;
            }
            match (cmd[0], cmd[1] & 15) {
                (0, 0) => {}
                (0, 1) => pc = (cmd[7] as usize).checked_sub(1)?,
                (0x30, _) | (0x20, 4..=6) => return Some(Some(cmd)),
                (0x60..=0x7f, 0) => {
                    let src = if cmd[0] & 16 != 0 {
                        u16at(cmd, 4)?
                    } else {
                        self.read(cmd[5], button)?
                    };
                    let slot = self.general.get_mut(cmd[3] as usize)?;
                    let prior = *slot;
                    *slot = Some(match cmd[0] & 15 {
                        1 => src,
                        3 => (prior? + src).min(65535),
                        4 => prior?.saturating_sub(src),
                        5 => prior?.saturating_mul(src).min(65535),
                        6 => prior?.checked_div(src).unwrap_or(65535),
                        7 => prior?.checked_rem(src).unwrap_or(65535),
                        9 => prior? & src,
                        10 => prior? | src,
                        11 => prior? ^ src,
                        _ => return None,
                    });
                }
                _ => return None,
            }
        }
        None
    }
}

// The first menu language unit holds one-based program chain pointers.
fn menu_chain(ifo: &[u8], global: bool, chain: usize) -> Option<&[u8]> {
    let offset = if global { 0xc8 } else { 0xd0 };
    if u32at(ifo, offset)? == 0 {
        return None;
    }
    let languages = table(ifo, offset)?;
    if u16at(languages, 0)? == 0 {
        return None;
    }
    let unit = languages.get(u32at(languages, 12)?..)?;
    let unit = unit.get(..u32at(unit, 4)?.checked_add(1)?)?;
    if chain == 0 || chain > u16at(unit, 0)? {
        return None;
    }
    unit.get(u32at(unit, 4 + chain * 8)?..)
}
fn precommands(ifo: &[u8], global: bool, chain: usize) -> Option<&[u8]> {
    let pgc = menu_chain(ifo, global, chain)?;
    instructions(pgc, false)
}
fn instructions(pgc: &[u8], post: bool) -> Option<&[u8]> {
    let offset = u16at(pgc, 0xe4)?;
    if offset == 0 {
        return Some(&[]);
    }
    if offset < 236 {
        return None;
    }
    let commands = pgc.get(offset..)?;
    let pre = u16at(commands, 0)?;
    let after = u16at(commands, 2)?;
    let start = 8 + if post { pre * 8 } else { 0 };
    let size = if post { after } else { pre } * 8;
    if pre + after > 128 || start + size > u16at(commands, 6)? + 1 {
        return None;
    }
    commands.get(start..start + size)
}

type Bank = [Option<usize>; 16];
/// One virtual machine per disc playback session. Enumerating a menu never
/// commits any button's side effects, including when buttons overlap.
#[derive(Default)]
pub struct Navigation {
    root: Option<PathBuf>,
    general: Bank,
    button: usize,
    pending: Vec<(usize, Bank, usize)>,
}
impl Navigation {
    fn select_disc(&mut self, path: &Path) {
        let root = path.parent().and_then(Path::parent);
        if self.root.as_deref() != root || selection(path).is_none() {
            *self = Self::default();
            self.root = root.map(Path::to_owned);
        }
        self.pending.clear();
    }
    pub fn presentation(
        &mut self,
        path: &Path,
        seconds: f64,
    ) -> (Vec<Destination>, Option<MenuPicture>) {
        self.select_disc(path);
        let mut image = None;
        let rows = collect_menu(path, seconds, Some(&mut image), self);
        (rows, image)
    }
    pub fn activate(&mut self, index: usize) {
        if let Some((_, bank, button)) = self.pending.iter().find(|entry| entry.0 == index) {
            self.general = *bank;
            self.button = *button;
        }
        self.pending.clear();
    }
    pub fn enter(&mut self, path: &Path) -> Option<(PathBuf, f64)> {
        self.select_disc(path);
        self.branch(path, false)
    }
    pub fn finish(&mut self, path: &Path) -> Option<(PathBuf, f64)> {
        self.branch(path, true)
    }
    fn branch(&mut self, path: &Path, post: bool) -> Option<(PathBuf, f64)> {
        let (n, angle) = selection(path)?;
        let ifo = path.parent()?;
        if !ifo.extension()?.eq_ignore_ascii_case("ifo") {
            return None;
        }
        let data = read(ifo)?;
        let title = parse(&data, n, angle)?;
        let ptt = table(&data, 0xc8)?;
        let start = u32at(ptt, 4 + n * 4)?;
        let chapter = if post { title.chapters.len() } else { 1 };
        let chain = u16at(ptt, start + 4 * chapter.checked_sub(1)?)?;
        let pgci = table(&data, 0xcc)?;
        let pgc = pgci.get(u32at(pgci, 4 + 8 * chain)?..)?;
        let code = instructions(pgc, post)?;
        if code.is_empty() {
            return None;
        }
        let manager = sibling(ifo, "VIDEO_TS.IFO".into());
        let titles = numbered_titles(&manager).unwrap_or_default();
        let mut matches = titles
            .iter()
            .filter(|(_, p)| p.parent() == Some(ifo) && selection(p).map(|s| s.0) == Some(n));
        let mut volume_title = matches.next().map(|t| t.0);
        if matches.next().is_some() {
            volume_title = None;
        }
        let mut trial = Registers {
            general: self.general,
            angle,
            title: n,
            volume_title,
            chapter,
        };
        let Some(cmd) = trial.execute(code, self.button)? else {
            self.general = trial.general;
            return None;
        };
        let (dest, part) = match (cmd[0], cmd[1] & 15) {
            (0x30, 2) => (titles.iter().find(|v| v.0 == cmd[5] as usize)?.1.clone(), 1),
            (0x30, 3 | 5) => (
                ifo.join(format!("Title {:02}.dvd", cmd[5])),
                if cmd[1] & 15 == 3 {
                    1
                } else {
                    u16at(cmd, 2)? & 1023
                },
            ),
            (0x20, 5) => (path.to_owned(), u16at(cmd, 6)? & 1023),
            (0x20, 4 | 6) => {
                let target = (1..=title.chapters.len()).find(|i| {
                    let at = start + 4 * (i - 1);
                    if cmd[1] & 15 == 4 {
                        u16at(ptt, at) == u16at(cmd, 6)
                    } else {
                        u16at(ptt, at) == Some(chain)
                            && u16at(ptt, at + 2) == Some((cmd[7] & 127) as usize)
                    }
                })?;
                (path.to_owned(), target)
            }
            _ => return None,
        };
        let (number, mut camera) = selection(&dest)?;
        let mut destination = dest;
        if destination.parent() == Some(ifo) && number == n {
            camera = angle;
            destination = path.to_owned();
        }
        let target = parse(&read(destination.parent()?)?, number, camera)?;
        let seconds = target.chapters.get(part.checked_sub(1)?)?.0;
        self.general = trial.general;
        Some((destination, seconds))
    }
}

pub fn menu(path: &Path) -> Vec<(String, PathBuf, f64)> {
    menu_at(path, 0.)
}

/// Resolve direct menu jumps against the playback state at menu open.
pub fn menu_at(path: &Path, seconds: f64) -> Vec<(String, PathBuf, f64)> {
    collect_menu(path, seconds, None, &mut Navigation::default())
}

pub type Destination = (String, PathBuf, f64);
pub struct MenuPicture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
    // Destination index and source rectangle with exclusive upper limits.
    pub buttons: Vec<(usize, [usize; 4])>,
    animation: Option<Box<MenuAnimation>>,
    overlay: Option<MenuOverlay>,
}

struct MenuOverlay {
    mask: crate::bitmap::Bitmap,
    colors: [[u8; 3]; 16],
    highlights: Vec<(usize, usize)>,
}
impl MenuOverlay {
    fn read(
        chain: &[u8],
        data: &[u8],
        canvas: (usize, usize),
        highlights: Vec<(usize, usize)>,
    ) -> Option<Self> {
        let mut colors = [[0; 3]; 16];
        for (rgb, c) in colors
            .iter_mut()
            .zip(chain.get(0xa4..0xe4)?.chunks_exact(4))
        {
            let y = 298 * (i32::from(c[1]) - 16) + 128;
            let cr = i32::from(c[2]) - 128;
            let cb = i32::from(c[3]) - 128;
            *rgb = [y + 409 * cr, y - 100 * cb - 208 * cr, y + 516 * cb]
                .map(|v| (v >> 8).clamp(0, 255) as u8);
        }
        Some(Self {
            mask: crate::bitmap::menu_spu(data, canvas, &colors)?,
            colors,
            highlights,
        })
    }
}

struct MenuAnimation {
    video: io::Cursor<Vec<u8>>,
    index: crate::mpeg::Indexed,
    media: crate::Media,
    current: usize,
    fps: f64,
    opened: std::time::Instant,
}
impl MenuAnimation {
    fn new(data: Vec<u8>, fps: f64) -> Option<Box<Self>> {
        let mut video = io::Cursor::new(data);
        let index = crate::mpeg::Indexed::scan(&mut video)?;
        if index.count() < 2 || !(1.0..=120.0).contains(&fps) {
            return None;
        }
        Some(Box::new(Self {
            video,
            index,
            media: Default::default(),
            current: 0,
            fps,
            opened: std::time::Instant::now(),
        }))
    }
}
impl MenuPicture {
    pub fn still(
        width: usize,
        height: usize,
        rgb: Vec<u8>,
        buttons: Vec<(usize, [usize; 4])>,
    ) -> Self {
        Self {
            width,
            height,
            rgb,
            buttons,
            animation: None,
            overlay: None,
        }
    }
    /// DVD selection changes the four palette entries only inside the active button.
    pub fn composite(&self, hover: Option<usize>) -> std::borrow::Cow<'_, [u8]> {
        let Some(layer) = &self.overlay else {
            return std::borrow::Cow::Borrowed(&self.rgb);
        };
        let selected = hover.or_else(|| self.buttons.first().map(|b| b.0));
        let highlight = selected.and_then(|id| {
            let area = self.buttons.iter().find(|b| b.0 == id)?.1;
            let code = layer.highlights.iter().find(|b| b.0 == id)?.1;
            Some((area, code))
        });
        let mut out = self.rgb.clone();
        let mask = &layer.mask;
        let (pixels, palette) = mask.indexed();
        for (k, &index) in pixels.iter().enumerate() {
            let (x, y) = (mask.x + k % mask.w, mask.y + k / mask.w);
            let shift = 4 * index as usize;
            let [r, g, b, a] = if let Some(([left, top, right, bottom], code)) = highlight
                && (left..right).contains(&x)
                && (top..bottom).contains(&y)
            {
                let [r, g, b] = layer.colors[(code >> (16 + shift)) & 15];
                [r, g, b, ((code >> shift) & 15) as u8 * 17]
            } else {
                palette[index as usize]
            };
            if a == 0 {
                continue;
            }
            let pos = (self.width * y + x) * 3;
            if let Some(dst) = out.get_mut(pos..pos + 3) {
                for (v, c) in dst.iter_mut().zip([r, g, b]) {
                    *v = ((u32::from(*v) * (255 - a as u32) + u32::from(c) * a as u32 + 127) / 255)
                        as u8;
                }
            }
        }
        std::borrow::Cow::Owned(out)
    }
    pub fn tick(&mut self) -> bool {
        let Some(a) = &self.animation else {
            return false;
        };
        self.advance(a.opened.elapsed())
    }
    /// Only the current RGB picture and MPEG reference pictures are resident.
    /// A damaged continuation freezes the last good picture and keeps buttons live.
    pub fn advance(&mut self, elapsed: std::time::Duration) -> bool {
        let Some(a) = &mut self.animation else {
            return false;
        };
        let target = (elapsed.as_secs_f64() * a.fps) as usize % a.index.count();
        if target == a.current {
            return false;
        }
        if a.index.load(&mut a.video, &mut a.media, target).is_none()
            || a.media.w != self.width
            || a.media.h != self.height
            || a.media.frames.len() != 1
        {
            self.animation = None;
            return false;
        }
        self.rgb = a.media.frames.remove(0);
        a.current = target;
        true
    }
}

pub fn presentation(path: &Path, seconds: f64) -> (Vec<Destination>, Option<MenuPicture>) {
    Navigation::default().presentation(path, seconds)
}

fn bounds(b: &[u8]) -> Option<[usize; 4]> {
    let axis = |i: usize| {
        let start = ((b[i] as usize & 63) << 4) | (b[i + 1] >> 4) as usize;
        let end = (((b[i + 1] as usize & 3) << 8) | b[i + 2] as usize) + 1;
        (start + 1 < end).then_some((start, end))
    };
    let (x, r) = axis(0)?;
    let (y, d) = axis(3)?;
    Some([x, y, r, d])
}

fn collect_menu(
    path: &Path,
    seconds: f64,
    mut picture: Option<&mut Option<MenuPicture>>,
    session: &mut Navigation,
) -> Vec<Destination> {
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
        general: session.general,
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
        let Some(titles) = numbered_titles(source) else {
            continue;
        };
        if global {
            let mut matches = titles
                .iter()
                .filter(|(_, p)| p.parent() == Some(ifo) && selection(p).map(|v| v.0) == Some(n));
            registers.volume_title = matches.next().map(|(number, _)| *number);
            // Duplicate references cannot be distinguished from the path.
            if matches.next().is_some() {
                registers.volume_title = None;
            }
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
        let navigation = std::cell::OnceCell::new();
        for (sector_no, sector) in data.chunks_exact(2048).enumerate() {
            if sector.get(38..45) != Some(&[0, 0, 1, 0xbf, 3, 0xd4, 0]) || sector[0x8e] & 3 == 0 {
                continue;
            }
            let mut buttons = Vec::new();
            let mut highlights = Vec::new();
            for (i, b) in sector[0xbb..]
                .chunks_exact(18)
                .take((sector[0x9e] & 63).min(36) as usize)
                .enumerate()
            {
                let mut trial = registers.clone();
                let cmd = &b[10..];
                let cmd = if cmd[..2] == [0x20, 4] {
                    let Some(code) = navigation
                        .get_or_init(|| read(source))
                        .as_deref()
                        .and_then(|b| precommands(b, global, u16at(cmd, 6)?))
                    else {
                        continue;
                    };
                    let Some(jump) = trial.run(code, i + 1) else {
                        continue;
                    };
                    jump
                } else if registers.allows(cmd, i + 1) {
                    cmd
                } else {
                    continue;
                };
                let chapter = match (global, cmd[0], cmd[1] & 15) {
                    (true, 0x30, 2) | (false, 0x30, 3) => 1,
                    (false, 0x30, 5) => u16::from_be_bytes([cmd[2] & 3, cmd[3]]) as usize,
                    _ => continue,
                };
                let title = cmd[5] as usize;
                if title == 0 || chapter == 0 {
                    continue;
                }
                let Some((_, target)) = titles.iter().find(|(id, _)| *id == title) else {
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
                session.pending.push((rows.len(), trial.general, i + 1));
                if let Some(area) = bounds(b) {
                    let group = (b[0] >> 6) as usize;
                    if group > 0
                        && let Some(code) = u32at(sector, 0xa3 + 8 * (group - 1))
                    {
                        highlights.push((rows.len(), code));
                    }
                    buttons.push((rows.len(), area))
                }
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
            if let Some(slot) = picture.as_deref_mut()
                && !buttons.is_empty()
            {
                let start = sector_no * 2048;
                let remaining = &data[start..];
                let end = remaining
                    .chunks_exact(2048)
                    .skip(1)
                    .position(|s| {
                        s[38..45] == [0, 0, 1, 0xbf, 3, 0xd4, 0]
                            && (s[1031 + 24..1031 + 28] != sector[1031 + 24..1031 + 28]
                                || s[0x8e] & 3 == 1)
                    })
                    .map_or(remaining.len() / 2048, |n| n + 1)
                    * 2048;
                if let Some((mut m, video)) = crate::demux::ts::menu_picture(&remaining[..end]) {
                    buttons.retain(|(_, r)| r[2] <= m.w && r[3] <= m.h);
                    if !buttons.is_empty() {
                        *slot = Some(MenuPicture {
                            width: m.w,
                            height: m.h,
                            rgb: m.frames.remove(0),
                            animation: MenuAnimation::new(video, m.fps),
                            overlay: navigation
                                .get_or_init(|| read(source))
                                .as_deref()
                                .and_then(|ifo| menu_chain(ifo, global, 1))
                                .and_then(|chain| {
                                    MenuOverlay::read(
                                        chain,
                                        &remaining[..end],
                                        (m.w, m.h),
                                        highlights,
                                    )
                                }),
                            buttons,
                        });
                    }
                }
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
        general: Default::default(),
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

#[test]
fn program_bounds() {
    let mut r = Registers::default();
    assert!(r.clone().run(&[0, 1, 0, 0, 0, 0, 0, 1], 1).is_none());
    assert!(r.clone().run(&[0, 1, 0, 0, 0, 0, 0, 0], 1).is_none());
    assert!(r.clone().run(&[0x30, 0x32, 0, 0, 0, 1, 0, 1], 1).is_none());
    assert!(r.clone().run(&[0x71, 0, 0, 16, 0, 1, 0, 0], 1).is_none());
    let code = [
        0x71, 0, 0, 0, 255, 255, 0, 0, 0x73, 0, 0, 0, 0, 1, 0, 0, 0, 0xa1, 0, 0, 255, 255, 0, 4,
        0x30, 2, 0, 0, 0, 1, 0, 0,
    ];
    assert_eq!(r.run(&code, 1), Some(&code[24..]));
}
