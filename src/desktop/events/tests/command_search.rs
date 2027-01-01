//! Drive the actual command dialog through SDL's text, key and click paths.
use super::*;

fn press(p: &mut Player, c: &mut WindowCanvas, k: K, mods: Mod) {
    let ctx = c.window().subsystem().sdl();
    if let Input::Action(a) = key(p, c, (k, mods), &ctx).unwrap() {
        p.action(a, c).unwrap();
    }
}

pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    press(p, c, K::K, Mod::LCTRLMOD);
    view::draw(c, font, p).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Commands));
    assert!(p.ui.titles.is_empty());
    assert!(p.ui.long);
    let first = p.ui.commands.cursor.unwrap();
    press(p, c, K::Down, Mod::NOMOD);
    assert_ne!(p.ui.commands.cursor, Some(first));
    press(p, c, K::Up, Mod::NOMOD);
    assert_eq!(p.ui.commands.cursor, Some(first));
    text_input(p, "bear ABOUT", true);
    view::draw(c, font, p).unwrap();
    assert_eq!(p.ui.commands.results.len(), 1);
    assert_eq!(p.ui.commands.results[0].name, "About Bear Player");
    assert!(!p.ui.long);
    press(p, c, K::Return, Mod::NOMOD);
    assert_eq!(p.ui.menu, Some(Menu::About));
    p.action(Action::Hide, c).unwrap();
    view::draw(c, font, p).unwrap();
    pointer(p, c, font);
    dismiss(p, c, font);
    from_guide(p, c, font);
}

fn pointer(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Commands), c).unwrap();
    view::draw(c, font, p).unwrap();
    assert!(p.ui.field_value().is_empty());
    text_input(p, "about bear", true);
    view::draw(c, font, p).unwrap();
    let (r, _) =
        p.ui.buttons
            .iter()
            .find(|b| matches!(b.1, Action::RunCommand(0)))
            .unwrap();
    let edge = Rect::new(r.right() - 1, r.center().y, 1, 1);
    p.click_test_control(c, edge);
    assert_eq!(p.ui.menu, Some(Menu::About));
    p.action(Action::Hide, c).unwrap();
    view::draw(c, font, p).unwrap();
}

fn dismiss(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    press(p, c, K::K, Mod::RCTRLMOD);
    view::draw(c, font, p).unwrap();
    text_input(p, "does-not-match", true);
    view::draw(c, font, p).unwrap();
    assert!(p.ui.commands.results.is_empty());
    press(p, c, K::Return, Mod::NOMOD);
    assert_eq!(p.ui.menu, Some(Menu::Commands));
    press(p, c, K::Escape, Mod::NOMOD);
    assert_eq!(p.ui.menu, None);
    view::draw(c, font, p).unwrap();
    press(p, c, K::K, Mod::LCTRLMOD);
    view::draw(c, font, p).unwrap();
    let (cross, _) =
        p.ui.buttons
            .iter()
            .rev()
            .find(|(r, a)| matches!(a, Action::Hide) && r.width() == 32)
            .unwrap();
    p.click_test_control(c, *cross);
    assert_eq!(p.ui.menu, None);
    view::draw(c, font, p).unwrap();
}

fn from_guide(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let saved = std::mem::take(&mut p.ui.manual);
    p.action(Action::Menu(Menu::Guide), c).unwrap();
    p.ui.manual.select(manual::Target::Topic(1));
    view::draw(c, font, p).unwrap();
    let event = Event::KeyDown {
        timestamp: 0,
        window_id: c.window().id(),
        keycode: Some(K::K),
        scancode: None,
        keymod: Mod::RCTRLMOD,
        repeat: false,
    };
    assert!(p.manual_event(&event, c).unwrap());
    assert_eq!(p.ui.menu, Some(Menu::Commands));
    view::draw(c, font, p).unwrap();
    assert!(matches!(p.ui.focused_control(), Some((_, Action::Field))));
    press(p, c, K::Escape, Mod::NOMOD);
    assert_eq!(p.ui.menu, Some(Menu::Guide));
    assert_eq!(p.ui.manual.selected, 1);
    p.action(Action::Manual(manual::Target::Close), c).unwrap();
    p.ui.manual = saved;
    view::draw(c, font, p).unwrap();
}
