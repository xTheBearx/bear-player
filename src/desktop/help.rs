//! Route Help menu commands and manual tab events on the desktop thread.
use super::{Action, Event, K, Menu, Player, WindowCanvas as Canvas, manual::Target};
use sdl2::keyboard::Mod;
use sdl2::mouse::MouseButton;

type Input = Result<bool, String>;

impl Player {
    pub(super) fn read_manual(&mut self, target: Target, old: Option<Menu>) {
        let guide = Some(Menu::Guide);
        let can_switch = matches!(target, Target::Resume | Target::Close);
        if old != guide && (!can_switch || old.is_some()) {
            self.ui.menu = old;
        } else if self.ui.manual.select(target) {
            self.ui.menu = guide;
        }
    }

    pub(super) fn manual_event(&mut self, e: &Event, c: &mut Canvas) -> Input {
        let active = self.ui.menu == Some(Menu::Guide);
        if !active && !self.ui.manual.open {
            return Ok(false);
        }
        if let Event::MouseButtonDown {
            mouse_btn, x, y, ..
        } = *e
        {
            self.ui.mouse = (x, y);
            let target = self.hit(x, y);
            if middle(mouse_btn, target) {
                self.action(Action::Manual(Target::Close), c)?;
                return Ok(true);
            }
            if active && mouse_btn == MouseButton::Left {
                if let Some(action) = target.filter(manual_hit) {
                    self.action(action, c)?;
                    self.ui.manual.pointer(y, true);
                }
                return Ok(true);
            }
        }
        if !active {
            return Ok(false);
        }
        self.read_event(e, c)
    }

    fn manual_wheel(&mut self, delta: i32, c: &Canvas) {
        let held = c.window().subsystem().sdl().keyboard().mod_state();
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let (x, y) = self.ui.mouse;
        let over = match self.hit(x, y) {
            Some(Action::Manual(target)) => Some(target),
            _ => None,
        };
        self.ui.manual.wheel(delta, ctrl, over);
    }

    fn manual_key(&mut self, k: K, held: Mod, c: &mut Canvas) -> Result<(), String> {
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        if ctrl && k == K::V {
            self.ui.manual.paste(c);
        } else if let Some(a @ Action::Menu(Menu::Commands)) = self.key_binding(k, held) {
            self.action(a, c)?;
        } else if let Some(target) = self.ui.manual.key(k, held) {
            self.action(Action::Manual(target), c)?;
        }
        Ok(())
    }

    fn read_event(&mut self, e: &Event, c: &mut Canvas) -> Input {
        let state = &mut self.ui.manual;
        match e {
            Event::KeyDown {
                keycode: Some(k),
                keymod,
                ..
            } => {
                self.manual_key(*k, *keymod, c)?;
            }
            Event::TextInput { text, .. } => state.edit(text, false),
            Event::MouseWheel { y, .. } => self.manual_wheel(*y, c),
            Event::MouseMotion {
                x, y, mousestate, ..
            } => {
                self.ui.mouse = (*x, *y);
                state.pointer(*y, mousestate.left());
            }
            Event::MouseButtonUp { .. } => state.pointer(0, false),
            Event::MouseButtonDown { .. } => (),
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn manual_hit(action: &Action) -> bool {
    matches!(action, Action::Manual(_) | Action::Menu(_))
}

fn middle(button: MouseButton, target: Option<Action>) -> bool {
    use Target::*;
    let tab = matches!(target, Some(Action::Manual(Close | Resume)));
    button == MouseButton::Middle && tab
}

#[test]
fn only_middle_click_closes_a_manual_tab() {
    let tab = Some(Action::Manual(Target::Resume));
    assert!(middle(MouseButton::Middle, tab));
    assert!(!middle(MouseButton::Left, tab));
    assert!(!middle(
        MouseButton::Middle,
        Some(Action::Manual(Target::Search))
    ));
}

impl Player {
    pub(super) fn open_diagnostics(&mut self) {
        if let Err(message) = self.ui.folder.open(self.ui.history.file.as_deref()) {
            self.msg = message.into();
        }
    }
    pub(super) fn poll_diagnostics(&mut self) {
        if let Err(message) = self.ui.notes.poll() {
            self.msg = message.into();
        }
        if let Err(message) = self.ui.folder.poll() {
            self.msg = message.into();
        }
    }
}

impl Player {
    pub(super) fn publisher_action(
        &mut self,
        action: Action,
        c: &Canvas,
        previous: (Option<Menu>, usize),
    ) {
        (self.ui.menu, self.ui.page) = previous;
        if self.ui.menu == Some(Menu::Updates) && self.ui.updates.installing() {
            return;
        }
        match action {
            Action::SigningDetails => self.ui.signing_details ^= true,
            Action::CopyFingerprint if self.ui.signing_details => {
                let board = c.window().subsystem().clipboard();
                self.msg = match board.set_clipboard_text(super::signature::fingerprint()) {
                    Ok(()) => "Fingerprint copied",
                    Err(_) => "Cannot copy fingerprint",
                }
                .into();
            }
            Action::ReleaseNotes => self.open_release_notes(),
            _ => {}
        }
    }

    fn open_release_notes(&mut self) {
        let tag = match self.ui.menu {
            Some(Menu::About) => Some(super::view::VERSION),
            _ => self.ui.updates.latest(),
        };
        if let Some(tag) = tag
            && let Err(message) = self.ui.notes.open(tag)
        {
            self.msg = message.into();
        }
    }

    pub(super) fn update_action(&mut self, action: Action) {
        use Action::{CheckUpdate, DownloadUpdate, InstallUpdate};
        self.ui.menu = Some(Menu::Updates);
        match action {
            CheckUpdate => self.ui.updates.check(),
            DownloadUpdate => self.ui.updates.download(),
            InstallUpdate => self.request_install(),
            Action::ReleasePage => self.ui.updates.page(),
            _ => unreachable!("expected an update command"),
        }
    }

    pub(super) fn request_install(&mut self) {
        if self.ui.updates.ready() && self.confirm_exit(true) {
            self.ui.updates.install();
        }
    }

    pub(super) fn poll_update(&mut self) -> Option<bool> {
        use Menu::{Unsaved, Updates};
        if !matches!(self.ui.menu, Some(Updates | Unsaved)) {
            self.ui.updates.cancel();
        }
        self.ui.updates.poll()
    }
}
