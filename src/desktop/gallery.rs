//! Browse a local photo folder without blocking playback or replacing a queue.
use super::*;
use std::{path::Path, thread::JoinHandle};

mod draw;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::exercise;

const COLUMNS: usize = 4;
const PAGE: usize = COLUMNS * 3;
const LIMIT: usize = 8192;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Effect {
    #[default]
    None,
    Fade,
    Dissolve,
    Random,
}

#[derive(Clone, Copy)]
pub(super) enum Command {
    Browse,
    Choose(Effect),
    Open(usize),
    Previous,
    Next,
    Close,
}

#[derive(Default)]
pub(super) struct Gallery {
    pub effect: Effect,
    browser: Option<Browser>,
    worker: Option<JoinHandle<Answer>>,
    generation: u64,
}

struct Browser {
    source: PathBuf,
    resume: bool,
    selected: usize,
    files: Vec<PathBuf>,
    status: String,
    tiles: [Option<Vec<u8>>; PAGE],
    scanning: bool,
}

enum Answer {
    Folder(u64, Result<Vec<PathBuf>, String>),
    Tile(u64, usize, Vec<u8>),
}

fn local(path: &Path) -> bool {
    let name = path.to_string_lossy();
    !name.contains("://")
        && !name.replace('/', "\\").starts_with(r"\\")
        && !bear_player::system::needs_consent(path, Path::new(""))
}

fn folder(source: &Path) -> Result<Vec<PathBuf>, String> {
    let path = std::path::absolute(source).map_err(|e| e.to_string())?;
    if !local(&path) {
        return Err("Open a local image first".into());
    }
    let parent = path.parent().ok_or("No image folder")?;
    let entries = fs::read_dir(parent).map_err(|e| e.to_string())?;
    let mut files = vec![];
    for entry in entries.take(LIMIT).flatten() {
        let name = entry.path();
        if associations::image_extension(&extension(&name))
            && local(&name)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            files.push(name);
        }
    }
    files.sort_by_cached_key(|p| filename(p).to_lowercase());
    Ok(files)
}

impl Browser {
    fn first(&self) -> usize {
        self.selected / PAGE * PAGE
    }

    fn select(&mut self, index: usize) {
        let first = self.first();
        self.selected = index.min(self.files.len().saturating_sub(1));
        if first != self.first() {
            self.tiles = Default::default();
        }
    }

    fn offset(&mut self, steps: isize) {
        self.select(self.selected.saturating_add_signed(steps));
    }

    fn navigate(&mut self, key: K) {
        match key {
            K::Left => self.offset(-1),
            K::Right => self.offset(1),
            K::Up => self.offset(-(COLUMNS as isize)),
            K::Down => self.offset(COLUMNS as isize),
            K::PageUp => self.offset(-(PAGE as isize)),
            K::PageDown => self.offset(PAGE as isize),
            K::Home => self.select(0),
            K::End => self.select(usize::MAX),
            _ => (),
        }
    }

    fn found(&mut self, result: Result<Vec<PathBuf>, String>) {
        self.scanning = false;
        self.status = match result {
            Err(e) => e,
            Ok(files) if files.is_empty() => "No images found".into(),
            Ok(files) => {
                self.files = files;
                let name = self.source.file_name();
                let i = self.files.iter().position(|p| p.file_name() == name);
                self.selected = i.unwrap_or(0);
                String::new()
            }
        };
    }

    fn answer(&mut self, answer: Answer, current: u64) {
        let page = self.selected / PAGE;
        match answer {
            Answer::Folder(id, result) if id == current => self.found(result),
            Answer::Tile(id, i, data) if id == current && i / PAGE == page => {
                self.tiles[i % PAGE] = Some(data);
            }
            _ => (),
        }
    }

    fn request(&self, id: u64) -> Option<std::io::Result<JoinHandle<Answer>>> {
        let task = std::thread::Builder::new().name("photo browser".into());
        if self.scanning {
            let path = self.source.clone();
            return Some(task.spawn(move || Answer::Folder(id, folder(&path))));
        }
        let offset = self.tiles.iter().position(Option::is_none)?;
        let index = self.first() + offset;
        let path = self.files.get(index)?.clone();
        Some(task.spawn(move || {
            let data = capture::thumbnail(&path).unwrap_or_default();
            Answer::Tile(id, index, data)
        }))
    }
}

impl Gallery {
    pub(super) fn active(&self) -> bool {
        self.browser.is_some()
    }

