// What the keys and the picture under the mouse do. Where a key was free, it
// does the same as in VLC.
use super::*;
use sdl2::keyboard::Mod;
impl Player {
    /// The action of a key when no menu takes it and no custom control has it.
    pub(super) fn shortcut(&self, k: K, held: Mod) -> Action {
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let shift = held.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        let alt = held.intersects(Mod::LALTMOD | Mod::RALTMOD);
        if ctrl && shift && k == K::T {
            return Action::ReopenTab;
        }
        if ctrl && let Some(action) = self.control_shortcut(k) {
            return action;
        }
        match k {
            K::Left | K::Right => {
                let seconds = match (ctrl, alt, shift) {
                    (true, true, _) => 300,
                    (true, ..) => 60,
                    (_, true, _) => 10,
                    (.., true) => 3,
                    _ => 5,
                };
                Action::Skip(if k == K::Left { -seconds } else { seconds })
            }

            K::N if shift => Action::Key(K::PageDown),
            K::P if shift => Action::Key(K::PageUp),
            K::S if shift => Action::Key(K::F8),
            K::V if shift => Action::Key(K::C),
            K::E if shift => Action::Key(K::Comma),
            K::E => Action::Key(K::Period),
            K::F11 => Action::Key(K::F),
            K::L => Action::Key(K::R),
            K::Plus | K::KpPlus => Action::Key(K::Equals),
            K::KpMinus => Action::Key(K::Minus),
            _ => self.view_shortcut(k),
        }
    }
    fn control_shortcut(&self, k: K) -> Option<Action> {
        Some(match k {
            K::K => Action::Menu(Menu::View),
            K::I | K::J => Action::Details,
            K::R => Action::Reload,
            K::L => Action::Menu(Menu::Library),
            K::F => Action::Menu(Menu::Search),
            K::B => Action::Menu(Menu::Bookmark),
            K::T => Action::Tab(None),
            K::Tab => Action::Tab(Some(self.ui.lib.following())),
            K::N => Action::Menu(Menu::Network),
            K::O => Action::Dialog(Dialog::Open),
            K::S => Action::Dialog(Dialog::Save),
            K::Z | K::Y => Action::Revision(k == K::Y),
            K::W => Action::CloseTab(self.ui.lib.place()),
            K::D => Action::Dialog(Dialog::Folder),
            K::A => Action::Dialog(Dialog::Add),
            K::E => Action::Menu(Menu::Sound),

            _ => return None,
        })
    }
    fn view_shortcut(&self, k: K) -> Action {
        match k {
            K::B => {
                let count = self.media.as_ref().map_or(0, Playback::audio_tracks);
                if count > 1 {
                    Action::Audio((self.ui.audio_index + 1) % count)
                } else {
                    Action::Keep
                }
            }
            K::Num1 => Action::View(Layout::Split),
            K::Num2 => Action::View(Layout::Cinema),
            K::Num3 => Action::View(Layout::Compact),
            K::Q => Action::ToggleQueue,
            K::Delete => Action::Remove,
            _ => Self::menu_shortcut(k),
        }
    }
    fn menu_shortcut(k: K) -> Action {
        Action::Menu(match k {
            K::F1 => Menu::Guide,
            K::F4 => Menu::Find,
            K::V => Menu::Video,
            K::J => Menu::Chapters,
            K::T => Menu::Subtitles,
            K::A => Menu::Audio,
            _ => return Action::Key(k),
        })
    }
    fn scroll_menu(&mut self, y: i32) -> bool {
        if self.ui.menu == Some(Menu::Style) {
            self.ui.sub.style_wheel(y);
            return true;
        }
        self.ui.beside.scroll(self.ui.mouse, y) || self.interval_wheel(y)
    }

