//! Manage queue tabs, filters, saved lists and bookmarks.

use super::*;
use std::path::Path;
mod confirm;
mod edits;
pub(super) use confirm::Decision;
pub(super) use edits::SaveTarget;
#[derive(Default)]
struct Tab {
    edits: edits::Edits,
    name: String,
    paths: Vec<PathBuf>,
    idx: usize,
    position: Option<f64>,
    /// The first file that the list shows.
    offset: usize,
    query: String,
    filter: usize,
}
#[derive(Default)]
pub(super) struct Library {
    edits: edits::Edits,
    closed: Vec<Tab>,
    pending_action: Option<confirm::Pending>,
    pub saving: bool,
    pub exit: bool,
    /// The queues that are not shown, and where the shown one stands.
    parked: Vec<Tab>,
    place: usize,
    pub name: String,
    pub query: String,
    pub filter: usize,
    pub input: String,
    pub saved: Vec<PathBuf>,
    pub smart: bool,
    pub marks: Vec<Bookmark>,
    pub pending: Option<f64>,
}
type Bookmark = (String, PathBuf, f64);
pub(super) struct Saved {
    name: String,
    rule: Option<(usize, String)>,
}
const MAX_BOOKMARKS: usize = 1000;

fn read_bookmarks(file: &Path) -> Result<Vec<Bookmark>, String> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("Cannot read bookmarks · {e}")),
    };
    let mut entries = vec![];
    for (i, line) in text.lines().take(MAX_BOOKMARKS).enumerate() {
        let mut fields = line.split('\t');
        let time = fields
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.);
        let name = fields.next().filter(|s| !s.is_empty());
        let path = fields.next().filter(|s| !s.is_empty());
        let (Some(t), Some(name), Some(path), None) = (time, name, path, fields.next()) else {
            return Err(format!("Invalid bookmark on line {}", i + 1));
        };
        entries.push((name.into(), path.into(), t));
    }
    Ok(entries)
}

fn add_bookmark(
    file: &Path,
    name: String,
    path: &Path,
    time: f64,
) -> Result<Vec<Bookmark>, String> {
    let path = files::saved_path(path)?;
    if path.to_str().is_none_or(|v| v.contains(['\r', '\n', '\t'])) {
        return Err("Invalid bookmark path".into());
    }
    // Ctrl+B can be the first command of a new session. The menu's copy may
    // be empty or another window may have saved a bookmark since it was read.
    let mut entries = read_bookmarks(file)?;
    entries.insert(0, (name, path, time));
    entries.truncate(MAX_BOOKMARKS);
    let data = entries
        .iter()
        .map(|(title, path, t)| format!("{t}\t{title}\t{}\n", path.display()))
        .collect::<String>();
    files::atomic(file, &data).map_err(|e| e.to_string())?;
    Ok(entries)
}

