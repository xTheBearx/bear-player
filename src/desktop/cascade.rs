//! Navigation shared by menu titles and one level of direct choices.

use super::*;
/// A direct list of choices or a group of related commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Choice(choices::Kind),
    List(Menu),
    Pages,
    From,
    This,
    Lists,
    Sort,
    Saved,
    Marks,
}
/// The open one, and the one that the mouse asks for.
#[derive(Default)]
pub struct Beside {
    pub open: Option<Side>,
    pub nav: Navigation,
    wanted: Option<(Option<Side>, Instant)>,
    /// Places of the menu and of the one beside it as last drawn.
    pub areas: Option<(Rect, Option<Rect>)>,
}
impl Beside {
    pub(super) fn select(&mut self, next: Option<Side>) {
        if self.open != next {
            self.nav.reset_list();
            self.open = next;
        }
        self.wanted = None;
    }
    /// The way to an open menu leads over other rows, so those have to wait.
    fn point(&mut self, mouse: (i32, i32), row: Option<Side>, now: Instant) {
        let Some((menu, beside)) = self.areas else {
            return;
        };
        if beside.is_some_and(|r| r.contains_point(mouse))
            || !menu.contains_point(mouse)
            || row == self.open
        {
            self.wanted = None
        } else if self.open.is_none() {
            self.select(row)
        } else {
            match self.wanted {
                Some((wanted, since)) if wanted == row => {
                    let wait = Duration::from_millis(250);
                    if now.saturating_duration_since(since) > wait {
                        self.select(row);
                    }
                }
                _ => self.wanted = Some((row, now)),
            }
        }
    }
}

impl Player {
    pub(super) fn update_menu(&mut self, now: Instant) {
        self.point(now);
        self.listen(now);
    }

    /// Open and close the menus beside another menu.
    pub(super) fn point(&mut self, now: Instant) {
        let owner = self.ui.beside.nav.owner;
        if self.ui.menu.is_none() || self.ui.menu != owner {
            self.ui.beside = Beside::default();
            return;
        }
        if self.ui.beside.nav.keyboard {
            return;
        }
        let mouse = self.ui.mouse;
        let row = match self.hit(mouse.0, mouse.1) {
            Some(Action::Beside(side)) => Some(side),
            _ => None,
        };
        self.ui.beside.point(mouse, row, now);
        if self.ui.beside.open.is_some() {
            self.ui.focus = None;
        }
    }
}
#[test]
fn side_menus_wait_for_the_mouse() {
    let parent = Rect::new(0, 0, 100, 100);
    let mut b = Beside {
        areas: Some((parent, Some(Rect::new(100, 0, 100, 100)))),
        ..Beside::default()
    };
    let t = Instant::now();
    let later = |ms| t + Duration::from_millis(ms);
    b.point((10, 10), Some(Side::This), t);
    assert_eq!(b.open, Some(Side::This));
    // Over another row on the way to the open menu.
    b.point((50, 40), Some(Side::Lists), t);
    b.point((60, 40), Some(Side::Lists), later(100));
    b.point((120, 40), None, later(150));
    b.point((130, 40), None, later(900));
    assert_eq!(b.open, Some(Side::This));
    b.point((50, 40), Some(Side::Lists), later(1000));
    b.point((50, 40), Some(Side::Lists), later(1300));
    assert_eq!(b.open, Some(Side::Lists));
    b.point((50, 90), None, later(1400));
    b.point((50, 90), None, later(1700));
    assert_eq!(b.open, None);
}

#[derive(Default)]
pub(super) struct Navigation {
    pub owner: Option<Menu>,
    pub keyboard: bool,
    pub first: usize,
    pub parent: Cursor,
    pub child: Cursor,
}

#[derive(Default)]
pub(super) struct Cursor {
    entries: Vec<(usize, Action, u64)>,
    pub index: Option<usize>,
}

impl Cursor {
    pub fn update(&mut self, rows: &[(String, Action, bool)]) {
        use std::hash::{DefaultHasher, Hash, Hasher};
        // A device name or an update command can change under the cursor.
        let before = self.identity();
        self.entries.clear();
        for (i, (label, action, _)) in rows.iter().enumerate() {
            if !matches!(action, Action::Keep | Action::Slide(_)) {
                let mut id = DefaultHasher::new();
                label.hash(&mut id);
                std::mem::discriminant(action).hash(&mut id);
                self.entries.push((i, *action, id.finish()))
            }
        }
        if self.identity() != before {
            self.index = None;
        }
    }

    fn identity(&self) -> Option<u64> {
        let index = self.index?;
        self.entries.iter().find(|e| e.0 == index).map(|e| e.2)
    }

    fn selected(&self) -> Option<Action> {
        let index = self.index?;
        self.entries.iter().find(|e| e.0 == index).map(|e| e.1)
    }

    fn step(&mut self, key: K) {
        let count = self.entries.len();
        if count == 0 {
            return;
        }
        let at = self.entries.iter().position(|e| Some(e.0) == self.index);
        let next = match key {
            K::Home => 0,
            K::End => count - 1,
            K::Up => (at.unwrap_or(0) + count - 1) % count,
            _ => at.map_or(0, |i| (i + 1) % count),
        };
        self.index = Some(self.entries[next].0);
    }
}

