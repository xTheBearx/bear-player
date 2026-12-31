//! Navigation and search for the embedded offline manual.
use super::{Action, Event, K, Menu, Player, WindowCanvas as Canvas};
use sdl2::keyboard::Mod;
use sdl2::mouse::MouseButton;
use std::sync::LazyLock;

type Input = Result<bool, String>;

const HELP: &str = include_str!("../../docs/HELP.md");

pub(super) struct Topic {
    pub title: &'static str,
    pub body: &'static str,
    search: String,
}

pub(super) static TOPICS: LazyLock<Vec<Topic>> = LazyLock::new(|| {
    HELP.split("\n## ")
        .skip(1)
        .filter_map(|block| {
            let (title, body) = block.split_once('\n')?;
            Some(Topic {
                title: title.trim(),
                body: body.trim(),
                search: block.to_lowercase(),
            })
        })
        .collect()
});

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    #[default]
    Search,
    Topics,
    Article,
}

#[derive(Clone, Copy)]
pub(super) enum Target {
    Resume,
    Close,
    Player,
    Search,
    Clear,
    Topic(usize),
    Article,
    Scroll(super::Rect),
}

pub(super) struct Manual {
    pub open: bool,
    pub focus: Focus,
    pub query: String,
    pub topics: Vec<usize>,
    pub selected: usize,
    pub first: usize,
    pub layout: Option<(usize, i32, f32)>,
    pub lines: Vec<(String, f32)>,
    drag: Option<super::Rect>,
    pub page: usize,
    pub highlight: bool,
}

impl Default for Manual {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
            focus: Focus::Search,
            topics: (0..TOPICS.len()).collect(),
            selected: 0,
            first: 0,
            layout: None,
            lines: Vec::new(),
            drag: None,
            page: 0,
            highlight: false,
        }
    }
}

impl Manual {
    pub fn start(&mut self) {
        *self = Self {
            open: true,
            ..Self::default()
        };
    }

    fn select(&mut self, target: Target) -> bool {
        match target {
            Target::Close => *self = Self::default(),
            Target::Player => return false,
            Target::Resume => (),
            Target::Search => self.focus = Focus::Search,
            Target::Clear => self.edit("", true),
            Target::Topic(n) => self.choose(n),
            Target::Article => self.focus = Focus::Article,
            Target::Scroll(track) => self.drag = Some(track),
        }
        self.open
    }

    fn choose(&mut self, index: usize) {
        if index < self.topics.len() {
            self.selected = index;
            self.first = 0;
            self.focus = Focus::Topics;
        }
    }

    pub(super) fn edit(&mut self, text: &str, replace: bool) {
        self.focus = Focus::Search;
        if replace || self.highlight {
            self.query.clear();
        }
        self.highlight = false;
        let room = 100_usize.saturating_sub(self.query.chars().count());
        self.query
            .extend(text.chars().filter(|c| !c.is_control()).take(room));
        let query = self.query.to_lowercase();
        self.topics = (0..TOPICS.len())
            .filter(|i| {
                let field = &TOPICS[*i].search;
                query.split_whitespace().all(|w| field.contains(w))
            })
            .collect();
        self.selected = 0;
        self.first = 0;
    }

    fn scroll(&mut self, by: isize) {
        let limit = self.lines.len().saturating_sub(self.page);
        self.first = self.first.saturating_add_signed(by).min(limit);
    }

    fn paste(&mut self, c: &Canvas) {
        let clipboard = c.window().subsystem().clipboard();
        if let Ok(text) = clipboard.clipboard_text() {
            self.edit(&text, false);
        }
    }

    fn pointer(&mut self, y: i32, left: bool) {
        if !left {
            self.drag = None;
        }
        let Some(r) = self.drag else { return };
        let h = r.height() as i32;
        let count = self.lines.len().max(1);
        let thumb = (h * self.page as i32 / count as i32).max(24);
        let range = (h - thumb).max(1);
        let top = (y - r.y() - thumb / 2).clamp(0, range);
        let last = count.saturating_sub(self.page);
        self.first = top as usize * last / range as usize;
    }

    fn navigate(&mut self, k: K) {
        let page = self.page.max(1) as isize;
        match k {
            K::Home => self.first = 0,
            K::End => self.scroll(isize::MAX),
            K::PageDown => self.scroll(page),
            K::PageUp => self.scroll(-page),
            K::Up | K::Down => {
                let by = if k == K::Up { -1 } else { 1 };
                if self.focus == Focus::Article {
                    self.scroll(by);
                } else {
                    self.choose(self.selected.saturating_add_signed(by));
                }
            }
            _ => (),
        }
    }

    fn cycle(&mut self, reverse: bool) {
        use Focus::*;
        self.focus = match (self.focus, reverse) {
            (Search, false) | (Article, true) => Topics,
            (Topics, false) | (Search, true) => Article,
            _ => Search,
        };
    }

