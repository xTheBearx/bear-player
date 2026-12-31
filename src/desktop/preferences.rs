//! Categorized, keyboard-accessible controls for the desktop player.

use super::*;
use sdl2::keyboard::Mod;

mod keys;
mod store;
mod toolbar;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Main,
    Appearance,
    Size,
    Playback,
    Toolbar,
    Shortcuts,
    Assign(usize),
}

impl Page {
    fn parent(self) -> Change {
        match self {
            Self::Main => Change::Close,
            Self::Assign(_) => Change::Go(Self::Shortcuts),
            Self::Size => Change::Go(Self::Appearance),
            _ => Change::Go(Self::Main),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Go(Page),
    Close,
    Palette(Look),
    Scale(Option<usize>),
    Button(usize),
    Reset,
    SkipMissing,
    Clear(usize),
    Card,
}

#[derive(Default)]
pub(super) struct Preferences {
    cursor: (Page, usize),
    notice: String,
    hidden: Vec<String>,
}

type Row = (String, Action, bool);

fn row(label: impl Into<String>, change: Change, tick: bool) -> Row {
    (label.into(), Action::Preference(change), tick)
}

fn link(label: &str, page: Page) -> Row {
    row(format!("{label}    ›"), Change::Go(page), false)
}

fn heading(s: impl Into<String>) -> Row {
    (s.into(), Action::Keep, false)
}

impl Player {
    pub(super) fn preference_rows(&self, page: Page) -> Vec<Row> {
        let mut rows = self.settings(page);
        let back = if page == Page::Main {
            "Done"
        } else {
            "‹ Back"
        };
        rows.push(row(back, page.parent(), false));
        let focus = self.ui.preferences.focus(page);
        if matches!(page, Page::Assign(_)) {
            return rows;
        }
        if let Some((label, _, _)) = rows.get_mut(focus + 1) {
            label.insert_str(0, "› ");
        }
        rows
    }

    fn settings(&self, page: Page) -> Vec<Row> {
        match page {
            Page::Main => vec![
                heading("Preferences"),
                link("Appearance and text size", Page::Appearance),
                link("Playback", Page::Playback),
                link("Toolbar", Page::Toolbar),
                link("Keyboard shortcuts", Page::Shortcuts),
            ],
            Page::Playback => {
                let h = &self.ui.history;
                vec![
                    heading("Playback"),
                    row("Skip missing parts", Change::SkipMissing, h.skip),
                    row("Use GPU for colour conversion", Change::Card, h.card),
                ]
            }
            Page::Appearance => self.appearance_rows(),
            Page::Size => self.scale_rows(),
            Page::Toolbar => self.toolbar_rows(),
            Page::Shortcuts => self.binding_rows(),
            Page::Assign(i) => self.capture_rows(i),
        }
    }

    fn appearance_rows(&self) -> Vec<Row> {
        let mut rows = vec![heading("Appearance")];
        for look in Look::ALL {
            let checked = look == self.ui.history.look;
            rows.push(row(look.name(), Change::Palette(look), checked));
        }
        rows.push(link("Interface size", Page::Size));
        rows
    }

    fn scale_rows(&self) -> Vec<Row> {
        let value = self.ui.history.size;
        let mut rows = vec![
            heading("Interface size"),
            row("Automatic", Change::Scale(None), value.is_none()),
        ];
        for percent in zoom::SIZES {
            let size = Some(percent);
            let label = format!("{percent}%");
            rows.push(row(label, Change::Scale(size), value == size));
        }
        rows
    }

    pub(super) fn preference(&mut self, change: Change) {
        use Change::*;
        let h = &mut self.ui.history;
        let page = match change {
            Close => return self.close_settings(),
            Go(page) => {
                self.ui.page = 0;
                self.ui.preferences.cursor = (page, 0);
                self.ui.preferences.notice.clear();
                page
            }
            Button(_) | Reset => self.toggle_button(change),
            Clear(i) => self.clear_alias(i),
            Palette(look) => {
                h.look = look;
                self.store();
                Page::Appearance
            }
            Scale(size) => {
                h.size = size;
                self.store();
                Page::Size
            }
            SkipMissing | Card => self.toggle_playback_setting(change),
        };
        self.ui.menu = Some(Menu::Preferences(page));
    }

    fn close_settings(&mut self) {
        self.ui.menu = None;
        self.ui.page = 0;
        self.ui.preferences.cursor = Default::default();
    }

    fn toggle_playback_setting(&mut self, change: Change) -> Page {
        let h = &mut self.ui.history;
        if matches!(change, Change::SkipMissing) {
            h.skip = !h.skip;
        } else {
            h.card = !h.card;
            self.ui.picture.reset_frame();
            self.ui.generation = self.ui.generation.wrapping_add(1);
        }
        self.store();
        Page::Playback
    }

    pub(super) fn preference_key(&mut self, key: K, held: Mod) -> bool {
        let Some(Menu::Preferences(page)) = self.ui.menu else {
            return false;
        };
        if key == K::Escape {
            self.preference(page.parent());
        } else if let Page::Assign(i) = page {
            self.capture_key(i, key, held);
        } else {
            self.navigate(page, key, held);
        }
        true
    }

    fn navigate(&mut self, page: Page, key: K, held: Mod) {
        let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        let choices = self.preference_rows(page);
        let count = choices.len() - 1;
        let at = self.ui.preferences.focus(page).min(count - 1);
        let next = match key {
            K::Tab if shift => (at + count - 1) % count,
            K::Up => (at + count - 1) % count,
            K::Down | K::Tab => (at + 1) % count,
            K::Home => 0,
            K::End => count - 1,
            K::Left | K::Backspace => return self.preference(page.parent()),
            K::Return | K::KpEnter | K::Space | K::Right => {
                if let Action::Preference(change) = choices[at + 1].1 {
                    self.preference(change);
                }
                return;
            }
            _ => return,
        };
        self.ui.preferences.cursor = (page, next);
        self.ui.reveal = true;
    }
}

impl Preferences {
    pub(super) fn focus(&self, page: Page) -> usize {
        if self.cursor.0 == page {
            self.cursor.1
        } else {
            0
        }
    }
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player, dir: &std::path::Path) {
    p.ui.history.file = Some(dir.join("history.txt"));
    p.ui.bindings = bindings::Bindings::parse("Ctrl+W = next").unwrap();
    p.preference(Change::Go(Page::Main));
    assert!(p.preference_key(K::Down, Mod::NOMOD));
    assert!(p.preference_key(K::Return, Mod::NOMOD));
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Playback)));
    p.preference(Change::Go(Page::Assign(0)));
    for (key, held) in [(K::W, Mod::LCTRLMOD), (K::Space, Mod::NOMOD)] {
        assert!(p.preference_key(key, held));
        assert!(p.ui.bindings.aliases.is_empty());
        assert!(p.ui.preferences.notice.contains("reserved"));
    }
    assert!(p.preference_key(K::F12, Mod::NOMOD));
    assert!(p.ui.bindings.lookup(K::F12, false).is_some());
    p.preference(Change::Button(1));
    p.ui.preferences = Default::default();
    p.ui.bindings.aliases.clear();
    p.load_preferences();
    assert!(!p.ui.preferences.shows(K::N));
    assert!(p.ui.bindings.lookup(K::F12, false).is_some());
    assert!(p.ui.bindings.lookup(K::W, true).is_some());
    p.preference(Change::Clear(0));
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    p.preference(Change::Reset);
    p.preference(Change::Close);
}