pub const FILTERS: [&str; 4] = ["All", "Audio", "Video", "Images"];
pub(super) fn category(p: &Path) -> usize {
    match extension(p).as_str() {
        ext if super::associations::image_extension(ext) => 3,
        "mp4" | "ivf" | "ts" | "mpg" | "mpeg" | "vob" | "m1v" | "m2v" | "m2ts" | "mts" | "mov"
        | "mkv" | "avi" | "y4m" | "264" | "h264" | "h265" | "265" | "hevc" | "avc" | "divx"
        | "flv" | "m4v" | "3gp" | "3g2" | "h263" | "263" | "webm" | "wmv" | "asf" | "ogv"
        | "ogm" | "mxf" | "dv" | "dif" | "vvc" | "h266" | "266" | "obu" | "dnxhd" | "dnxhr" => 2,
        _ => 1,
    }
}
fn natural(p: &Path) -> String {
    let mut key = String::new();
    let mut number = String::new();
    for c in filename(p).to_lowercase().chars().chain(['\0']) {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        if !number.is_empty() {
            key.push_str(&format!("{:0>20}", number));
            number.clear()
        }
        key.push(c);
    }
    key
}
impl Library {
    pub fn accepts(&self, path: &Path) -> bool {
        if self.filter != 0 && category(path) != self.filter {
            return false;
        }
        self.query.is_empty() || editor::matches_all(&filename(path), &self.query)
    }
    /// Name and number of files of every queue, given those of the shown one.
    pub fn tabs(&self, files: usize) -> Vec<(&str, usize)> {
        let mut all: Vec<_> = self
            .parked
            .iter()
            .map(|v| (v.name.as_str(), v.paths.len()))
            .collect();
        all.insert(self.place, (self.title(), files));
        all
    }
    pub fn place(&self) -> usize {
        self.place
    }
    /// The queue behind the shown one, or the first.
    pub fn following(&self) -> usize {
        (self.place + 1) % (self.parked.len() + 1)
    }
    pub fn title(&self) -> &str {
        if self.name.is_empty() {
            "Queue 1"
        } else {
            &self.name
        }
    }
}
impl Player {
    /// Show another queue, or a new one.
    pub(super) fn switch_tab(&mut self, to: Option<usize>) {
        let count = self.ui.lib.parked.len() + 1;
        if to.is_some_and(|i| i >= count || i == self.ui.lib.place) {
            return;
        }
        self.remember();
        let old = self.park_current();
        let lib = &mut self.ui.lib;
        lib.parked.insert(lib.place, old);
        if let Some(i) = to {
            let tab = lib.parked.remove(i);
            return self.show_tab(i, tab);
        }
        let mut names = (1..).map(|n| format!("Queue {n}"));
        let name = names.find(|n| lib.parked.iter().all(|t| t.name != *n));
        let tab = Tab {
            name: name.unwrap_or_default(),
            ..Default::default()
        };
        self.show_tab(count, tab)
    }
    fn show_tab(&mut self, place: usize, tab: Tab) {
        // Both switching and closing the active tab change the import owner.
        self.cancel_import();
        self.clear();
        let lib = &mut self.ui.lib;
        lib.place = place;
        lib.name = tab.name;
        lib.edits = tab.edits;
        lib.query = tab.query;
        lib.filter = tab.filter;
        self.list = tab.paths;
        self.ui.offset = tab.offset;
        if !self.list.is_empty() {
            let idx = tab.idx.min(self.list.len() - 1);
            self.load(idx);
            if self.idx == idx && tab.position.is_some() {
                self.ui.lib.pending = tab.position;
            }
        }
    }
    /// Close a queue. Only when it is the shown one does the player change.
    pub(super) fn close_tab(&mut self, i: usize) {
        let lib = &mut self.ui.lib;
        if lib.parked.is_empty() {
            self.msg = "Keep one queue open".into()
        } else if i == lib.place {
            self.remember();
            let old = self.park_current();
            let lib = &mut self.ui.lib;
            lib.remember_closed(old);
            let next = i.min(lib.parked.len() - 1);
            let tab = lib.parked.remove(next);
            self.show_tab(next, tab)
        } else if i <= lib.parked.len() {
            let old = lib.parked.remove(i - usize::from(i > lib.place));
            lib.remember_closed(old);
            lib.place -= usize::from(i < lib.place)
        }
    }
    /// Take one file out of the queue. The others go on as they are.
    pub(super) fn drop_file(&mut self, i: usize) {
        self.list.remove(i);
        self.idx -= usize::from(i < self.idx);
        self.reset_order()
    }
    pub(super) fn sort_list(&mut self, kind: usize) {
        let mut items = std::mem::take(&mut self.list)
            .into_iter()
            .enumerate()
            .collect::<Vec<_>>();
        match kind {
            0 => items.sort_by_cached_key(|(_, p)| filename(p).to_lowercase()),
            1 => items.sort_by_cached_key(|(_, p)| (episode(p), natural(p))),
            2 => items.sort_by_cached_key(|(_, p)| extension(p)),
            _ => items.reverse(),
        }
        self.idx = items.iter().position(|v| v.0 == self.idx).unwrap_or(0);
        self.list = items.into_iter().map(|v| v.1).collect();
        self.ui.offset = 0;
        self.reset_order();
    }
}
mod lists;
#[test]
fn episodes() {
    let mut paths = ["S1E10.mp4", "S2E3.mp4", "S1E2.mp4"].map(PathBuf::from);
    paths.sort_by_cached_key(|p| natural(p));
    assert_eq!(filename(&paths[0]), "S1E2.mp4");
    let lib = Library {
        filter: 2,
        query: "s1".into(),
        ..Default::default()
    };
    assert!(lib.accepts(&paths[0]));
    assert!(!lib.accepts(&paths[2]));
}

