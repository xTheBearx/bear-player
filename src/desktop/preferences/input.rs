//! Search commands, aliases and labels without leaving the current draft.
use super::*;
use Action::Preference as Pref;

type Pages = Vec<(Page, &'static str)>;

fn matches_query(query: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

impl Player {
    pub(in crate::desktop) fn preference_pages(&self) -> Pages {
        let query = self.ui.preferences.query.trim();
        if query.is_empty() {
            return PAGES.to_vec();
        }
        PAGES
            .into_iter()
            .filter(|&(page, name)| {
                self.preference_rows(page)
                    .into_iter()
                    .any(|(label, action, _)| {
                        let mut text = format!("{name} {label}");
                        if let Pref(Change::List(choice)) = action {
                            text.push(' ');
                            text.push_str(&choice.labels().join(" "));
                        }
                        if let Pref(Change::Go(Page::Assign(i))) = action {
                            text.push(' ');
                            text.push_str(bindings::COMMANDS[i].0);
                        }
                        matches_query(query, &text)
                    })
            })
            .collect()
    }

    pub(in crate::desktop) fn preference_text(&mut self, text: &str) {
        let Some(Menu::Preferences(page)) = self.ui.menu else {
            return;
        };
        let prefs = &mut self.ui.preferences;
        if prefs.saving {
            return;
        }
        if prefs.searching {
            if prefs.query.len() + text.len() < 160 {
                prefs.query.push_str(text);
            }
            self.filter_preferences();
        } else if let Some(choice) = self.focused_choice(page) {
            self.choose_prefix(choice, text);
        }
    }

    fn filter_preferences(&mut self) {
        let pages = self.preference_pages();
        if let Some(&(page, _)) = pages.first() {
            self.ui.menu = Some(Menu::Preferences(page));
        } else {
            self.ui.preferences.searching = true;
        }
        self.ui.preferences.focus_row(0);
    }

    // Pointer and accessibility actions identify a choice, not its row.
    // Use the same row order as the dialog and keyboard traversal.
    pub(super) fn focus_preference(&mut self, change: Change) {
        let Some(Menu::Preferences(page)) = self.ui.menu else {
            return;
        };
        let target = match change {
            Change::Pick(choice, _) => Change::List(choice),
            _ => change,
        };
        let rows = self.preference_rows(page);
        let mut controls = rows.iter().skip(1);
        let index = controls.position(|r| matches!(r.1, Pref(c) if c == target));
        if let Some(i) = index
            && i != self.ui.preferences.focus
        {
            self.ui.preferences.focus_row(i);
        }
    }

    fn focused_choice(&self, page: Page) -> Option<Choice> {
        let prefs = &self.ui.preferences;
        let rows = self.preference_rows(page);
        match rows.get(prefs.focus + 1)?.1 {
            Pref(Change::List(choice)) => Some(choice),
            _ => None,
        }
    }

    fn choose_prefix(&mut self, choice: Choice, text: &str) {
        let p = &mut self.ui.preferences;
        if p.typed.is_none_or(|t| t.elapsed().as_millis() > 1000) {
            p.prefix.clear();
        }
        p.typed = Some(Instant::now());
        if p.prefix.len() < 32 {
            p.prefix.push_str(&text.to_lowercase());
        }
        let index = choice
            .labels()
            .iter()
            .position(|s| s.to_lowercase().starts_with(&p.prefix));
        if let Some(i) = index
            && let Some(d) = p.draft.as_mut()
        {
            if p.listed.is_some() {
                p.listed = Some((choice, i));
            } else {
                choice.choose(d, i);
            }
        }
    }

    pub(in crate::desktop) fn preference_key(&mut self, k: K, m: Mod) -> bool {
        let (key, held) = (k, m);
        let Some(Menu::Preferences(page)) = self.ui.menu else {
            return false;
        };
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        if self.ui.preferences.saving {
            return true;
        }
        if let Page::Assign(i) = page {
            self.capture_key(i, key, held);
        } else if ctrl && key == K::F {
            self.preference(Change::Search);
        } else if self.ui.preferences.searching {
            self.search_key(key);
        } else if ctrl && matches!(key, K::Return | K::KpEnter) {
            self.preference(Change::Apply);
        } else if !self.choice_key(page, key) {
            self.navigate(page, key, held);
        }
        true
    }

    fn search_key(&mut self, key: K) {
        let prefs = &mut self.ui.preferences;
        match key {
            K::Backspace => {
                prefs.query.pop();
            }
            K::Escape if !prefs.query.is_empty() => prefs.query.clear(),
            K::Escape => return self.preference(Change::Close),
            K::Tab | K::Return | K::Down => prefs.searching = false,
            _ => return,
        }
        self.filter_preferences();
    }

    fn choice_key(&mut self, page: Page, key: K) -> bool {
        let Some(choice) = self.focused_choice(page) else {
            return false;
        };
        let prefs = &mut self.ui.preferences;
        let Some(d) = prefs.draft.as_mut() else {
            return false;
        };
        let open = prefs.listed.is_some();
        let i = prefs.listed.map_or_else(|| choice.index(d), |v| v.1);
        match key {
            K::Escape if open => prefs.listed = None,
            K::Return | K::KpEnter | K::Space if open => {
                self.preference(Change::Pick(choice, i));
            }
            _ => {
                let Some(next) = choice.step(i, key) else {
                    return false;
                };
                if open {
                    prefs.listed = Some((choice, next));
                } else {
                    choice.choose(d, next);
                }
            }
        }
        true
    }

    fn tab_to(&mut self, page: Page, count: usize, back: bool) {
        let prefs = &mut self.ui.preferences;
        let i = prefs.focus;
        match back {
            true if i > 0 => prefs.focus_row(i - 1),
            false if i + 1 < count => prefs.focus_row(i + 1),
            _ => {
                self.other_page(page, back);
                if back && let Some(Menu::Preferences(page)) = self.ui.menu {
                    let last = self.preference_rows(page).len().saturating_sub(2);
                    self.ui.preferences.focus_row(last);
                }
            }
        }
    }

    fn other_page(&mut self, page: Page, back: bool) {
        let pages = self.preference_pages();
        self.preference(Change::Go(page.other(&pages, back)));
    }

    fn navigate(&mut self, page: Page, key: K, held: Mod) {
        let rows = self.preference_rows(page);
        let count = rows.len().saturating_sub(1);
        let at = self.ui.preferences.focus;
        let last = count.saturating_sub(1);
        let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        match key {
            K::Escape => self.preference(Change::Close),
            K::Tab => self.tab_to(page, count, shift),
            K::Left | K::Right => self.other_page(page, key == K::Left),
            K::Up => self.ui.preferences.focus_row(at.saturating_sub(1)),
            K::Down => self.ui.preferences.focus_row((at + 1).min(last)),
            K::Home => self.ui.preferences.focus_row(0),
            K::End => self.ui.preferences.focus_row(last),
            K::Return | K::KpEnter | K::Space => {
                self.activate(rows.get(at + 1));
            }
            _ => (),
        }
    }

    fn activate(&mut self, item: Option<&Row>) {
        match item.map(|v| v.1) {
            Some(Action::Preference(Change::List(Choice::Scheme))) => (),
            Some(Action::Preference(change)) => self.preference(change),
            _ => (),
        }
    }
}

#[test]
fn settings_search_handles_shortcuts_multiple_words_and_unicode() {
    assert!(matches_query("Ctrl+F Open", "Open files Ctrl+F"));
    assert!(matches_query(" É ", "Fenêtre éclairée"));
    assert!(!matches_query("remove timing", "remove shortcut"));
}
