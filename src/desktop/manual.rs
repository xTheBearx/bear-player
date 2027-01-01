//! Navigation and search for the embedded offline manual.
use sdl2::{
    keyboard::{Keycode as K, Mod},
    rect::Rect,
    render::WindowCanvas as Canvas,
};
use std::sync::LazyLock;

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
    Scroll(Scrollbar),
}

#[derive(Clone, Copy)]
pub(super) struct Scrollbar {
    pub track: Rect,
    pub thumb: Rect,
    pub topics: bool,
}

impl Scrollbar {
    fn offset(self, y: i32, grab: &mut Option<i32>, last: usize) -> usize {
        let height = self.thumb.height() as i32;
        let grab = *grab.get_or_insert_with(|| {
            let offset = y - self.thumb.y();
            if (0..height).contains(&offset) {
                offset
            } else {
                height / 2
            }
        });
        let range = (self.track.height() as i32 - height).max(1);
        let top = (y - self.track.y() - grab).clamp(0, range);
        (top as usize * last + range as usize / 2) / range as usize
    }
}

pub(super) struct Manual {
    pub open: bool,
    pub focus: Focus,
    pub query: String,
    pub topics: Vec<usize>,
    pub selected: usize,
    pub first: usize,
    pub topic_first: usize,
    pub topic_page: usize,
    percent: i32,
    pub layout: Option<(usize, i32, f32, f32)>,
    pub lines: Vec<(String, f32)>,
    drag: Option<(Scrollbar, Option<i32>)>,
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
            topic_first: 0,
            topic_page: 1,
            percent: 100,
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

    pub(super) fn select(&mut self, target: Target) -> bool {
        match target {
            Target::Close => *self = Self::default(),
            Target::Player => return false,
            Target::Resume => (),
            Target::Search => self.focus = Focus::Search,
            Target::Clear => self.edit("", true),
            Target::Topic(n) => self.choose(n),
            Target::Article => self.focus = Focus::Article,
            Target::Scroll(bar) => self.drag = Some((bar, None)),
        }
        self.open
    }

