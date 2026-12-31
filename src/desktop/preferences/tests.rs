//! Check that editing and shortcut capture stay private until Apply.

use super::*;

pub(in crate::desktop) fn exercise(p: &mut Player, dir: &std::path::Path) {
    p.ui.history.file = Some(dir.join("history.txt"));
    p.ui.bindings = bindings::Bindings::parse("Ctrl+W = next").unwrap();
    let file = dir.join("preferences.json");
    let before = fs::read(&file).ok();
    p.begin_preferences();
    p.preference(Change::Go(Page::Main));
    assert!(p.preference_key(K::Tab, Mod::NOMOD));
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Playback)));
    let card = p.ui.history.card;
    p.preference(Change::Card);
    p.preference(Change::Button(1));
    aliases(p);
    assert_eq!(p.ui.history.card, card);
    assert!(p.ui.preferences.shows(K::N));
    assert_eq!(fs::read(&file).ok(), before);
    assert!(p.preference_key(K::Escape, Mod::NOMOD));
    assert!(p.ui.menu.is_none());
    assert_eq!(p.ui.history.card, card);
    assert!(p.ui.preferences.shows(K::N));
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    assert_eq!(fs::read(&file).ok(), before);
    apply(p);
}

fn aliases(p: &mut Player) {
    p.preference(Change::Go(Page::Assign(0)));
    for (key, held) in [(K::W, Mod::LCTRLMOD), (K::Space, Mod::NOMOD)] {
        assert!(p.preference_key(key, held));
        assert!(p.ui.bindings.aliases.is_empty());
        assert!(p.ui.preferences.notice.contains("reserved"));
    }
    assert!(p.preference_key(K::F12, Mod::NOMOD));
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    p.preference(Change::Go(Page::Assign(1)));
    assert!(p.preference_key(K::F12, Mod::NOMOD));
    assert!(p.ui.preferences.notice.contains("reserved"));
    assert!(p.preference_key(K::Escape, Mod::NOMOD));
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Shortcuts)));
}

fn apply(p: &mut Player) {
    p.begin_preferences();
    p.preference(Change::Go(Page::Assign(0)));
    assert!(p.preference_key(K::F12, Mod::NOMOD));
    p.preference(Change::Button(1));
    assert!(p.preference_key(K::Return, Mod::LCTRLMOD));
    p.ui.preferences = Default::default();
    p.ui.bindings.aliases.clear();
    p.drain_storage().unwrap();
    p.load_preferences();
    assert!(!p.ui.preferences.shows(K::N));
    assert!(p.ui.bindings.lookup(K::F12, false).is_some());
    assert!(p.ui.bindings.lookup(K::W, true).is_some());
    p.begin_preferences();
    p.preference(Change::Clear(0));
    p.preference(Change::Go(Page::Assign(1)));
    assert!(p.preference_key(K::F12, Mod::NOMOD));
    p.preference(Change::Apply);
    assert_eq!(p.ui.bindings.aliases, [(K::F12, false, 1)]);
    p.begin_preferences();
    p.preference(Change::Clear(1));
    p.preference(Change::Reset);
    p.preference(Change::Apply);
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    assert!(p.ui.preferences.shows(K::N));
}

#[test]
fn appearance_lists_every_scale_and_marks_one_choice_per_group() {
    let draft = Draft {
        look: Look::Contrast,
        size: Some(150),
        ..Draft::default()
    };
    let rows = draft.appearance_rows();
    assert_eq!(rows.len(), Look::ALL.len() + zoom::SIZES.len() + 2);
    let checked: Vec<_> = rows.iter().filter(|row| row.2).collect();
    assert_eq!(checked.len(), 2);
    assert_eq!(checked[0].0, Look::Contrast.name());
    assert_eq!(checked[1].0, "150%");
    assert!(matches!(
        checked[0].1,
        Action::Preference(Change::Palette(_))
    ));
    assert!(matches!(checked[1].1, Action::Preference(Change::Scale(_))));
}

#[test]
fn keyboard_cycles_categories_in_both_directions_during_editing() {
    let mut page = Page::Main;
    for (expected, _) in PAGES {
        assert_eq!(page, expected);
        page = page.other(false);
    }
    assert_eq!(page, Page::Main);
    assert_eq!(page.other(true), Page::Shortcuts);
    assert_eq!(Page::Assign(1).category(), Page::Shortcuts);
}
