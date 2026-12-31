// Ignore old hits after a keyboard shortcut or drop has changed menus.
use super::*;

pub(super) fn stale(action: Action, menu: Option<Menu>) -> bool {
    use Menu::{Help, Updates};
    match action {
        Action::Scan => menu != Some(Menu::Files),
        Action::CheckUpdate => !matches!(menu, Some(Help | Updates)),
        Action::Repair(choice) => !choice.shown(menu),
        _ => false,
    }
}

#[test]
fn only_help_and_check_again_can_start_update_checks() {
    use Menu::{About, Files, Guide, Help, Updates};
    for menu in [Help, Updates] {
        assert_eq!(view::home(menu), Help);
        assert!(!stale(Action::CheckUpdate, Some(menu)));
    }
    for menu in [None, Some(Files), Some(About), Some(Guide)] {
        assert!(stale(Action::CheckUpdate, menu));
    }
}