    fn choose(&mut self, index: usize) {
        if index < self.topics.len() {
            self.selected = index;
            self.reveal_topic();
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
        self.topic_first = 0;
        self.drag = None;
        self.first = 0;
    }

    pub(super) fn scroll(&mut self, by: isize) {
        let limit = self.lines.len().saturating_sub(self.page);
        self.first = self.first.saturating_add_signed(by).min(limit);
    }

    pub(super) fn paste(&mut self, c: &Canvas) {
        let clipboard = c.window().subsystem().clipboard();
        if let Ok(text) = clipboard.clipboard_text() {
            self.edit(&text, false);
        }
    }

    pub(super) fn pointer(&mut self, y: i32, left: bool) {
        if !left {
            self.drag = None;
        }
        let Some((bar, grab)) = &mut self.drag else {
            return;
        };
        if bar.topics {
            let last = self.topics.len().saturating_sub(self.topic_page);
            self.topic_first = bar.offset(y, grab, last);
        } else {
            let last = self.lines.len().saturating_sub(self.page);
            self.first = bar.offset(y, grab, last);
        }
    }

    pub(super) fn scale(&self) -> f32 {
        self.percent as f32 / 100.
    }

    pub(super) fn wheel(&mut self, delta: i32, ctrl: bool, over: Option<Target>) {
        self.drag = None;
        if ctrl {
            if matches!(over, Some(Target::Article)) && !self.topics.is_empty() {
                self.percent = (self.percent + 25 * delta.clamp(-10, 10)).clamp(75, 300);
            }
            return;
        }
        let by = (delta as isize).saturating_mul(-3);
        match over {
            Some(Target::Topic(_) | Target::Scroll(Scrollbar { topics: true, .. })) => {
                let last = self.topics.len().saturating_sub(self.topic_page);
                self.topic_first = self.topic_first.saturating_add_signed(by).min(last);
            }
            Some(Target::Article | Target::Scroll(_)) => self.scroll(by),
            _ => (),
        }
    }

    pub(super) fn resize_topics(&mut self, page: usize) {
        if self.topic_page != page {
            self.topic_page = page.max(1);
            self.reveal_topic();
        }
    }

    fn reveal_topic(&mut self) {
        let last = self.topics.len().saturating_sub(self.topic_page);
        let start = (self.selected + 1).saturating_sub(self.topic_page);
        self.topic_first = self.topic_first.clamp(start, self.selected).min(last);
    }

    fn navigate(&mut self, k: K) {
        if self.focus == Focus::Topics {
            self.navigate_topics(k);
            return;
        }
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

    fn navigate_topics(&mut self, k: K) {
        let last = self.topics.len().saturating_sub(1);
        let index = match k {
            K::Home => 0,
            K::End => last,
            K::PageUp => self.selected.saturating_sub(self.topic_page),
            K::PageDown => (self.selected + self.topic_page).min(last),
            K::Up => self.selected.saturating_sub(1),
            K::Down => (self.selected + 1).min(last),
            _ => return,
        };
        self.choose(index);
    }

    fn cycle(&mut self, reverse: bool) {
        use Focus::*;
        if self.topics.is_empty() {
            self.focus = if self.focus == Search {
                Article
            } else {
                Search
            };
            return;
        }
        self.focus = match (self.focus, reverse) {
            (Search, false) | (Article, true) => Topics,
            (Topics, false) | (Search, true) => Article,
            _ => Search,
        };
        if self.focus == Topics {
            self.reveal_topic();
        }
    }

    pub(super) fn key(&mut self, k: K, held: Mod) -> Option<Target> {
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        match k {
            K::Escape if !self.query.is_empty() => return Some(Target::Clear),
            K::Escape => return Some(Target::Close),
            K::W if ctrl => return Some(Target::Close),
            K::Tab if ctrl => return Some(Target::Player),
            K::Tab => self.cycle(shift),
            K::F1 => self.start(),
            K::Num0 | K::Kp0 if ctrl => self.percent = 100,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_wheel_changes_only_article_text_and_zero_resets() {
        let mut guide = Manual::default();
        guide.wheel(1, true, Some(Target::Topic(0)));
        guide.wheel(1, true, Some(Target::Search));
        assert_eq!(guide.scale(), 1.);
        guide.wheel(1, true, Some(Target::Article));
        assert_eq!(guide.scale(), 1.25);
        guide.wheel(i32::MAX, true, Some(Target::Article));
        assert_eq!(guide.scale(), 3.);
        guide.wheel(i32::MIN, true, Some(Target::Article));
        assert_eq!(guide.scale(), 0.75);
        guide.key(K::Num0, Mod::NOMOD);
        assert_eq!(guide.scale(), 0.75);
        guide.key(K::Num0, Mod::LCTRLMOD);
        assert_eq!(guide.scale(), 1.);
        guide.wheel(2, true, Some(Target::Article));
        guide.key(K::Kp0, Mod::RCTRLMOD);
        assert_eq!(guide.scale(), 1.);
        assert!(guide.focus == Focus::Search);
    }

    #[test]
    fn short_topic_list_scrolls_independently_and_reveals_keyboard_focus() {
        let mut guide = Manual::default();
        guide.resize_topics(3);
        guide.select(Target::Topic(0));
        guide.key(K::End, Mod::NOMOD);
        assert_eq!(guide.selected, TOPICS.len() - 1);
        assert_eq!(guide.topic_first, TOPICS.len() - 3);
        guide.key(K::Home, Mod::NOMOD);
        assert_eq!((guide.topic_first, guide.selected), (0, 0));
        guide.wheel(-1, false, Some(Target::Topic(1)));
        assert_eq!((guide.topic_first, guide.first), (3, 0));
        guide.key(K::Down, Mod::NOMOD);
        assert_eq!(guide.selected, 1);
        assert!(guide.topic_first <= guide.selected);
        guide.key(K::PageDown, Mod::NOMOD);
        assert_eq!(guide.selected, 4);
        guide.edit("All keys", true);
        assert_eq!((guide.topic_first, guide.selected), (0, 0));
    }

    #[test]
    fn dragging_uses_the_drawn_thumb_and_retains_the_grab_point() {
        let mut guide = Manual::default();
        guide.lines.resize(100, (String::new(), 14.));
        guide.page = 10;
        let bar = Scrollbar {
            track: Rect::new(0, 10, 12, 114),
            thumb: Rect::new(0, 10, 12, 24),
            topics: false,
        };
        guide.select(Target::Scroll(bar));
        guide.pointer(30, true);
        assert_eq!(guide.first, 0);
        guide.pointer(120, true);
        assert_eq!(guide.first, 90);
        guide.pointer(0, false);
        guide.pointer(30, true);
        assert_eq!(guide.first, 90);
        guide.wheel(1, false, Some(Target::Article));
        assert_eq!(guide.first, 87);
    }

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
        guide.key(K::Tab, Mod::NOMOD);
        assert!(guide.focus == Focus::Article);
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