#[derive(Default)]
pub(super) struct Watch {
    pub root: Option<PathBuf>,
    last: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
    seen: std::collections::HashSet<PathBuf>,
}
impl Player {
    pub(super) fn toggle_watch(&mut self) {
        if self.ui.watch.root.is_some() {
            self.ui.watch = Watch::default();
            self.msg = "Folder monitoring off".into();
            return;
        }
        let Some(root) = self
            .list
            .get(self.idx)
            .filter(|v| !bear_player::network::remote(v))
            .and_then(|v| std::path::absolute(v).ok())
            .and_then(|v| v.parent().map(PathBuf::from))
        else {
            self.msg = "Open a local file first".into();
            return;
        };
        self.msg = format!("Watching {}", root.display());
        self.ui.watch = Watch {
            root: Some(root),
            seen: self
                .list
                .iter()
                .filter(|p| !bear_player::network::remote(p))
                .filter_map(|p| std::path::absolute(p).ok())
                .collect(),
            ..Default::default()
        };
    }
    pub(super) fn refresh_folder(&mut self) {
        let watch = &mut self.ui.watch;
        let Some(root) = &watch.root else { return };
        if let Some(rx) = &watch.pending {
            match rx.try_recv() {
                Ok(entries) => {
                    let mut added = 0;
                    for p in entries {
                        if watch.seen.insert(p.clone()) && !self.list.contains(&p) {
                            self.list.push(p);
                            added += 1;
                        }
                    }
                    if added > 0 {
                        self.msg = format!("Added {added} files");
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => self.msg = "Folder scan interrupted".into(),
            }
            watch.pending = None;
        }
        if watch
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
        {
            return;
        }
        let path = root.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        watch.last = Some(Instant::now());
        watch.pending = Some(rx);
        std::thread::spawn(move || {
            if let Ok(paths) = files::folder(&path) {
                let _ = tx.send(paths);
            }
        });
    }
}
pub fn episode(path: &Path) -> Option<(u32, u32)> {
    let name = path.file_stem()?.to_string_lossy().to_ascii_lowercase();
    for part in name.split(|c: char| !c.is_ascii_alphanumeric()) {
        let split = part
            .strip_prefix('s')
            .and_then(|v| v.split_once('e'))
            .or_else(|| part.split_once('x'));
        if let Some((a, b)) = split
            && a.len() <= 2
            && b.len() <= 3
            && let (Ok(s), Ok(e)) = (a.parse(), b.parse())
        {
            return Some((s, e));
        }
    }
    None
}
#[test]
fn episode_names() {
    assert_eq!(episode(Path::new("Planet.S2E03.1080p.mp4")), Some((2, 3)));
    assert_eq!(episode(Path::new("Planet 1x12.mkv")), Some((1, 12)));
    assert_eq!(episode(Path::new("1920x1080.mkv")), None);
}

#[test]
fn bookmarks_survive_a_new_session() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bookmarks.txt");
    let path = Path::new("movie.mkv");
    add_bookmark(&file, "First".into(), path, 1.25).unwrap();
    // No menu discovery, and no in-memory list from the previous session.
    add_bookmark(&file, "Second".into(), path, 2.5).unwrap();
    let absolute = std::path::absolute(path).unwrap();
    assert_eq!(
        read_bookmarks(&file).unwrap(),
        vec![
            ("Second".into(), absolute.clone(), 2.5),
            ("First".into(), absolute, 1.25),
        ]
    );
    // A failed read must not be treated like an empty first run.
    let broken = "1\tOne\tmovie.mkv\ninvalid\tTwo\tmovie.mkv\n";
    fs::write(&file, broken).unwrap();
    assert!(add_bookmark(&file, "Third".into(), path, 3.).is_err());
    assert_eq!(fs::read_to_string(file).unwrap(), broken);
}

#[test]
fn network_bookmark_keeps_url() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("bookmarks.txt");
    let url = "https://example.org/videos/a%20b.mp4?one=1&two=2";
    add_bookmark(&file, "Scene".into(), Path::new(url), 4.5).unwrap();
    let marks = read_bookmarks(&file).unwrap();
    assert_eq!(marks[0].1.to_str(), Some(url));
    assert!(bear_player::network::remote(&marks[0].1));
    assert_eq!(marks[0].2, 4.5);
}

