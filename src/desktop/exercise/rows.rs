//! Verify painted selection and pointer targets at both edges of choice rows.
use crate::Player;
use crate::desktop::{
    Action, Menu,
    preferences::{Change, Page},
    view, zoom,
};
use bear_player::font::Font;
use sdl2::{
    pixels::{Color, PixelFormatEnum},
    rect::Rect,
    render::WindowCanvas,
};

pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let history = p.ui.history.clone();
    let mouse = p.ui.mouse;
    recent(p, c, f);
    preferences(p, c, f);
    p.ui.mouse = mouse;
    p.ui.history = history;
}

fn row(p: &Player, expected: impl Fn(Action) -> bool) -> Rect {
    let hit = p.ui.buttons.iter().rev().find(|v| expected(v.1));
    let rect = hit.expect("choice row").0;
    for x in [rect.x(), rect.right() - 1] {
        assert!(p.hit(x, rect.center().y).is_some_and(&expected));
    }
    rect
}

fn background(c: &WindowCanvas, r: Rect, want: Color) {
    if c.info().name.starts_with("direct3d") {
        return;
    }
    for x in [r.x() + 3, r.right() - 4] {
        let sample = zoom::area(Rect::new(x, r.y() + 3, 1, 1));
        let pixels = c.read_pixels(sample, PixelFormatEnum::RGB24).unwrap();
        assert_eq!(&pixels[..3], &[want.r, want.g, want.b]);
    }
}

fn recent(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    let current = p.list[p.idx].clone();
    let history = &mut p.ui.history;
    history.keep = true;
    history.recent = vec![(current, 12.), ("another.mkv".into(), 0.)];
    let theme = history.look.theme(history.accent);
    p.ui.mouse = (-1, -1);
    p.action(Action::Menu(Menu::Recent), c).unwrap();
    view::draw(c, f, p).unwrap();
    let first = row(p, |a| matches!(a, Action::Recent(0)));
    let other = row(p, |a| matches!(a, Action::Recent(1)));
    let menu = p.ui.beside.areas.unwrap().0;
    assert_eq!(first.width(), menu.width() - 2);
    background(c, first, theme.selection);
    background(c, other, theme.panel);
    p.ui.mouse = (other.right() - 1, other.center().y);
    view::draw(c, f, p).unwrap();
    background(c, other, theme.selection);
    p.action(Action::Hide, c).unwrap();
}

fn preferences(p: &mut Player, c: &mut WindowCanvas, f: &Font) {
    p.ui.history.skip = false;
    let theme = p.ui.history.look.theme(p.ui.history.accent);
    let settings = Menu::Preferences(Page::Main);
    p.action(Action::Menu(settings), c).unwrap();
    view::draw(c, f, p).unwrap();
    let category = Change::Go(Page::Playback);
    let page = preference(p, category);
    let end = right_edge(page);
    p.ui.mouse = (end.x(), end.y());
    view::draw(c, f, p).unwrap();
    background(c, page, theme.hover);
    p.click_test_control(c, end);
    view::draw(c, f, p).unwrap();
    assert_eq!(p.ui.menu, Some(Menu::Preferences(Page::Playback)));
    background(c, page, theme.selection);
    let skip = preference(p, Change::SkipMissing);
    assert_eq!(skip.width(), preference(p, Change::Recent).width());
    assert!(skip.width() > 400);
    p.click_test_control(c, right_edge(skip));
    view::draw(c, f, p).unwrap();
    background(c, skip, theme.selection);
    p.preference(Change::Close);
    assert!(!p.ui.history.skip);
}

fn preference(p: &Player, change: Change) -> Rect {
    row(p, |a| matches!(a,Action::Preference(c) if c==change))
}

fn right_edge(row: Rect) -> Rect {
    Rect::new(row.right() - 1, row.center().y, 1, 1)
}
