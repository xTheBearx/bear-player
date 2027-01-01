//! Check that editing and shortcut capture stay private until Apply.

use super::*;

pub(in crate::desktop) fn exercise(
    p: &mut Player,
    c: &mut WindowCanvas,
    font: &Font,
    dir: &std::path::Path,
) {
    p.ui.history.file = Some(dir.join("history.txt"));
    p.ui.bindings = bindings::Bindings::parse("Ctrl+W = next").unwrap();
    let file = dir.join("preferences.json");
    let before = fs::read(&file).ok();
    title_bar(p, c);
    preference_controls(p, c, font);
    p.begin_preferences();
    search_results(p);
    cancel_changes(p, &file, before);
    apply(p);
}

fn title_bar(p: &mut Player, c: &mut WindowCanvas) {
    let original = p.ui.history.look;
    p.action(Action::SelectLook(Look::Light), c).unwrap();
    p.drain_storage().unwrap();
    assert_eq!(p.ui.title_bar_change(false, false), Some(false));
    let dark = Look::ALL.iter().position(|&v| v == Look::Dark).unwrap();
    for change in [Change::Close, Change::Apply] {
        p.begin_preferences();
        p.preference(Change::Pick(Choice::Scheme, dark));
        assert_eq!(p.ui.title_bar_change(false, false), None);
        p.preference(change);
        assert_eq!(p.ui.title_bar_change(false, false), None);
        p.drain_storage().unwrap();
        let expected = (change == Change::Apply).then_some(true);
        assert_eq!(p.ui.title_bar_change(false, false), expected);
    }
    p.preference(Change::Close);
    p.action(Action::SelectLook(original), c).unwrap();
    p.drain_storage().unwrap();
}

fn cancel_changes(p: &mut Player, file: &std::path::Path, before: Option<Vec<u8>>) {
    p.preference(Change::Go(Page::Main));
    for _ in 0..3 {
        assert!(p.preference_key(K::Tab, Mod::NOMOD));
    }
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Playback)));
    let card = p.ui.history.card;
    p.preference(Change::Card);
    p.preference(Change::Button(1));
    aliases(p);
    assert_eq!(p.ui.history.card, card);
    assert!(p.ui.preferences.shows(K::N));
    assert_eq!(fs::read(file).ok(), before);
    assert!(p.preference_key(K::Escape, Mod::NOMOD));
    assert!(p.ui.menu.is_none());
    assert_eq!(p.ui.history.card, card);
    assert!(p.ui.preferences.shows(K::N));
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    assert_eq!(fs::read(file).ok(), before);
}

fn click(p: &mut Player, c: &mut WindowCanvas, font: &Font, want: Change) {
    view::draw(c, font, p).unwrap();
    let mut targets = p.ui.buttons.iter().rev();
    let hit = targets.find(|b| matches!(b.1, Action::Preference(change) if change == want));
    let area = hit.expect("preference control on screen").0;
    p.click_test_control(c, area);
}

fn preference_controls(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    use Change::{Close, List, Pick, Search};
    use Choice::{Accent, Size};
    let menu = Menu::Preferences(Page::Main);
    p.action(Action::Menu(menu), c).unwrap();
    let original = p.ui.history.size;
    click(p, c, f, List(Size));
    assert_eq!(p.ui.menu, Some(menu));
    assert_eq!(p.ui.preferences.focus, 1);
    click(p, c, f, Pick(Size, 2));
    assert_eq!(p.ui.menu, Some(menu));
    assert!(p.ui.preferences.listed.is_none());
    assert!(p.preference_key(K::Down, Mod::NOMOD));
    assert_eq!(p.ui.preferences.draft.as_ref().unwrap().size, Some(150));
    tab_out_of_list(p);
    click(p, c, f, List(Accent));
    click(p, c, f, List(Size));
    assert!(matches!(p.ui.preferences.listed, Some((Size, _))));
    click(p, c, f, Search);
    assert_eq!(p.ui.menu, Some(menu));
    assert!(p.ui.preferences.searching && p.ui.preferences.listed.is_none());
    click(p, c, f, Close);
    assert!(p.ui.menu.is_none());
    assert_eq!(p.ui.history.size, original);
}

