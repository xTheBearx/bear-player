// What the keys and the picture under the mouse do. Where a key was free, it
// does the same as in VLC.
use super::*;
use WindowCanvas as Canvas;
use sdl2::keyboard::Mod;
mod catalog;
pub(super) use catalog::{SHORTCUTS, same};

pub(super) fn command_name(action: Action) -> Option<&'static str> {
    catalog::BINDINGS
        .iter()
        .zip(SHORTCUTS)
        .find(|(v, _)| same(v.2, action))
        .map(|(_, v)| v.1)
}

pub(super) fn reserved(key: K, ctrl: bool) -> bool {
    let mods = if ctrl { Mod::LCTRLMOD } else { Mod::NOMOD };
    catalog::lookup(key, mods).is_some()
}

impl Player {
    /// Resolve a configured key only for its exact modifier combination.
    pub(super) fn key_binding(&self, k: K, held: Mod) -> Option<Action> {
        let flags = catalog::modifiers(held);
        if flags <= catalog::CTRL
            && let Some(a) = self.ui.bindings.lookup(k, flags == catalog::CTRL)
        {
            return Some(a);
        }
        catalog::lookup(k, held)
    }

    pub(super) fn shortcut(&self, k: K, held: Mod) -> Action {
        catalog::lookup(k, held).unwrap_or(Action::Key(k))
    }

    pub(super) fn binding_for(&self, action: Action) -> Option<String> {
        if let Action::RunCommand(i) = action {
            let key = &self.ui.commands.results.get(i)?.shortcut;
            return (!key.is_empty()).then(|| key.clone());
        }
        if let Some(label) = self.ui.bindings.configured(action) {
            return Some(label);
        }
        let entries = catalog::BINDINGS.iter().zip(SHORTCUTS);
        for (&(flags, key, a), &(label, _)) in entries {
            if !same(a, action) {
                continue;
            }
            let overridden = flags <= catalog::CTRL
                && self
                    .ui
                    .bindings
                    .lookup(key, flags == catalog::CTRL)
                    .is_some();
            if !overridden {
                return Some(label.to_owned());
            }
        }
        None
    }

    pub(super) fn label_bindings(&self, rows: &mut [(String, Action, bool)]) {
        for (text, action, _) in rows {
            if !catalog::BINDINGS.iter().any(|v| same(v.2, *action)) {
                continue;
            }
            if let Some((name, _)) = text.split_once("    ") {
                text.truncate(name.len());
            }
            if let Some(binding) = self.binding_for(*action) {
                text.push_str("    ");
                text.push_str(&binding);
            }
        }
    }

    pub(super) fn navigate_queue(&mut self, next: bool) {
        let lib = &self.ui.lib;
        let n = lib.tabs(self.list.len()).len();
        let index = if next {
            lib.following()
        } else {
            (lib.place() + n - 1) % n
        };
        self.switch_tab(Some(index));
    }

    pub(super) fn next_audio(&mut self, c: &mut Canvas) -> Result<(), String> {
        let n = self.media.as_ref().map_or(0, Playback::audio_tracks);
        if n > 1 {
            let i = (self.ui.audio_index + 1) % n;
            self.action(Action::Audio(i), c)?;
        }
        Ok(())
    }

    fn scroll_menu(&mut self, y: i32) -> bool {
        if y == 0 {
            return true;
        }
        if self.ui.menu == Some(Menu::Style) {
            self.ui.sub.style_wheel(y);
            return true;
        }
        self.ui.beside.scroll(self.ui.mouse, y) || self.interval_wheel(y)
    }

    pub(super) fn wheel(&mut self, y: i32, ctrl: bool) -> Option<Action> {
        if self.scroll_menu(y) {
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
        match self.hit(x, top) {
            Some(Action::Seek) => return Some(Action::Skip(5 * y.signum())),
            Some(Action::Volume) => return Some(volume),
            _ => (),
        }
        if let Some(binding) = self.ui.bindings.wheel(y) {
            return Some(binding);
        }
        if self.on_film(x, top) {
            return Some(volume);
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
    press_cases(p, c, (w, h), &mut draw);
    help_menu(p, c, font);
    titles(p, c, &mut draw);
    dialog_titles(p, c, &mut draw);
    overlay(p, c, (w, h), &mut draw);

    volume_overlay(p, c, font, w);
    p.ui.loud = None;
    p.ui.hidden = false;
    p.ui.full = false;
    (p.ui.layout, p.ui.collapsed, p.ui.over, p.volume) = old;
    draw(p, c);
}

#[cfg(test)]
type Draw<'a> = &'a mut dyn FnMut(&mut Player, &mut WindowCanvas);

#[cfg(test)]
fn press_cases(p: &mut Player, c: &mut Canvas, (w, h): (i32, i32), draw: Draw) {
    // The queue beside the picture and the controls below are not the picture.
    let film = (100, 200);
    assert!(p.on_film(film.0, film.1));
    assert!(!p.on_film(w - 20, h - 130));
    assert!(!p.on_film(w / 2, h - 4) && !p.on_film(100, 10));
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
}

#[cfg(test)]
fn titles(p: &mut Player, c: &mut Canvas, draw: Draw) {
    let film = (100, 200);
    // An open menu follows the mouse along the menu bar.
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
}

#[cfg(test)]
fn dialog_titles(p: &mut Player, c: &mut Canvas, draw: Draw) {
    let video = title(p, Menu::Video);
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
}

#[cfg(test)]
fn overlay(p: &mut Player, c: &mut Canvas, (w, h): (i32, i32), draw: Draw) {
    let film = (100, 200);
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
    let (none, ctrl) = (Mod::NOMOD, Mod::LCTRLMOD);
    let (shift, alt) = (Mod::RSHIFTMOD, Mod::LALTMOD);
    let jumps = [(none, 5), (shift, 3), (ctrl, 60), (ctrl | shift, 300)];
    for (held, seconds) in jumps {
        assert!(matches!(p.shortcut(K::Right, held), Action::Skip(v) if v == seconds));
        assert!(matches!(p.shortcut(K::Left, held), Action::Skip(v) if v == -seconds));
    }
    assert!(p.key_binding(K::Q, ctrl | alt).is_none());
    assert!(matches!(
        p.key_binding(K::Right, alt),
        Some(Action::Navigate(true))
    ));
    assert!(matches!(
        p.key_binding(K::T, ctrl | shift),
        Some(Action::ReopenTab)
    ));
    assert!(matches!(
        p.key_binding(K::Y, ctrl),
        Some(Action::Revision(true))
    ));
    check_aliases(p, ctrl, shift);
}

#[cfg(test)]
fn check_aliases(p: &Player, ctrl: Mod, shift: Mod) {
    let none = Mod::NOMOD;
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
