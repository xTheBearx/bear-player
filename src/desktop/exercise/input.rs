//! Activate a drawn control through the same hit test used for clicks.
use crate::{Player, desktop::Action};
use sdl2::render::WindowCanvas;

pub(super) fn press(p: &mut Player, c: &mut WindowCanvas, test: &dyn Fn(&Action) -> bool) {
    let area = p.ui.buttons.iter().rev().find(|b| test(&b.1)).unwrap().0;
    let action = p.hit(area.center().x, area.center().y).unwrap();
    assert!(test(&action));
    p.action(action, c).unwrap()
}