/// The title row of the queue and its menus, as a person uses them.
#[cfg(test)]
pub fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font, files: Vec<PathBuf>) {
    let press = |p: &mut Player, c: &mut WindowCanvas, wanted: &dyn Fn(&Action) -> bool| {
        p.point(Instant::now());
        view::draw(c, font, p).unwrap();
        let area = p.ui.buttons.iter().rev().find(|b| wanted(&b.1)).unwrap().0;
        let action = p.hit(area.center().x, area.center().y).unwrap();
        assert!(wanted(&action));
        p.action(action, c).unwrap()
    };
    let menu = |m| move |a: &Action| matches!(a, Action::Menu(v) if *v == m);
    p.ingest(files.clone(), true);
    p.wait_ready();
    p.action(Action::Track(1), c).unwrap();
    p.wait_ready();
    p.seek(0.01);
    p.wait_ready();
    // Another file goes, and the player does not notice.
    let pos = p.pos;
    press(p, c, &|a| matches!(a, Action::Drop(0)));
    assert!(p.list == files[1..] && p.idx == 0 && p.pos == pos && p.media.is_some());
    press(p, c, &|a| matches!(a, Action::Drop(1)));
    assert!(p.list == files[1..2] && p.idx == 0 && p.pos == pos);
    // A new queue, and the way back.
    press(p, c, &menu(Menu::Tabs));
    press(p, c, &|a| matches!(a, Action::Tab(None)));
    assert!(p.list.is_empty() && p.media.is_none());
    view::draw(c, font, p).unwrap();
    assert_eq!(p.ui.lib.tabs(0), [("Queue 1", 1), ("Queue 2", 0)]);
    p.ingest(files.clone(), false);
    p.wait_ready();
    press(p, c, &menu(Menu::Tabs));
    press(p, c, &|a| matches!(a, Action::Tab(Some(0))));
    p.wait_ready();
    assert!(p.list == files[1..2] && p.ui.lib.title() == "Queue 1");
    assert!(p.ui.history.file.is_none());
    assert_eq!(p.pos, pos, "private queues must resume without history");
    p.action(p.shortcut(K::Tab, sdl2::keyboard::Mod::LCTRLMOD), c)
        .unwrap();
    p.wait_ready();
    assert!(p.list == files && p.ui.lib.place() == 1);
    // Closing one that is not shown changes nothing else. Its name is free.
    press(p, c, &menu(Menu::Tabs));
    press(p, c, &|a| matches!(a, Action::CloseTab(0)));
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.action(Action::Hide, c).unwrap();
    assert_eq!(p.ui.lib.place(), 1);
    p.action(Action::CloseTab(0), c).unwrap();
    p.action(Action::Resolve(Decision::Discard), c).unwrap();
    assert!(p.list == files && p.media.is_some() && p.ui.lib.place() == 0);
    p.switch_tab(None);
    assert_eq!(p.ui.lib.tabs(0), [("Queue 2", files.len()), ("Queue 1", 0)]);
    close_importing_tab(p, &files);
    p.wait_ready();
    assert!(p.list == files && p.ui.lib.title() == "Queue 2");
    p.close_tab(0);
    assert!(p.list == files && p.msg == "Keep one queue open");
    // The menus beside the menu of the queue, also in the lowest window.
    let size = c.window().size();
    for (w, h) in [size, (860, 480)] {
        c.window_mut().set_size(w, h).unwrap();
        for layout in [Layout::Split, Layout::Compact, Layout::Cinema] {
            p.action(Action::View(layout), c).unwrap();
            for side in [dials::Side::Sort, dials::Side::Saved, dials::Side::Marks] {
                p.action(Action::Hide, c).unwrap();
                p.action(Action::Menu(Menu::Library), c).unwrap();
                press(p, c, &|a| matches!(a, Action::Beside(s) if *s == side));
                view::draw(c, font, p).unwrap();
                assert!(!p.ui.long);
                let window = Rect::new(0, 0, w, h);
                let (area, beside) = p.ui.beside.areas.unwrap();
                assert!(window.contains_rect(area) && window.contains_rect(beside.unwrap()));
            }
            p.action(Action::Hide, c).unwrap();
        }
    }
    c.window_mut().set_size(size.0, size.1).unwrap();
    p.action(Action::View(Layout::Split), c).unwrap();
    // The filter, and an address for the end of the queue.
    p.action(Action::Filter(1), c).unwrap();
    view::draw(c, font, p).unwrap();
    let shown = |p: &Player| p.ui.buttons.iter().any(|b| matches!(b.1, Action::Track(_)));
    assert!(!shown(p));
    p.action(Action::Filter(0), c).unwrap();
    press(p, c, &menu(Menu::AddTo));
    press(p, c, &|a| matches!(a, Action::AddAddress));
    view::draw(c, font, p).unwrap();
    p.ui.url = "http://127.0.0.1:9/a.mp3".into();
    p.action(Action::Connect(false), c).unwrap();
    p.drain_storage().unwrap();
    assert!(p.list.len() == files.len() + 1 && p.list[..files.len()] == files);
    p.action(Action::Menu(Menu::Network), c).unwrap();
    assert!(!p.ui.append);
    p.action(Action::Hide, c).unwrap();

    check_exit(p, &files, c);
    queue_history(p, c, &files);
}

