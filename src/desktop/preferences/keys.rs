//! Add a keyboard alias without replacing a built-in or file binding.

use super::*;
use bindings::COMMANDS;

fn key_label(key: K, ctrl: bool) -> String {
    if ctrl {
        format!("Ctrl+{}", key.name())
    } else {
        key.name()
    }
}

fn name(index: usize) -> String {
    COMMANDS[index].0.replace('_', " ")
}

fn modifier(key: K) -> bool {
    let controls = [K::LCtrl, K::RCtrl, K::LShift, K::RShift];
    let others = [K::LAlt, K::RAlt, K::LGui, K::RGui];
    controls.contains(&key) || others.contains(&key)
}

// Playback actions returned as bare Key events are processed later.
fn playback_key(key: K) -> bool {
    const EDIT: &[K] = &[
        K::Comma,
        K::Period,
        K::LeftBracket,
        K::RightBracket,
        K::Backslash,
        K::Space,
        K::Up,
        K::Down,
        K::PageUp,
        K::PageDown,
        K::Minus,
        K::Equals,
        K::Escape,
        K::Return,
        K::KpEnter,
        K::Tab,
        K::Home,
        K::End,
        K::Backspace,
    ];
    let tools = [K::F3, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10];
    let sound = [K::C, K::G, K::H, K::M, K::D];
    let video = [K::Y, K::U, K::F, K::Z, K::I, K::X, K::S, K::N, K::P, K::R];
    [EDIT, &tools, &sound, &video]
        .iter()
        .any(|keys| keys.contains(&key))
}

impl Player {
    pub(super) fn binding_rows(&self) -> Vec<Row> {
        let mut rows = vec![heading("Additional shortcuts")];
        let aliases = &self.ui.bindings.aliases;
        for i in 0..COMMANDS.len() - 1 {
            let binding = aliases.iter().find(|v| v.2 == i);
            let label = binding
                .map(|&(k, c, _)| key_label(k, c))
                .unwrap_or_else(|| "Set…".to_string());
            let title = format!("{}    {label}", name(i));
            rows.push(row(title, Change::Go(Page::Assign(i)), false));
        }
        rows
    }

    pub(super) fn capture_rows(&self, i: usize) -> Vec<Row> {
        let note = &self.ui.preferences.notice;
        let instruction = if note.is_empty() {
            "Press a key, optionally with Ctrl. Escape cancels."
        } else {
            note
        };
        let mut rows = vec![
            heading(format!("Shortcut for {}", name(i))),
            heading(instruction),
        ];
        if self.ui.bindings.aliases.iter().any(|a| a.2 == i) {
            rows.push(row("Remove shortcut", Change::Clear(i), false));
        }
        rows
    }

    pub(super) fn bind(&mut self, index: usize, k: K, ctrl: bool) -> bool {
        if index >= COMMANDS.len() - 1 || modifier(k) || k.name().is_empty() {
            return false;
        }
        let held = if ctrl { Mod::LCTRLMOD } else { Mod::NOMOD };
        let unused = matches!(self.shortcut(k, held), Action::Key(a) if a == k);
        let zoom = ctrl && matches!(k, K::Num0 | K::Kp0);
        if zoom || playback_key(k) || !unused || self.reserved(k, ctrl) {
            return false;
        }
        let aliases = &mut self.ui.bindings.aliases;
        aliases.retain(|entry| entry.2 != index);
        aliases.push((k, ctrl, index));
        true
    }

    fn reserved(&self, k: K, ctrl: bool) -> bool {
        if ctrl && matches!(k, K::Q | K::V) {
            return true;
        }
        self.ui.bindings.lookup(k, ctrl).is_some()
    }

    pub(super) fn capture_key(&mut self, index: usize, key: K, held: Mod) {
        if modifier(key) {
            return;
        }
        if key == K::Backspace {
            let page = self.clear_alias(index);
            self.ui.menu = Some(Menu::Preferences(page));
            return;
        }
        let ctrl = held.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let extra = Mod::LSHIFTMOD
            | Mod::RSHIFTMOD
            | Mod::LALTMOD
            | Mod::RALTMOD
            | Mod::LGUIMOD
            | Mod::RGUIMOD;
        if held.intersects(extra) {
            self.ui.preferences.notice = "Use only a key or Ctrl + key".into();
        } else if self.bind(index, key, ctrl) {
            self.save_preferences();
            self.preference(Change::Go(Page::Shortcuts));
        } else {
            let key = key_label(key, ctrl);
            self.ui.preferences.notice = format!("{key} is in use or reserved");
        }
    }

    pub(super) fn clear_alias(&mut self, i: usize) -> Page {
        self.ui.bindings.aliases.retain(|entry| entry.2 != i);
        self.save_preferences();
        Page::Shortcuts
    }
}
