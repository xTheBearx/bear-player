//! Resolve DVD menu commands and highlight regions without activating them.

use super::*;
use std::cell::OnceCell;

const SIZE: usize = 2048;
const PACKET: [u8; 7] = [0, 0, 1, 0xbf, 3, 0xd4, 0];
type Sector = [u8; SIZE];
type Titles = Vec<DiscEntry>;
type Choice = (Destination, Bank);

pub(super) fn collect_menu(
    path: &Path,
    seconds: f64,
    mut picture: Option<&mut Option<MenuPicture>>,
    session: &mut Navigation,
) -> Vec<Destination> {
    let Some((ifo, mut state, count)) = playback(path, seconds, session) else {
        return vec![];
    };
    let mut rows = angles(ifo, state.title, count);
    let manager = sibling(ifo, "VIDEO_TS.IFO".into());
    for (global, source) in [(true, manager.as_path()), (false, ifo)] {
        let Some(titles) = numbered_titles(source) else {
            continue;
        };
        if global {
            state.volume_title = disc_number(&titles, ifo, state.title);
        }
        let menu = Menu::new((path, source), global, titles, &state);
        let image = menu.scan(&mut rows, session, picture.is_some());
        if let (Some(slot), Some(image)) = (picture.as_deref_mut(), image) {
            *slot = Some(image);
        }
    }
    rows
}

fn playback<'a>(
    path: &'a Path,
    seconds: f64,
    session: &Navigation,
) -> Option<(&'a Path, Registers, usize)> {
    let ifo = path.parent()?;
    if !ifo.extension()?.eq_ignore_ascii_case("ifo") {
        return None;
    }
    let (n, angle) = selection(path)?;
    let title = parse(&read(ifo)?, n, angle)?;
    let state = Registers {
        angle,
        title: n,
        general: session.general,
        volume_title: None,
        chapter: title
            .chapters
            .partition_point(|(t, _)| *t <= seconds.max(0.)),
    };
    Some((ifo, state, title.angles))
}

fn angles(ifo: &Path, n: usize, count: usize) -> Vec<Destination> {
    let mut rows = Vec::new();
    for angle in 1..=count {
        let name = if angle == 1 {
            format!("Title {n:02}.dvd")
        } else {
            format!("Title {n:02} Angle {angle}.dvd")
        };
        rows.push((format!("Title {n} · Angle {angle}"), ifo.join(name), 0.));
    }
    rows
}

type DiscEntry = (usize, PathBuf);

pub(super) fn disc_number(list: &[DiscEntry], ifo: &Path, title: usize) -> Option<usize> {
    let mut matches = list.iter().filter(|(_, p)| {
        let selected = selection(p).map(|v| v.0);
        p.parent() == Some(ifo) && selected == Some(title)
    });
    let number = matches.next()?.0;
    // Duplicate references cannot be distinguished from the path.
    matches.next().is_none().then_some(number)
}

struct Menu<'a> {
    global: bool,
    source: &'a Path,
    path: &'a Path,
    titles: Titles,
    state: &'a Registers,
    navigation: OnceCell<Option<Vec<u8>>>,
}

impl<'a> Menu<'a> {
    fn new(
        (path, source): (&'a Path, &'a Path),
        global: bool,
        titles: Titles,
        state: &'a Registers,
    ) -> Self {
        Self {
            global,
            source,
            path,
            titles,
            state,
            navigation: OnceCell::new(),
        }
    }

    fn navigation(&self) -> Option<&[u8]> {
        self.navigation.get_or_init(|| read(self.source)).as_deref()
    }

    fn scan(
        &self,
        rows: &mut Vec<Destination>,
        session: &mut Navigation,
        picture: bool,
    ) -> Option<MenuPicture> {
        let stem = self.source.file_stem()?.to_str()?.to_ascii_uppercase();
        let vob = sibling(self.source, format!("{stem}.VOB"));
        let mut data = vec![];
        File::open(vob)
            .ok()?
            .take(4 << 20)
            .read_to_end(&mut data)
            .ok()?;
        let sectors = data.as_chunks::<SIZE>().0;
        let at = sectors
            .iter()
            .position(|s| s[38..45] == PACKET && s[0x8e] & 3 != 0)?;
        let buttons = self.buttons(&sectors[at], rows, session);
        if !picture || buttons.areas.is_empty() {
            return None;
        }
        let bytes = menu_length(&sectors[at..]);
        let start = at * SIZE;
        self.render(&data[start..start + bytes], buttons)
    }

    fn buttons(
        &self,
        sector: &Sector,
        rows: &mut Vec<Destination>,
        session: &mut Navigation,
    ) -> Buttons {
        let mut buttons = Buttons::default();
        let count = (sector[0x9e] & 63).min(36) as usize;
        let entries = sector[0xbb..].as_chunks::<18>().0;
        for (i, b) in entries.iter().take(count).enumerate() {
            let Some((target, bank)) = self.resolve(&b[10..], i + 1) else {
                continue;
            };
            session.pending.push((rows.len(), bank, i + 1));
            buttons.add(rows.len(), b, sector);
            rows.push(target);
        }
        buttons
    }