impl Navigation {
    pub fn reset_list(&mut self) {
        self.first = 0;
        self.child = Cursor::default();
    }

    pub fn pointer(&mut self) {
        self.keyboard = false;
        self.parent.index = None;
        self.child.index = None;
    }
}

impl Beside {
    pub fn accepts(&self, kind: choices::Kind, menu: Option<Menu>) -> bool {
        if self.nav.owner != menu || menu.is_none() {
            return false;
        }
        if menu == Some(Menu::Repeat) {
            return kind == choices::Kind::Repeat;
        }
        self.open == Some(Side::Choice(kind))
    }

    pub fn scroll(&mut self, at: (i32, i32), amount: i32) -> bool {
        if amount == 0 {
            return false;
        }
        self.nav.pointer();
        let Some((_, Some(side))) = self.areas else {
            return false;
        };
        if !side.contains_point(at) || self.open.is_none() {
            self.select(None);
            return false;
        }
        let delta = amount.saturating_neg() as isize;
        self.nav.first = self.nav.first.saturating_add_signed(delta);
        true
    }

    fn back(&mut self) -> Action {
        let side = self.open;
        let entries = self.nav.parent.entries.iter();
        let parent = |a| matches!(a, Action::Beside(s) if Some(s) == side);
        let entry = entries.clone().find(|e| parent(e.1));
        self.nav.parent.index = entry.map(|e| e.0);
        self.nav.keyboard = true;
        self.select(None);
        Action::Keep
    }

    fn navigate(&mut self, key: K) -> Option<Action> {
        if self.open.is_some() && matches!(key, K::Escape | K::Left) {
            return Some(self.back());
        }
        let cursor = if self.open.is_some() {
            &mut self.nav.child
        } else {
            &mut self.nav.parent
        };
        let result = match key {
            K::Up | K::Down | K::Home | K::End => {
                cursor.step(key);
                Action::Keep
            }
            K::Right if self.open.is_some() => {
                cursor.step(K::Home);
                Action::Keep
            }
            K::Right => match cursor.selected() {
                Some(a @ Action::Beside(_)) => a,
                _ => Action::Keep,
            },
            K::Left => Action::Keep,
            K::Return | K::KpEnter => cursor.selected().unwrap_or(Action::Keep),
            _ => return None,
        };
        self.nav.keyboard = true;
        Some(result)
    }
}

impl Player {
    fn page_dialog(&mut self, menu: Menu, key: K) -> Option<Action> {
        view::dialog_name(menu)?;
        if !self.ui.long {
            return None;
        }
        let (shown, total) = self.ui.buttons.iter().rev().find_map(|(_, a)| match *a {
            Action::Scroll(_, shown, all) => Some((shown, all)),
            _ => None,
        })?;
        let delta = shown.max(1);
        let first = self.ui.page;
        self.ui.page = if key == K::PageUp {
            first.saturating_sub(delta)
        } else {
            first.saturating_add(delta).min(total.saturating_sub(shown))
        };
        self.ui.beside.nav.pointer();
        self.ui.set_cursor(None);
        Some(Action::Keep)
    }

    pub(super) fn menu_key(&mut self, key: K) -> Option<Action> {
        let menu = self.ui.menu?;
        let side = &mut self.ui.beside;
        if side.nav.owner != Some(menu) || self.ui.focus.is_some() {
            return None;
        }
        if menu == Menu::Network && key == K::Tab {
            side.nav.keyboard = true;
            let buffer = Side::Choice(choices::Kind::Buffer);
            return Some(Action::Beside(buffer));
        }
        if side.open.is_none() && matches!(key, K::PageUp | K::PageDown) {
            return self.page_dialog(menu, key);
        }
        let typing = events::typing(Some(menu));
        if side.open.is_none() && typing {
            // Let Enter submit an address or a caption search.
            return None;
        }
        side.navigate(key)
    }
}

#[cfg(test)]
pub(super) fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    use choices::Kind::{Buffer, Crossfade, Repeat, Rotation};
    for (menu, kind) in [
        (Menu::Audio, Crossfade),
        (Menu::Video, Rotation),
        (Menu::Play, Repeat),
        (Menu::Network, Buffer),
    ] {
        p.action(Action::Menu(menu), c).unwrap();
        view::draw(c, font, p).unwrap();
        let side = Side::Choice(kind);
        let buttons = &p.ui.buttons;
        let parent = buttons
            .iter()
            .find(|b| matches!(b.1, Action::Beside(s) if s == side));
        let at = parent.expect("direct menu").0.center();
        p.ui.mouse = (at.x, at.y);
        p.point(Instant::now());
        view::draw(c, font, p).unwrap();
        assert_eq!(p.ui.menu, Some(menu));
        assert_list(p, kind);
        let escape = p.menu_key(K::Escape).unwrap();
        p.action(escape, c).unwrap();
        assert!(p.ui.beside.open.is_none());
        assert_eq!(p.ui.menu, Some(menu));
        p.action(Action::Hide, c).unwrap();
    }
    more_lists(p, c, font);
}

