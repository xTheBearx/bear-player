//! Customize the transport without hiding the primary playback control.

use super::*;

const BUTTONS: &[(K, &str)] = &[
    (K::P, "Previous"),
    (K::N, "Next"),
    (K::S, "Stop"),
    (K::X, "Shuffle"),
    (K::R, "Repeat"),
    (K::C, "Captions"),
    (K::F, "Full screen"),
];

impl Preferences {
    pub(in crate::desktop) fn shows(&self, key: K) -> bool {
        let Some((_, name)) = BUTTONS.iter().find(|v| v.0 == key) else {
            return true;
        };
        !self.hidden.iter().any(|s| s == name)
    }

    fn flip(&mut self, index: usize) {
        let Some(&(key, name)) = BUTTONS.get(index) else {
            return;
        };
        if self.shows(key) {
            self.hidden.push(name.to_string());
        } else {
            self.hidden.retain(|s| s != name);
        }
    }
}

impl Player {
    pub(super) fn toolbar_rows(&self) -> Vec<Row> {
        let mut rows = vec![heading("Show on the playback toolbar")];
        let prefs = &self.ui.preferences;
        for (index, &(key, label)) in BUTTONS.iter().enumerate() {
            rows.push(row(label, Change::Button(index), prefs.shows(key)));
        }
        rows.push(row("Restore toolbar defaults", Change::Reset, false));
        rows
    }

    pub(super) fn toggle_button(&mut self, change: Change) -> Page {
        let prefs = &mut self.ui.preferences;
        match change {
            Change::Button(i) => prefs.flip(i),
            Change::Reset => prefs.hidden.clear(),
            _ => (),
        }
        self.save_preferences();
        Page::Toolbar
    }
}

#[test]
fn play_is_always_available_and_toolbar_buttons_are_independent() {
    let mut prefs = Preferences::default();
    for (i, &(key, _)) in BUTTONS.iter().enumerate() {
        assert!(prefs.shows(key));
        prefs.flip(i);
        assert!(!prefs.shows(key));
        assert!(prefs.shows(K::Space));
    }
    for (i, &(key, _)) in BUTTONS.iter().enumerate() {
        prefs.flip(i);
        assert!(prefs.shows(key));
    }
}
