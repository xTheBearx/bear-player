// Ignore old hits after a keyboard shortcut or drop has changed menus.
use super::*;

pub(super) fn stale(action: Action, menu: Option<Menu>) -> bool {
    match action {
        Action::Scan => menu != Some(Menu::Files),
        Action::Repair(choice) => !choice.shown(menu),
        _ => false,
    }
}