    pub(super) fn wheel(&mut self, y: i32, ctrl: bool) -> Option<Action> {
        if y == 0 || self.scroll_menu(y) {
            return None;
        }
        if self.ui.menu.is_some() {
            self.scroll_panel(y);
            return None;
        }
        if ctrl && self.zoom_wheel(y) {
            return None;
        }
        let (x, top) = self.ui.mouse;
        let volume = Action::Key(if y > 0 { K::Up } else { K::Down });
        if matches!(self.hit(x, top), Some(Action::Volume)) {
            return Some(volume);
        }
        if self.ui.menu.is_none() {
            if let Some(binding) = self.ui.bindings.wheel(y) {
                return Some(binding);
            }
            if self.on_film(x, top) {
                return Some(volume);
            }
        }
        self.scroll_panel(y);
        None
    }
    /// The view clamps the scroll offset to the content size.
    fn scroll_panel(&mut self, y: i32) {
        let rows = -(y as isize);
        if self.ui.menu.is_some() {
            if !self.roll(y) {
                self.ui.page = self.ui.page.saturating_add_signed(rows)
            }
        } else if self.ui.over.unwrap_or(self.ui.facts && !self.ui.full) {
            self.ui.scroll = self.ui.scroll.saturating_add_signed(3 * rows)
        } else {
            self.ui.offset = self.ui.offset.saturating_add_signed(rows)
        }
    }
    /// Whether the mouse is on the bare picture.
    pub(super) fn on_film(&self, x: i32, y: i32) -> bool {
        let inside = |r: &Rect| r.contains_point((x, y));
        self.ui.menu.is_none()
            && self.hit(x, y).is_none()
            && self.ui.film.as_ref().is_some_and(inside)
            && !self.ui.covers.iter().any(inside)
    }
    fn second_press(&mut self, clicks: u8) -> bool {
        let double = clicks.is_multiple_of(2) && self.ui.menu.is_none();
        double && std::mem::take(&mut self.ui.pressed)
    }
    /// A press of the left button. The second one of a double click on the
    /// picture changes to the full screen or back.
    pub(super) fn press_film(&mut self, x: i32, y: i32, clicks: u8) -> Option<Action> {
        if self.second_press(clicks) {
            // The controls may have come up under the mouse in between.
            return Some(Action::Key(if self.ui.pip.is_some() { K::Y } else { K::F }));
        }
        self.ui.pressed = self.on_film(x, y);
        if self.ui.pressed {
            self.ui.picture.grab_photo(x, y);
        }
        None
    }
}
#[cfg(test)]
pub fn exercise(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    shortcut_keys(p);
    events::dialog_actions(p, c, font);
    let creator = c.texture_creator();
    let mut surface = view::Surface::new(&creator);
    let mut draw = |p: &mut Player, c: &mut WindowCanvas| {
        view::present(&mut surface, c, font, p).unwrap();
    };
    let old = (p.ui.layout, p.ui.collapsed, p.ui.over, p.volume);
    (p.ui.layout, p.ui.collapsed) = (Layout::Split, false);
    p.ui.menu = None;
    p.ui.hidden = false;
    let (w, h) = c.output_size().unwrap();
    let (w, h) = (w as i32, h as i32);
    draw(p, c);
    // The queue beside the picture and the controls below are not the picture.
    let film = (100, 200);
    assert!(p.on_film(film.0, film.1));
    assert!(!p.on_film(w - 20, h - 130) && !p.on_film(w / 2, h - 4) && !p.on_film(100, 10));
    assert!(p.press_film(film.0, film.1, 1).is_none());
    assert!(matches!(
        p.press_film(film.0, film.1, 2),
        Some(Action::Key(K::F))
    ));
    // A third press starts anew, and one that closed a menu does not count.
    assert!(p.press_film(film.0, film.1, 3).is_none());
    assert!(p.press_film(film.0, film.1, 4).is_some());
    p.ui.menu = Some(Menu::View);
    draw(p, c);
    assert!(p.press_film(film.0, film.1, 1).is_none());
    p.ui.menu = None;
    draw(p, c);
    assert!(p.press_film(film.0, film.1, 2).is_none());
    // An open menu follows the mouse along the menu bar.
    help_menu(p, c, font);
    let (files, video) = (title(p, Menu::Files), title(p, Menu::Video));
    assert_eq!(p.next_title(video.0, video.1), None);
    for (open, at, next) in [
        (Menu::Files, video, Some(Menu::Video)),
        (Menu::Files, files, None),
        (Menu::Files, film, None),
        (Menu::Color, video, Some(Menu::Video)),
        (Menu::Updates, files, None),
        (Menu::Updates, title(p, Menu::Help), None),
        // These would lose what was typed, or are no menus of the bar.
        (Menu::Network, video, None),
        (Menu::Find, files, None),
        (Menu::Sound, video, None),
        (Menu::Library, video, None),
    ] {
        p.ui.menu = Some(open);
        draw(p, c);
        assert_eq!(p.next_title(at.0, at.1), next, "{open:?}");
    }
    // A press goes to the title itself, whatever is open. The own one closes.
    let cases = [(Menu::Library, Some(Menu::Video)), (Menu::Video, None)];
    for (open, menu) in cases {
        p.ui.menu = Some(open);
        draw(p, c);
        let action = p.hit(video.0, video.1).unwrap();
        p.action(action, c).unwrap();
        assert_eq!(p.ui.menu, menu);
    }
    for dialog in [Menu::Defaults, Menu::Sound, Menu::Style] {
        p.ui.menu = Some(dialog);
        draw(p, c);
        assert!(p.ui.titles.is_empty());
    }
    p.ui.menu = None;
    draw(p, c);
    // Without the release of the button nothing stays held.
    (p.ui.scrub, p.ui.drag, p.ui.dial) = (true, Some(0), Some((0, 9)));
    p.let_go();
    assert!(!p.ui.scrub && p.ui.drag.is_none() && p.ui.dial.is_none());
    // On the full screen the panel and the controls stand on the picture.
    p.ui.full = true;
    p.ui.over = Some(false);
    draw(p, c);
    assert!(p.on_film(film.0, film.1) && p.on_film(w / 2, h - 10));
    assert!(!p.on_film(w - 20, 20) && !p.on_film(w / 2 - 340, h - 30));
    p.ui.hidden = true;
    draw(p, c);
    assert!(p.on_film(w / 2 - 340, h - 30));

    volume_overlay(p, c, font, w);
    p.ui.loud = None;
    p.ui.hidden = false;
    p.ui.full = false;
    (p.ui.layout, p.ui.collapsed, p.ui.over, p.volume) = old;
    draw(p, c);
}