    fn key(&mut self, k: K, held: Mod) -> Option<Target> {
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        match k {
            K::Escape if !self.query.is_empty() => return Some(Target::Clear),
            K::Escape => return Some(Target::Close),
            K::W if ctrl => return Some(Target::Close),
            K::Tab if ctrl => return Some(Target::Player),
            K::Tab => self.cycle(shift),
            K::F1 => self.start(),
            K::Return => self.focus = Focus::Article,
            _ => self.search_or_navigate(k, ctrl),
        }
        None
    }
    fn search_or_navigate(&mut self, k: K, ctrl: bool) {
        match k {
            K::A | K::F if ctrl => {
                self.focus = Focus::Search;
                self.highlight = true;
            }
            K::Backspace => {
                self.query.pop();
                self.edit("", ctrl);
            }
            K::Delete => self.edit("", true),
            _ => self.navigate(k),
        }
    }
}

impl Player {
    pub(super) fn read_manual(&mut self, target: Target, old: Option<Menu>) {
        let guide = Some(Menu::Guide);
        let can_switch = matches!(target, Target::Resume | Target::Close);
        if old != guide && (!can_switch || old.is_some()) {
            self.ui.menu = old;
        } else if self.ui.manual.select(target) {
            self.ui.menu = guide;
        }
    }

    pub(super) fn manual_event(&mut self, e: &Event, c: &mut Canvas) -> Input {
        let active = self.ui.menu == Some(Menu::Guide);
        if !active && !self.ui.manual.open {
            return Ok(false);
        }
        if let Event::MouseButtonDown {
            mouse_btn, x, y, ..
        } = *e
        {
            let target = self.hit(x, y);
            if middle(mouse_btn, target) {
                self.action(Action::Manual(Target::Close), c)?;
                return Ok(true);
            }
            if active && mouse_btn == MouseButton::Left {
                if let Some(action) = target.filter(manual_hit) {
                    self.action(action, c)?;
                    self.ui.manual.pointer(y, true);
                }
                return Ok(true);
            }
        }
        if !active {
            return Ok(false);
        }
        self.read_event(e, c)
    }

    fn read_event(&mut self, e: &Event, c: &mut Canvas) -> Input {
        let state = &mut self.ui.manual;
        match e {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => {
                let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
                if ctrl && *k == K::V {
                    state.paste(c);
                } else if let Some(target) = state.key(*k, *keymod) {
                    self.action(Action::Manual(target), c)?;
                }
            }
            Event::TextInput { text, .. } => state.edit(text, false),
            Event::MouseWheel { y, .. } => state.scroll(-3 * *y as isize),
            Event::MouseMotion {
                x, y, mousestate, ..
            } => {
                self.ui.mouse = (*x, *y);
                state.pointer(*y, mousestate.left());
            }
            Event::MouseButtonUp { .. } => state.drag = None,
            Event::MouseButtonDown { .. } => (),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn manual_hit(action: &Action) -> bool {
    matches!(action, Action::Manual(_) | Action::Menu(_))
}

fn middle(button: MouseButton, target: Option<Action>) -> bool {
    use Target::*;
    let tab = matches!(target, Some(Action::Manual(Close | Resume)));
    button == MouseButton::Middle && tab
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_offline_index_matches_all_search_words() {
        let mut guide = Manual::default();
        assert_eq!(TOPICS.first().unwrap().title, "Start here");
        assert_eq!(TOPICS.last().unwrap().title, "All keys");
        guide.edit("HEALTHY   recording", false);
        assert_eq!(guide.topics.len(), 1);
        assert_eq!(TOPICS[guide.topics[0]].title, "Repair a recording");
        guide.edit("unknown-phrase", true);
        assert!(guide.topics.is_empty());
        guide.key(K::F1, Mod::NOMOD);
        assert_eq!(guide.selected, 0);
        assert!(guide.query.is_empty());
        assert!(guide.open);
    }

    #[test]
    fn escape_clears_a_filter_before_closing_and_ctrl_w_closes_immediately() {
        let mut guide = Manual::default();
        guide.start();
        guide.edit("unknown-phrase", true);
        assert!(guide.topics.is_empty());
        let clear = guide.key(K::Escape, Mod::NOMOD).unwrap();
        assert!(guide.select(clear));
        assert!(guide.query.is_empty());
        assert_eq!(guide.topics.len(), TOPICS.len());
        let close = guide.key(K::Escape, Mod::NOMOD).unwrap();
        assert!(!guide.select(close));
        guide.start();
        guide.edit("keys", true);
        let close = guide.key(K::W, Mod::LCTRLMOD).unwrap();
        assert!(!guide.select(close));
    }

    #[test]
    fn tab_switches_preserve_state_and_closing_forgets_it() {
        let mut guide = Manual::default();
        guide.start();
        guide.choose(2);
        assert!(!guide.select(Target::Player));
        assert!(guide.select(Target::Resume));
        assert_eq!(guide.selected, 2);
        for k in [K::Escape, K::W] {
            let target = guide.key(k, Mod::LCTRLMOD).unwrap();
            assert!(matches!(target, Target::Close));
        }
        let tab = Some(Action::Manual(Target::Resume));
        assert!(middle(MouseButton::Middle, tab));
        assert!(!middle(MouseButton::Left, tab));
        assert!(!guide.select(Target::Close));
        assert!(!guide.open);
        assert_eq!(guide.selected, 0);
    }
}

#[test]
fn markdown_shortcuts_match_the_player_catalog_in_order() {
    let listed: Vec<_> = TOPICS
        .last()
        .unwrap()
        .body
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .map(|pair| pair.split_once(" — ").unwrap())
        .collect();
    assert_eq!(listed, crate::desktop::keys::SHORTCUTS);
}
