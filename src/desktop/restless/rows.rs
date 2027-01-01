//! Locate the exact quit or discard action a stress-test snapshot can authorize.
use crate::{
    Player,
    desktop::{Action, Menu, library::Decision},
};
use sdl2::rect::Rect;

pub(super) fn quit_row(buttons: &[(Rect, Action)]) -> Option<Rect> {
    buttons.iter().find_map(|(r, a)| match a {
        Action::Quit => Some(*r),
        _ => None,
    })
}

#[test]
fn reserve_only_the_quit_button_for_shutdown() {
    let scan = Rect::new(0, 100, 200, 24);
    let exit = Rect::new(0, 124, 200, 24);
    let rows = [(scan, Action::Scan), (exit, Action::Quit)];
    assert_eq!(quit_row(&rows), Some(exit));
    assert_eq!(quit_row(&rows[..1]), None);
}

/// Never authorize another operation that shares the same dialog.
pub(super) fn discard_row(p: &Player, expected: bool) -> Option<Rect> {
    if !expected || p.ui.menu != Some(Menu::Unsaved) {
        return None;
    }
    p.ui.buttons.iter().find_map(|(r, action)| match action {
        Action::Resolve(Decision::Discard) => Some(*r),
        _ => None,
    })
}