    fn tick(&mut self) {
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return;
        }
        let result = self.worker.take().map(|w| w.join());
        let Some(browser) = &mut self.browser else {
            return;
        };
        match result {
            Some(Ok(answer)) => browser.answer(answer, self.generation),
            Some(Err(_)) => browser.status = "Preview stopped".into(),
            None => (),
        }
        if !browser.scanning && !browser.status.is_empty() {
            return;
        }
        match browser.request(self.generation) {
            Some(Ok(worker)) => self.worker = Some(worker),
            Some(Err(e)) => {
                browser.scanning = false;
                browser.status = e.to_string();
            }
            None => (),
        }
    }
}

impl Player {
    pub(super) fn gallery_rows(&self) -> Vec<(String, Action, bool)> {
        let browse = Action::Gallery(Command::Browse);
        let mut rows = vec![("Browse folder thumbnails".into(), browse, false)];
        for (name, effect) in [
            ("None", Effect::None),
            ("Fade", Effect::Fade),
            ("Dissolve", Effect::Dissolve),
            ("Random", Effect::Random),
        ] {
            let action = Action::Gallery(Command::Choose(effect));
            let chosen = self.ui.gallery.effect == effect;
            rows.push((format!("Transition · {name}"), action, chosen));
        }
        rows
    }

    fn browse_images(&mut self) {
        let Some(path) = self.list.get(self.idx).filter(|p| local(p)) else {
            self.msg = "Open a local image first".into();
            return;
        };
        let browser = Browser {
            source: path.clone(),
            resume: self.playing,
            selected: 0,
            files: vec![],
            status: "Looking for pictures…".into(),
            tiles: Default::default(),
            scanning: true,
        };
        self.let_go();
        self.ui.buttons.clear();
        self.ui.titles.clear();
        let gallery = &mut self.ui.gallery;
        gallery.generation = gallery.generation.wrapping_add(1);
        gallery.browser = Some(browser);
        self.playing = false;
        self.audio.pause();
        gallery.tick();
    }

    fn close_browser(&mut self, index: Option<usize>) {
        let Some(browser) = self.ui.gallery.browser.take() else {
            return;
        };
        self.ui.buttons.clear();
        if self.list.get(self.idx) != Some(&browser.source) {
            return;
        }
        self.playing = browser.resume;
        if let Some(path) = index.and_then(|i| browser.files.get(i)) {
            let slot = self.list.iter().position(|p| p == path);
            let idx = slot.unwrap_or_else(|| {
                self.list.push(path.clone());
                self.list.len() - 1
            });
            self.load(idx);
        }
    }

    pub(super) fn gallery_tick(&mut self) {
        let current = self.list.get(self.idx);
        if let Some(browser) = &self.ui.gallery.browser
            && (self.ui.menu.is_some() || current != Some(&browser.source))
        {
            self.close_browser(None);
        }
        self.ui.gallery.tick();
    }

    pub(super) fn gallery_action(&mut self, command: Command) {
        use Command::*;
        match command {
            Browse if !self.ui.gallery.active() => self.browse_images(),
            Choose(effect) => self.ui.gallery.effect = effect,
            Open(index) => self.close_browser(Some(index)),
            Close => self.close_browser(None),
            Previous | Next => {
                let page = PAGE as isize;
                if let Some(browser) = &mut self.ui.gallery.browser {
                    let next = matches!(command, Next);
                    browser.offset(if next { page } else { -page });
                    self.ui.buttons.clear();
                }
            }
            Browse => (),
        }
    }

    pub(super) fn gallery_key(&mut self, key: K) -> bool {
        let Some(browser) = &mut self.ui.gallery.browser else {
            return false;
        };
        self.ui.buttons.clear();
        let selected = browser.selected;
        match key {
            K::Escape => self.close_browser(None),
            K::Return | K::KpEnter if !browser.files.is_empty() => {
                self.close_browser(Some(selected));
            }
            _ => browser.navigate(key),
        }
        true
    }

    pub(super) fn gallery_mouse(&mut self, event: &Event) -> Option<Action> {
        use sdl2::mouse::MouseButton;
        match *event {
            Event::MouseMotion { x, y, .. } => self.ui.mouse = (x, y),
            Event::MouseWheel { y, .. } if y != 0 => {
                let command = if y > 0 {
                    Command::Previous
                } else {
                    Command::Next
                };
                return Some(Action::Gallery(command));
            }
            Event::MouseButtonDown {
                x,
                y,
                mouse_btn: MouseButton::Left,
                ..
            } => {
                let action = self.hit(x, y)?;
                return matches!(action, Action::Gallery(_)).then_some(action);
            }
            _ => (),
        }
        None
    }
}
