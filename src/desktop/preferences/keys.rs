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

impl Draft {
    pub(super) fn binding_rows(&self) -> Vec<Row> {
        let mut rows = vec![heading("Additional shortcuts")];
        let aliases = &self.aliases;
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

    pub(super) fn clear_alias(&mut self, index: usize) -> Page {
        self.aliases.retain(|entry| entry.2 != index);
        Page::Shortcuts
    }
}

impl Player {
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
        let prefs = &self.ui.preferences;
        let has = |d: &Draft| d.aliases.iter().any(|a| a.2 == i);
        if prefs.draft.as_ref().is_some_and(has) {
            rows.push(row("Remove shortcut", Change::Clear(i), false));
        }
        let go = Change::Go(Page::Shortcuts);
        rows.push(row("Cancel assignment", go, false));
        rows
    }

    pub(super) fn bind(&mut self, index: usize, k: K, ctrl: bool) -> bool {
        if index >= COMMANDS.len() - 1 || modifier(k) || k.name().is_empty() {
            return false;
        }
        if self.built_in_key(k, ctrl) || self.reserved((k, ctrl), index) {
            return false;
        }
        let aliases = match &mut self.ui.preferences.draft {
            Some(draft) => &mut draft.aliases,
            None => &mut self.ui.bindings.aliases,
        };
        aliases.retain(|entry| entry.2 != index);
        aliases.push((k, ctrl, index));
        true
    }

    fn built_in_key(&self, k: K, ctrl: bool) -> bool {
        let held = if ctrl { Mod::LCTRLMOD } else { Mod::NOMOD };
        let unused = matches!(self.shortcut(k, held), Action::Key(a) if a == k);
        let zoom = ctrl && matches!(k, K::Num0 | K::Kp0);
        zoom || playback_key(k) || !unused
    }

    fn reserved(&self, (k, ctrl): (K, bool), index: usize) -> bool {
        if ctrl && matches!(k, K::Q | K::V) {
            return true;
        }
        if self.ui.bindings.lookup_file(k, ctrl).is_some() {
            return true;
        }
        let aliases = match &self.ui.preferences.draft {
            Some(draft) => &draft.aliases,
            None => &self.ui.bindings.aliases,
        };
        aliases
            .iter()
            .any(|&(key, held, i)| (key, held) == (k, ctrl) && i != index)
    }

    pub(super) fn capture_key(&mut self, index: usize, key: K, held: Mod) {
        if modifier(key) || self.ui.preferences.draft.is_none() {
            return;
        }
        if key == K::Escape {
            return self.preference(Change::Go(Page::Shortcuts));
        }
        if key == K::Backspace {
            self.preference(Change::Clear(index));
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
            self.preference(Change::Go(Page::Shortcuts));
        } else {
            let key = key_label(key, ctrl);
            self.ui.preferences.notice = format!("{key} is in use or reserved");
        }
    }
}