fn tab_out_of_list(p: &mut Player) {
    let key = |p: &mut Player, k| assert!(p.preference_key(k, Mod::NOMOD));
    key(p, K::Space);
    key(p, K::Down);
    key(p, K::Tab);
    assert!(p.ui.preferences.listed.is_none());
    assert_eq!(p.ui.preferences.focus, 2);
    key(p, K::Down);
    let draft = p.ui.preferences.draft.as_ref().unwrap();
    assert_eq!(draft.size, Some(150));
    let color = draft.accent;
    key(p, K::Space);
    key(p, K::Up);
    assert!(p.preference_key(K::Tab, Mod::LSHIFTMOD));
    assert!(p.ui.preferences.listed.is_none());
    assert_eq!(p.ui.preferences.focus, 1);
    key(p, K::Down);
    let draft = p.ui.preferences.draft.as_ref().unwrap();
    assert_eq!(draft.size, Some(175));
    assert_eq!(draft.accent, color);
    key(p, K::Tab);
    key(p, K::Tab);
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Playback)));
    assert!(p.preference_key(K::Tab, Mod::RSHIFTMOD));
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Main)));
    assert_eq!(p.ui.preferences.focus, 2);
}

fn search_results(p: &mut Player) {
    let menu = Some(Menu::Preferences(Page::Main));
    p.preference(Change::Go(Page::Main));
    p.preference(Change::Search);
    p.preference_text("missing-setting");
    assert!(p.preference_pages().is_empty());
    for key in [K::Tab, K::Down, K::Return] {
        assert!(p.preference_key(key, Mod::NOMOD));
        assert!(p.ui.preferences.searching);
    }
    assert!(p.preference_key(K::Escape, Mod::NOMOD));
    p.preference_text("color scheme");
    assert_eq!(p.preference_pages().len(), 1);
    for _ in 0..4 {
        assert!(p.preference_key(K::Tab, Mod::NOMOD));
        assert_eq!(p.ui.menu, menu);
    }
    p.preference(Change::Search);
    assert!(p.preference_key(K::Escape, Mod::NOMOD));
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
    p.drain_storage().unwrap();
    assert!(matches!(p.ui.menu, Some(Menu::Preferences(_))));
    p.preference(Change::Button(1));
    p.preference(Change::Close);
    assert!(!p.ui.preferences.shows(K::N));
    reload(p);
}

fn reload(p: &mut Player) {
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
    p.drain_storage().unwrap();
    assert_eq!(p.ui.bindings.aliases, [(K::F12, false, 1)]);
    p.begin_preferences();
    p.preference(Change::Clear(1));
    p.preference(Change::Reset);
    p.preference(Change::Ok);
    p.drain_storage().unwrap();
    assert!(p.ui.menu.is_none());
    assert!(p.ui.bindings.lookup(K::F12, false).is_none());
    assert!(p.ui.preferences.shows(K::N));
}

#[test]
fn keyboard_cycles_categories_in_both_directions_during_editing() {
    let mut page = Page::Main;
    for (expected, _) in PAGES {
        assert_eq!(page, expected);
        page = page.other(&PAGES, false);
    }
    assert_eq!(page, Page::Main);
    assert_eq!(page.other(&PAGES, true), Page::Shortcuts);
    assert_eq!(Page::Assign(1).category(), Page::Shortcuts);
    assert_eq!(page.other(&[], false), page);
    assert_eq!(page.other(&PAGES[..1], false), page);
}

#[test]
fn moving_focus_discards_unconfirmed_popup_and_typeahead() {
    let mut prefs = Preferences {
        listed: Some((Choice::Size, 4)),
        prefix: "17".into(),
        typed: Some(Instant::now()),
        ..Preferences::default()
    };
    prefs.focus_row(2);
    assert_eq!(prefs.focus, 2);
    assert!(prefs.listed.is_none());
    assert!(prefs.prefix.is_empty() && prefs.typed.is_none());
}