    fn resolve(&self, cmd: &[u8], button: usize) -> Option<Choice> {
        let mut trial = self.state.clone();
        let cmd = if cmd[..2] == [0x20, 4] {
            let chain = u16at(cmd, 6)?;
            let code = precommands(self.navigation()?, self.global, chain)?;
            trial.run(code, button)?
        } else if self.state.allows(cmd, button) {
            cmd
        } else {
            return None;
        };
        let (title, chapter) = jump(self.global, cmd)?;
        let (_, target) = self.titles.iter().find(|(id, _)| *id == title)?;
        let path = destination(self.path, target);
        let (n, angle) = selection(path)?;
        let selected = parse(&read(path.parent()?)?, n, angle)?;
        let time = selected.chapters.get(chapter - 1)?.0;
        let kind = if self.global { "Disc" } else { "Root" };
        let dest = format!("Title {title} / Chapter {chapter}");
        let label = format!("{kind} {button} · {dest}");
        Some(((label, path.to_owned(), time), trial.general))
    }

    fn render(&self, data: &[u8], mut map: Buttons) -> Option<MenuPicture> {
        let (mut m, video) = crate::demux::ts::menu_picture(data)?;
        map.areas.retain(|(_, r)| r[2] <= m.w && r[3] <= m.h);
        if map.areas.is_empty() {
            return None;
        }
        let canvas = (m.w, m.h);
        let highlights = map.highlights;
        let overlay = self
            .navigation()
            .and_then(|ifo| menu_chain(ifo, self.global, 1))
            .and_then(|pgc| MenuOverlay::read(pgc, data, canvas, highlights));
        Some(MenuPicture {
            width: m.w,
            height: m.h,
            rgb: m.frames.remove(0),
            animation: MenuAnimation::new(video, m.fps),
            overlay,
            buttons: map.areas,
        })
    }
}

fn jump(global: bool, cmd: &[u8]) -> Option<(usize, usize)> {
    let chapter = match (global, cmd[0], cmd[1] & 15) {
        (true, 0x30, 2) | (false, 0x30, 3) => 1,
        (false, 0x30, 5) => u16::from_be_bytes([cmd[2] & 3, cmd[3]]) as usize,
        _ => return None,
    };
    let title = cmd[5] as usize;
    (title > 0 && chapter > 0).then_some((title, chapter))
}

fn destination<'a>(playing: &'a Path, target: &'a Path) -> &'a Path {
    // A chapter button within this title keeps the selected angle.
    let title = |p: &Path| selection(p).map(|a| a.0);
    if target.parent() == playing.parent() && title(playing) == title(target) {
        playing
    } else {
        target
    }
}

fn menu_length(sectors: &[Sector]) -> usize {
    let id = &sectors[0][1055..1059];
    let end = sectors.iter().skip(1).position(|s| {
        let reset = &s[1055..1059] != id || s[0x8e] & 3 == 1;
        s[38..45] == PACKET && reset
    });
    end.map_or(sectors.len(), |n| n + 1) * SIZE
}

#[derive(Default)]
struct Buttons {
    areas: Vec<(usize, [usize; 4])>,
    highlights: Vec<(usize, usize)>,
}

impl Buttons {
    fn add(&mut self, row: usize, b: &[u8; 18], sector: &Sector) {
        let Some(area) = bounds(b) else { return };
        let group = (b[0] >> 6) as usize;
        if group > 0
            && let Some(code) = u32at(sector, 0xa3 + 8 * (group - 1))
        {
            self.highlights.push((row, code));
        }
        self.areas.push((row, area));
    }
}

fn bounds(b: &[u8; 18]) -> Option<[usize; 4]> {
    let axis = |i: usize| {
        let start = ((b[i] as usize & 63) << 4) | (b[i + 1] >> 4) as usize;
        let end = (((b[i + 1] as usize & 3) << 8) | b[i + 2] as usize) + 1;
        (start + 1 < end).then_some((start, end))
    };
    let (x, r) = axis(0)?;
    let (y, d) = axis(3)?;
    Some([x, y, r, d])
}

#[test]
fn chapter_buttons_keep_angles_only_on_the_current_title() {
    let ifo = Path::new("VTS_01_0.IFO");
    let rows = angles(ifo, 3, 2);
    let playing = &rows[1].1;
    assert_eq!(selection(playing), Some((3, 2)));
    assert_eq!(destination(playing, &rows[0].1), playing);
    let other = ifo.join("Title 04.dvd");
    assert_eq!(destination(playing, &other), other);
    let mut titles = vec![(7, rows[0].1.clone())];
    assert_eq!(disc_number(&titles, ifo, 3), Some(7));
    titles.push((8, rows[0].1.clone()));
    assert_eq!(disc_number(&titles, ifo, 3), None);
}

#[test]
fn only_valid_title_and_chapter_commands_create_rows() {
    let mut cmd = [0x30, 5, 0, 7, 0, 3, 0, 0];
    assert_eq!(jump(false, &cmd), Some((3, 7)));
    assert_eq!(jump(true, &cmd), None);
    cmd[3] = 0;
    assert_eq!(jump(false, &cmd), None);
    cmd[1] = 2;
    assert_eq!(jump(true, &cmd), Some((3, 1)));
    cmd[5] = 0;
    assert_eq!(jump(true, &cmd), None);
}

#[test]
fn animation_ends_on_a_new_cell_or_a_fresh_highlight() {
    let mut sectors = [[0; SIZE]; 3];
    for sector in &mut sectors {
        sector[38..45].copy_from_slice(&PACKET);
        sector[0x8e] = 2;
    }
    assert_eq!(menu_length(&sectors), SIZE * 3);
    sectors[2][1058] = 1;
    assert_eq!(menu_length(&sectors), SIZE * 2);
    sectors[1][0x8e] = 1;
    assert_eq!(menu_length(&sectors), SIZE);
}
