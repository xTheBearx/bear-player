//! Dispatch transport keys, hit tests, dragging and volume feedback.

use super::*;

fn transport_key(key: K) -> Option<K> {
    Some(match key {
        K::AudioPlay => K::Space,
        K::AudioPrev => K::P,
        K::AudioNext => K::N,
        K::AudioStop => K::S,
        _ => return None,
    })
}
impl Player {
    // Media keys are independent of text entry. Consume repeats without
    // toggling twice or skipping through the playlist while a key is held.
    pub(super) fn media_key(
        &mut self,
        event: &Event,
        c: &mut WindowCanvas,
    ) -> Result<bool, String> {
        let Event::KeyDown {
            keycode: Some(key),
            keymod,
            repeat,
            ..
        } = *event
        else {
            return Ok(false);
        };
        let Some(transport) = transport_key(key) else {
            return Ok(false);
        };
        if !repeat {
            let ctrl =
                keymod.intersects(sdl2::keyboard::Mod::LCTRLMOD | sdl2::keyboard::Mod::RCTRLMOD);
            if let Some(action) = self.ui.bindings.lookup(key, ctrl) {
                self.action(action, c)?;
            } else {
                self.key(transport);
            }
        }
        Ok(true)
    }
    /// The title of the menu bar at this place.
    pub(super) fn title(&self, x: i32, y: i32) -> Option<Menu> {
        let mut all = self.ui.titles.iter();
        all.find(|(r, _)| r.contains_point((x, y))).map(|t| t.1)
    }
    /// Switch menus on hover, except while editing or answering prompts.
    pub(super) fn next_title(&self, x: i32, y: i32) -> Option<Menu> {
        let open = self.ui.menu?;
        if open == Menu::Main && self.ui.full {
            return self.title(x, y).filter(|m| *m != open);
        }
        let home = view::home(open);
        let stays = matches!(
            open,
            Menu::Network
                | Menu::Playlist
                | Menu::Decoder(_)
                | Menu::Find
                | Menu::Align
                | Menu::Sound
                | Menu::Defaults
        );
        if stays || !view::TITLES.iter().any(|t| t.0 == home) {
            return None;
        }
        self.title(x, y).filter(|m| *m != home)
    }
    /// Nothing is held any longer. Another program may get to know that the
    /// button was let go, and the player would wait for that for ever.
    pub(super) fn let_go(&mut self) {
        self.ui.dial = None;
        self.ui.editor.dragging = false;
        self.ui.scrolling = None;
        self.release();
        self.ui.scrub = false;
        self.ui.drag = None;
        self.ui.hover = None
    }
    pub(super) fn hit(&self, x: i32, y: i32) -> Option<Action> {
        // An open menu covers the window, but not the other titles.
        if let Some(menu) = self.title(x, y) {
            return Some(Action::Menu(menu));
        }
        self.ui
            .buttons
            .iter()
            .rev()
            .find(|(r, _)| r.contains_point((x, y)))
            .map(|t| t.1)
    }
    pub(super) fn slide(&mut self, x: i32) {
        if let Some((left, width)) = self.ui.dial {
            let volume = (x - left) as f32 / width as f32 * LOUDEST;
            // The mark at 100 % is easy to meet.
            self.volume = if (volume - 1.).abs() < 0.04 {
                1.
            } else {
                volume.clamp(0., LOUDEST)
            }
        }
    }
    /// Show the volume for a while whenever it changes, by whatever means.
    pub(super) fn watch_volume(&mut self, asked: bool) {
        let old = self.ui.volume.replace(self.volume);
        if asked || old.is_some_and(|v| v != self.volume) {
            self.ui.loud = Some(Instant::now())
        }
    }
}