#[cfg(test)]
fn title(p: &Player, m: Menu) -> (i32, i32) {
    let (r, _) = p.ui.titles.iter().find(|t| t.1 == m).unwrap();
    (r.center().x, r.center().y)
}

#[cfg(test)]
fn help_menu(p: &mut Player, c: &mut WindowCanvas, font: &Font) {
    let check = |p: &Player| {
        p.ui.buttons
            .iter()
            .any(|b| matches!(b.1, Action::CheckUpdate))
    };
    for full in [false, true] {
        p.ui.full = full;
        p.ui.menu = Some(Menu::Files);
        view::draw(c, font, p).unwrap();
        assert!(!check(p));
        p.ui.menu = full.then_some(Menu::Main);
        view::draw(c, font, p).unwrap();
        enter_menu(p, c, font, Menu::Help);
        assert!(check(p));
        enter_menu(p, c, font, Menu::About);
        enter_menu(p, c, font, Menu::Help);
        enter_menu(p, c, font, Menu::Guide);
        enter_menu(p, c, font, Menu::Help);
        p.action(p.shortcut(K::F1, Mod::NOMOD), c).unwrap();
        assert_eq!(p.ui.menu, Some(Menu::Guide));
        assert!(!p.ui.updates.busy());
    }
    p.ui.full = false;
    p.ui.menu = None;
    view::draw(c, font, p).unwrap();
}

#[cfg(test)]
fn enter_menu(p: &mut Player, c: &mut WindowCanvas, font: &Font, menu: Menu) {
    let (area, _) =
        p.ui.buttons
            .iter()
            .rev()
            .find(|b| matches!(b.1, Action::Menu(m) if m == menu))
            .unwrap();
    let at = area.center();
    p.action(p.hit(at.x, at.y).unwrap(), c).unwrap();
    assert_eq!(p.ui.menu, Some(menu));
    view::draw(c, font, p).unwrap();
}

#[cfg(test)]
fn shortcut_keys(p: &Player) {
    let (none, ctrl, shift, alt) = (Mod::NOMOD, Mod::LCTRLMOD, Mod::RSHIFTMOD, Mod::LALTMOD);
    for (held, seconds) in [
        (none, 5),
        (shift, 3),
        (alt, 10),
        (ctrl, 60),
        (ctrl | alt, 300),
    ] {
        assert!(matches!(p.shortcut(K::Right, held), Action::Skip(v) if v == seconds));
        assert!(matches!(p.shortcut(K::Left, held), Action::Skip(v) if v == -seconds));
    }
    for (k, held, want) in [
        (K::S, none, K::S),
        (K::S, shift, K::F8),
        (K::N, none, K::N),
        (K::N, shift, K::PageDown),
        (K::P, shift, K::PageUp),
        (K::E, none, K::Period),
        (K::E, shift, K::Comma),
        (K::V, shift, K::C),
        (K::L, none, K::R),
        (K::F11, none, K::F),
        (K::KpPlus, none, K::Equals),
        (K::Up, ctrl, K::Up),
    ] {
        assert!(
            matches!(p.shortcut(k, held), Action::Key(v) if v == want),
            "{k}"
        );
    }
}
#[cfg(test)]
fn volume_overlay(p: &mut Player, c: &mut WindowCanvas, font: &Font, w: i32) {
    // A change of the volume shows for a while over the picture alone, to the
    // left of an open panel, and not in the window, which has its slider.
    let mut plate = |p: &mut Player, x: i32, full, over| {
        (p.ui.full, p.ui.over) = (full, over);
        view::draw(c, font, p).unwrap();
        let at = sdl2::rect::Rect::new(x, 20, 1, 1);
        let shown = c.read_pixels(at, sdl2::pixels::PixelFormatEnum::RGB24);
        shown.unwrap()
    };
    let bare = plate(p, w - 24, true, None);
    p.watch_volume(true);
    assert_ne!(plate(p, w - 24, true, None), bare);
    p.ui.loud = Some(Instant::now() - Duration::from_secs(2));
    assert_eq!(plate(p, w - 24, true, None), bare);
    p.volume = 1.2;
    p.watch_volume(false);
    assert_ne!(plate(p, w - 24, true, None), bare);
}