#[cfg(test)]
fn queue_history(p: &mut Player, c: &mut WindowCanvas, files: &[PathBuf]) {
    // Path-based history must not leak a seek into a different queue.
    let dir = tempfile::tempdir().unwrap();
    p.ui.history.file = Some(dir.path().join("history.txt"));
    p.ingest(vec![files[1].clone()], true);
    p.wait_ready();
    p.seek(3.5);
    // The Ctrl+B shortcut can be used before the bookmarks menu is opened.
    for name in ["Previous session", "Now"] {
        p.ui.lib = Library::default();
        p.action(p.shortcut(K::B, sdl2::keyboard::Mod::LCTRLMOD), c)
            .unwrap();
        assert!(p.ui.menu == Some(Menu::Bookmark));
        p.ui.lib.input = name.into();
        p.action(Action::Store(true), c).unwrap();
    }
    p.discover();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.lib.marks.len(), 2);
    assert_eq!(p.ui.lib.marks[1].0, "Previous session");
    p.switch_tab(None);
    p.ingest(vec![files[1].clone()], true);
    p.wait_ready();
    p.seek(8.25);
    resume_bookmark(p, c);
    p.seek(8.25);
    p.switch_tab(Some(0));
    p.wait_ready();
    assert_eq!(p.pos, 3.5);
    // Switch away and back before the worker's result is applied.
    p.switch_tab(Some(1));
    p.switch_tab(Some(0));
    p.switch_tab(Some(1));
    p.wait_ready();
    assert_eq!(p.pos, 8.25);
    // Only the user scrolls the list, whichever file begins to play.
    p.list = vec![files[1].clone(); 60];
    p.ui.offset = 7;
    p.load(30);
    p.wait_ready();
    assert_eq!((p.idx, p.ui.offset), (30, 7));
    p.switch_tab(Some(0));
    p.wait_ready();
    assert_eq!(p.ui.offset, 0);
    p.switch_tab(Some(1));
    p.wait_ready();
    assert_eq!((p.idx, p.ui.offset), (30, 7));
    p.ui.history.file = None;
}

#[cfg(test)]
fn resume_bookmark(p: &mut Player, c: &mut WindowCanvas) {
    // Carry a bookmark through both the worker and a replacement prompt.
    p.record_edit();
    p.action(Action::Mark(1), c).unwrap();
    assert_eq!(p.ui.lib.pending, None);
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.action(Action::Resolve(Decision::Discard), c).unwrap();
    p.wait_ready();
    assert_eq!(p.pos, 3.5);
}

#[cfg(test)]
fn close_importing_tab(p: &mut Player, files: &[PathBuf]) {
    // No event loop tick between submission and close. Even a finished
    // worker must not deliver to the tab that replaces this one.
    p.ingest(vec![files[0].clone()], true);
    p.ingest(vec![files[2].clone()], false);
    let (tx, answer) = std::sync::mpsc::channel();
    p.ui.asking = Some(Asking {
        target: p.ui.lib.save_target(),
        dialog: Dialog::Add,
        answer,
        list: vec![],
        file: None,
    });
    p.close_tab(1);
    tx.send(Ok(vec![files[0].clone()])).unwrap();
    p.answer();
    p.drain_storage().unwrap();
    assert_eq!(p.list, files);
}

#[cfg(test)]
fn check_exit(p: &mut Player, files: &[PathBuf], c: &mut WindowCanvas) {
    let old = p.list.clone();
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("pending.m3u");
    fs::write(&source, "https://example.invalid/music.mp3\n").unwrap();
    p.ingest(vec![source], false);
    assert!(!p.confirm_exit(true));
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    assert!(p.ui.pending_playlist.is_none());
    p.action(Action::Hide, c).unwrap();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Playlist));
    p.action(Action::Hide, c).unwrap();
    assert!(!p.confirm_exit(false));
    assert_eq!(p.ui.menu, Some(Menu::Unsaved));
    p.save_cancelled();
    assert_eq!(p.list, old);
    p.revision(false);
    assert_eq!(p.list, files);
    p.revision(true);
    assert_eq!(p.list, old);
    p.playlist_saved();
    assert!(p.confirm_exit(false));
}
