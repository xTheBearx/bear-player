//! One staged preferences model. Nothing mutates the live player until saved.
use super::*;
use sdl2::keyboard::Mod;

mod input;
mod keys;
mod store;
#[cfg(test)]
mod tests;
mod toolbar;
mod values;
#[cfg(test)]
pub(super) use tests::exercise;
pub(super) use values::Choice;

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

    fn other(self, pages: &[(Page, &str)], back: bool) -> Page {
        let count = pages.len();
        if count == 0 {
            return self;
        }
        let i = pages
            .iter()
            .position(|p| p.0 == self.category())
            .unwrap_or(0);
        let step = if back { count - 1 } else { 1 };
        pages[(i + step) % count].0
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    Go(Page),
    Close,
    Ok,
    Apply,
    Search,
    List(Choice),
    Pick(Choice, usize),
    Button(usize),
    Reset,
    SkipMissing,
    Clear(usize),
    Card,
    Recent,
    Recovery,
}

#[derive(Clone, Default)]
pub(super) struct Draft {
    pub look: Look,
    pub size: Option<usize>,
    pub accent: Option<usize>,
    skip: bool,
    card: bool,
    channels: u8,
    recent: bool,
    recovery: bool,
    hidden: Vec<String>,
    aliases: Vec<(K, bool, usize)>,
}

#[derive(Default)]
pub(super) struct Preferences {
    pub(super) focus: usize,
    pub(super) draft: Option<Draft>,
    pub(super) query: String,
    pub(super) searching: bool,
    pub(super) notice: String,
    pub(super) listed: Option<(Choice, usize)>,
    pub(super) saving: bool,
    read_only: bool,
    hidden: Vec<String>,
    prefix: String,
    typed: Option<Instant>,
}

impl Preferences {
    fn focus_row(&mut self, index: usize) {
        self.focus = index;
        self.listed = None;
        self.prefix.clear();
        self.typed = None;
    }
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
        if prefs.saving {
            return;
        }
        prefs.draft = Some(Draft {
            look: h.look,
            size: h.size,
            accent: h.accent,
            skip: h.skip,
            card: h.card,
            channels: h.channels,
            recent: h.keep,
            recovery: self.ui.session.enabled(),
            hidden: prefs.hidden.clone(),
            aliases: self.ui.bindings.aliases.clone(),
        });
        prefs.focus_row(0);
        prefs.searching = false;
        prefs.query.clear();
        prefs.notice.clear();
    }

    pub(super) fn preference_rows(&self, page: Page) -> Vec<Row> {
        use Change::*;
        use Choice::*;
        let Some(draft) = self.ui.preferences.draft.as_ref() else {
            return Vec::new();
        };
        match page {
            Page::Main => vec![
                heading("Appearance"),
                row("Color scheme", List(Scheme), false),
                row("Interface size", List(Size), false),
                row("Accent color", List(Accent), false),
            ],
            Page::Playback => vec![
                heading("Playback"),
                row("Skip missing sections", SkipMissing, draft.skip),
                row("Use graphics card for colors", Card, draft.card),
                row("Remember recently played files", Recent, draft.recent),
                row("Recover interrupted sessions", Recovery, draft.recovery),
                row("Audio channels", List(Channels), false),
            ],
            Page::Toolbar => draft.toolbar_rows(),
            Page::Shortcuts => draft.binding_rows(),
            Page::Assign(i) => self.capture_rows(i),
        }
    }

    pub(super) fn preference(&mut self, change: Change) {
        use Change::*;
        let prefs = &self.ui.preferences;
        if prefs.saving || prefs.draft.is_none() {
            return;
        }
        self.focus_preference(change);
        let prefs = &mut self.ui.preferences;
        prefs.searching = matches!(change, Search);
        prefs.prefix.clear();
        if !matches!(change, List(_)) {
            prefs.listed = None;
        }
        match change {
            Close => {
                prefs.draft = None;
                self.ui.menu = None;
                self.ui.page = 0;
            }
            Ok | Apply => self.submit_preferences(matches!(change, Ok)),
            Go(page) => {
                prefs.focus_row(0);
                prefs.notice.clear();
                self.ui.menu = Some(Menu::Preferences(page));
            }
            Search => (),
            _ => self.change_preference(change),
        }
    }

    fn change_preference(&mut self, change: Change) {
        use Change::*;
        let prefs = &mut self.ui.preferences;
        let Some(draft) = prefs.draft.as_mut() else {
            return;
        };
        let page = match change {
            Button(_) | Reset => draft.toggle_button(change),
            Clear(i) => draft.clear_alias(i),
            List(choice) => {
                prefs.listed = prefs
                    .listed
                    .is_none()
                    .then(|| (choice, choice.index(draft)));
                return;
            }
            Pick(choice, i) => {
                choice.choose(draft, i);
                return;
            }
            _ => draft.toggle_playback(change),
        };
        self.ui.menu = Some(Menu::Preferences(page));
    }
}

impl Draft {
    fn toggle_playback(&mut self, change: Change) -> Page {
        match change {
            Change::Card => self.card = !self.card,
            Change::SkipMissing => self.skip = !self.skip,
            Change::Recent => self.recent = !self.recent,
            Change::Recovery => self.recovery = !self.recovery,
            _ => (),
        }
        Page::Playback
    }
}