#[cfg(test)]
fn assert_list(p: &Player, kind: choices::Kind) {
    let (_, beside) = p.ui.beside.areas.unwrap();
    let list = beside.expect("child menu");
    let values = p.ui.buttons.iter().filter(|(r, a)| {
        let child = matches!(a, Action::Choose(k, _) if *k == kind);
        list.contains_rect(*r) && child
    });
    assert_eq!(values.count(), choices::rows(p, kind).len());
}

#[cfg(test)]
fn keyboard(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let old = p.fade;
    p.action(Action::Menu(Menu::Audio), c).unwrap();
    for key in [K::Down, K::Right, K::End, K::Return] {
        view::draw(c, font, p).unwrap();
        let a = p.menu_key(key).unwrap();
        p.action(a, c).unwrap();
    }
    assert_eq!(p.ui.menu, None);
    assert_eq!(p.fade, 5);
    let stale = Action::Choose(choices::Kind::Crossfade, 1);
    p.action(stale, c).unwrap();
    assert_eq!(p.fade, 5);
    p.fade = old;
    p.seek_quietly();
    p.wait_ready();
}

#[cfg(test)]
fn long_list(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.action(Action::Menu(Menu::Audio), c).unwrap();
    p.ui.output_devices = (0..80).map(|i| format!("Device {i}")).collect();
    let list = Action::Beside(Side::List(Menu::Devices));
    p.action(list, c).unwrap();
    view::draw(c, font, p).unwrap();
    let (_, area) = p.ui.beside.areas.unwrap();
    let at = area.unwrap().center();
    p.ui.mouse = (at.x, at.y);
    assert!(p.wheel(-100, false).is_none());
    view::draw(c, font, p).unwrap();
    let last = |p: &Player| {
        p.ui.buttons
            .iter()
            .any(|b| matches!(b.1, Action::Device(Some(79))))
    };
    assert!(last(p));
    assert_eq!(p.ui.page, 0);
    p.ui.output_devices.clear();
    view::draw(c, font, p).unwrap();
    assert!(!last(p));
    assert_eq!(p.ui.beside.nav.first, 0);
    p.action(Action::Hide, c).unwrap();
    p.ui.mouse = (0, 0);
}

#[cfg(test)]
fn more_lists(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    p.ui.mouse = (0, 0);
    keyboard(p, c, font);
    long_list(p, c, font);
    repeat_button(p, c, font);
    p.action(Action::Menu(Menu::Network), c).unwrap();
    view::draw(c, font, p).unwrap();
    let open = p.menu_key(K::Tab).unwrap();
    p.action(open, c).unwrap();
    view::draw(c, font, p).unwrap();
    assert_list(p, choices::Kind::Buffer);
    assert!(matches!(p.menu_key(K::Return), Some(Action::Keep)));
    p.action(Action::Hide, c).unwrap();
}

#[cfg(test)]
fn repeat_button(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let before = (p.repeat, p.ui.repeat_all);
    view::draw(c, font, p).unwrap();
    let mut buttons = p.ui.buttons.iter();
    let button = buttons.find(|b| matches!(b.1, Action::Menu(Menu::Repeat)));
    let (rect, action) = *button.expect("toolbar Repeat menu");
    p.action(action, c).unwrap();
    view::draw(c, font, p).unwrap();
    let list = p.ui.beside.areas.unwrap().0;
    assert!(list.bottom() <= rect.y());
    assert_eq!(before, (p.repeat, p.ui.repeat_all));
    let mut rows = p.ui.buttons.iter();
    let one = rows.find(|b| matches!(b.1, Action::Choose(_, 1)));
    p.action(one.unwrap().1, c).unwrap();
    assert!(p.repeat && !p.ui.repeat_all);
    assert_eq!(p.ui.menu, None);
    (p.repeat, p.ui.repeat_all) = before;
}

#[test]
fn keyboard_selection_does_not_follow_a_replaced_command() {
    let mut c = Cursor::default();
    let row = |s: &str, a| (s.to_owned(), a, false);
    c.update(&[row("Help", Action::Menu(Menu::Help))]);
    c.step(K::Home);
    c.update(&[row("Install", Action::InstallUpdate)]);
    assert!(c.selected().is_none());
    c.update(&[row("Speakers", Action::Device(Some(0)))]);
    c.step(K::Home);
    c.update(&[row("Headphones", Action::Device(Some(0)))]);
    assert!(c.selected().is_none());
}

#[test]
fn horizontal_keys_do_not_seek_while_selecting_menu_commands() {
    let mut menu = Beside::default();
    let play = ("Play".into(), Action::Key(K::Space), false);
    menu.nav.parent.update(&[play]);
    for key in [K::Right, K::Down, K::Right, K::Left] {
        assert!(matches!(menu.navigate(key), Some(Action::Keep)));
    }
    let play = menu.navigate(K::Return);
    assert!(matches!(play, Some(Action::Key(K::Space))));
}
