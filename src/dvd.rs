// Linear DVD-Video titles. Sector addresses are relative to the title VOBS,
// never to the VIDEO_TS directory, the menu VOB, or a raw device.
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
mod disc;
mod registers;
mod title;
pub(crate) use disc::Disc;
use registers::Registers;
use title::parse;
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
/// Read a disc or title-set IFO file and return the virtual paths that select
/// its titles. Returns `None` if no titles can be resolved.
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
    /// Resolve menu destinations and an optional picture at the given playback
    /// time in seconds. Replaces pending button choices for this session.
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
    /// Commit the pending action for a zero-based destination index. Clears
    /// pending choices even if the index has no matching action.
    pub fn activate(&mut self, index: usize) {
        if let Some((_, bank, button)) = self.pending.iter().find(|entry| entry.0 == index) {
            self.general = *bank;
            self.button = *button;
        }
        self.pending.clear();
    }
    /// Select a title and run its entry commands. A resolved jump returns a
    /// virtual title path and start time in seconds.
    pub fn enter(&mut self, path: &Path) -> Option<(PathBuf, f64)> {
        self.select_disc(path);
        self.branch(path, false)
    }
    /// Run the title's exit commands in this session. Returns the next virtual
    /// path and time in seconds if a jump can be resolved.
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

/// Return menu labels, title paths and positions in seconds at the beginning of
/// playback. The list can be empty.
pub fn menu(path: &Path) -> Vec<(String, PathBuf, f64)> {
    menu_at(path, 0.)
}

/// Resolve direct menu jumps against the playback state at menu open.
pub fn menu_at(path: &Path, seconds: f64) -> Vec<(String, PathBuf, f64)> {
    collect_menu(path, seconds, None, &mut Navigation::default())
}

/// Menu label, virtual title path and start position in seconds.
pub type Destination = (String, PathBuf, f64);
/// Current DVD menu image and the regions that activate destinations.
pub struct MenuPicture {
    /// Width of the image in pixels.
    pub width: usize,
    /// Height of the image in pixels.
    pub height: usize,
    /// Current picture in row-major RGB bytes.
    pub rgb: Vec<u8>,
    /// Destination indices and rectangles in source pixels, ordered left, top,
    /// right, bottom. The right and bottom edges are exclusive.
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
            .zip(chain.get(0xa4..0xe4)?.as_chunks::<4>().0.iter())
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
    /// Take ownership of a still RGB picture and its button map. Provide three
    /// bytes per pixel and rectangles within the supplied dimensions.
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
    /// Advance animation using elapsed time since opening the menu. Returns
    /// true when a new picture is ready to display.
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

/// Resolve destinations and an optional menu picture at a time in seconds using
/// a fresh navigation session.
pub fn presentation(path: &Path, seconds: f64) -> (Vec<Destination>, Option<MenuPicture>) {
    Navigation::default().presentation(path, seconds)
}

mod buttons;
use buttons::collect_menu;

#[cfg(test)]
mod tests;
