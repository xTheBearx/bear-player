//! Stage desktop preferences and keyboard aliases until the user applies them.

use super::*;
use sdl2::keyboard::Mod;

mod keys;
mod store;
#[cfg(test)]
mod tests;
mod toolbar;
#[cfg(test)]
pub(super) use tests::exercise;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Main,
    Playback,
    Toolbar,
    Shortcuts,
    Assign(usize),
}

pub(super) const PAGES: [(Page, &str); 4] = [
    (Page::Main, "Appearance"),
    (Page::Playback, "Playback"),
    (Page::Toolbar, "Toolbar"),
    (Page::Shortcuts, "Keyboard shortcuts"),
];

impl Page {
    pub(super) fn category(self) -> Page {
        match self {
            Self::Assign(_) => Self::Shortcuts,
            page => page,
        }
    }

    fn other(self, back: bool) -> Page {
        let count = PAGES.len();
        let i = PAGES
            .iter()
            .position(|p| p.0 == self.category())
            .unwrap_or(0);
        let step = if back { count - 1 } else { 1 };
        PAGES[(i + step) % count].0
    }
}

#[derive(Clone, Copy)]
pub(super) enum Change {
    Go(Page),
    Close,
    Apply,
    Palette(Look),
    Scale(Option<usize>),
    Button(usize),
    Reset,
    SkipMissing,
    Clear(usize),
    Card,
}

#[derive(Default)]
pub(super) struct Draft {
    pub look: Look,
    pub size: Option<usize>,
    skip: bool,
    card: bool,
    hidden: Vec<String>,
    aliases: Vec<(K, bool, usize)>,
}

#[derive(Default)]
pub(super) struct Preferences {
    pub(super) focus: usize,
    pub(super) draft: Option<Draft>,
    notice: String,
    hidden: Vec<String>,
}

type Row = (String, Action, bool);

fn row(label: impl Into<String>, change: Change, tick: bool) -> Row {
    (label.into(), Action::Preference(change), tick)
}

fn heading(s: impl Into<String>) -> Row {
    (s.into(), Action::Keep, false)
}

impl Player {
    pub(super) fn begin_preferences(&mut self) {
        let h = &self.ui.history;
        let prefs = &mut self.ui.preferences;
        prefs.draft = Some(Draft {
            look: h.look,
            size: h.size,
            skip: h.skip,
            card: h.card,
            hidden: prefs.hidden.clone(),
            aliases: self.ui.bindings.aliases.clone(),
        });
        prefs.focus = 0;
        prefs.notice.clear();
    }

    pub(super) fn preference_rows(&self, page: Page) -> Vec<Row> {
        let Some(draft) = self.ui.preferences.draft.as_ref() else {
            return Vec::new();
        };
        match page {
            Page::Main => draft.appearance_rows(),
            Page::Playback => {
                let gpu = "Use GPU for colour conversion";
                vec![
                    heading("Playback"),
                    row("Skip missing parts", Change::SkipMissing, draft.skip),
                    row(gpu, Change::Card, draft.card),
                ]
            }
            Page::Toolbar => draft.toolbar_rows(),
            Page::Shortcuts => draft.binding_rows(),
            Page::Assign(i) => self.capture_rows(i),
        }
    }

    pub(super) fn preference(&mut self, change: Change) {
        use Change::*;
        let prefs = &mut self.ui.preferences;
        let Some(draft) = prefs.draft.as_mut() else {
            return;
        };
        let page = match change {
            Close => return self.close_settings(false),
            Apply => return self.close_settings(true),
            Go(page) => {
                prefs.focus = 0;
                prefs.notice.clear();
                page
            }
            Button(_) | Reset => draft.toggle_button(change),
            Clear(i) => draft.clear_alias(i),
            Palette(look) => {
                draft.look = look;
                Page::Main
            }
            Scale(size) => {
                draft.size = size;
                Page::Main
            }
            SkipMissing | Card => draft.toggle_playback(change),
        };
        self.ui.menu = Some(Menu::Preferences(page));
    }

    fn close_settings(&mut self, apply: bool) {
        self.ui.menu = None;
        self.ui.page = 0;
        let prefs = &mut self.ui.preferences;
        prefs.focus = 0;
        let Some(draft) = prefs.draft.take().filter(|_| apply) else {
            return;
        };
        let h = &mut self.ui.history;
        if draft.card != h.card {
            self.ui.picture.reset_frame();
            self.ui.generation = self.ui.generation.wrapping_add(1);
        }
        (h.skip, h.card) = (draft.skip, draft.card);
        (h.look, h.size) = (draft.look, draft.size);
        let aliases = &mut self.ui.bindings.aliases;
        if *aliases != draft.aliases || prefs.hidden != draft.hidden {
            prefs.hidden = draft.hidden;
            *aliases = draft.aliases;
            self.save_preferences();
        }
        self.store();
    }

    pub(super) fn preference_key(&mut self, key: K, held: Mod) -> bool {
        let Some(Menu::Preferences(page)) = self.ui.menu else {
            return false;
        };
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        if let Page::Assign(i) = page {
            self.capture_key(i, key, held);
        } else if key == K::Escape {
            self.preference(Change::Close);
        } else if matches!(key, K::Return | K::KpEnter) && ctrl {
            self.preference(Change::Apply);
        } else if matches!(key, K::Right | K::Left | K::Tab) {
            let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
            let back = key == K::Left || key == K::Tab && shift;
            self.preference(Change::Go(page.other(back)));
        } else {
            self.navigate(page, key);
        }
        true
    }

    fn navigate(&mut self, page: Page, key: K) {
        let choices = self.preference_rows(page);
        let count = choices.len().saturating_sub(1);
        if count == 0 {
            return;
        }
        let at = self.ui.preferences.focus.min(count - 1);
        self.ui.preferences.focus = match key {
            K::Up => (at + count - 1) % count,
            K::Down => (at + 1) % count,
            K::Home => 0,
            K::End => count - 1,
            K::Return | K::KpEnter | K::Space => {
                if let Action::Preference(change) = choices[at + 1].1 {
                    self.preference(change);
                }
                return;
            }
            _ => return,
        };
    }
}

impl Draft {
    fn appearance_rows(&self) -> Vec<Row> {
        let mut rows = vec![heading("Colour scheme")];
        for look in Look::ALL {
            let change = Change::Palette(look);
            rows.push(row(look.name(), change, look == self.look));
        }
        rows.push(row("Automatic", Change::Scale(None), self.size.is_none()));
        for percent in zoom::SIZES {
            let size = Some(percent);
            let label = format!("{percent}%");
            rows.push(row(label, Change::Scale(size), self.size == size));
        }
        rows
    }

    fn toggle_playback(&mut self, change: Change) -> Page {
        if matches!(change, Change::SkipMissing) {
            self.skip = !self.skip;
        } else {
            self.card = !self.card;
        }
        Page::Playback
    }
}
