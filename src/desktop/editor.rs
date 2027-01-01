//! Single-line UTF-8 editing shared by addresses, search and save dialogs.

use super::*;
use std::cell::RefCell;
use std::ops::Range;

#[derive(Default)]
pub(super) struct Editor {
    // None follows the end, including text filled by a menu command.
    caret: Option<usize>,
    anchor: Option<usize>,
    pub positions: RefCell<Vec<(i32, usize)>>,
    pub dragging: bool,
}

impl Editor {
    pub fn position(&self, s: &str) -> usize {
        s.floor_char_boundary(self.caret.unwrap_or(s.len()).min(s.len()))
    }

    pub fn selection(&self, s: &str) -> Range<usize> {
        let tip = self.position(s);
        let anchor = s.floor_char_boundary(self.anchor.unwrap_or(tip));
        tip.min(anchor)..tip.max(anchor)
    }

    pub fn point(&mut self, x: i32, extend: bool) {
        let positions = self.positions.borrow();
        let near = positions.iter().min_by_key(|v| v.0.abs_diff(x));
        let Some(&(_, byte)) = near else {
            return;
        };
        if !extend {
            self.anchor = Some(byte);
        }
        self.caret = Some(byte);
        self.dragging = true;
    }

    fn select(&mut self, s: &str, key: K, extend: bool) {
        let now = self.position(s);
        let range = self.selection(s);
        let end = match key {
            K::Home => 0,
            K::End => s.len(),
            K::Left if !extend && !range.is_empty() => range.start,
            K::Right if !extend && !range.is_empty() => range.end,
            K::Left => s.floor_char_boundary(now.saturating_sub(1)),
            _ => s.ceil_char_boundary(now + 1),
        };
        self.anchor = extend.then_some(self.anchor.unwrap_or(now));
        self.caret = Some(end);
    }

    fn insert(&mut self, s: &mut String, value: &str, limit: usize) {
        let selected = self.selection(s);
        if s.len() - selected.len() + value.len() > limit {
            return;
        }
        let end = selected.start + value.len();
        s.replace_range(selected, value);
        self.anchor = None;
        self.caret = Some(end);
    }

    fn erase(&mut self, s: &mut String, key: K, ctrl: bool) {
        if self.selection(s).is_empty() {
            let direction = match (key, ctrl) {
                (K::Backspace, true) => K::Home,
                (K::Backspace, false) => K::Left,
                (_, true) => K::End,
                _ => K::Right,
            };
            self.select(s, direction, true);
        }
        self.insert(s, "", usize::MAX);
    }
}

type CopyResult = Result<(), String>;

impl Desktop {
    pub(super) fn field_value(&self) -> &str {
        match self.menu {
            Some(Menu::Network) => &self.url,
            Some(Menu::Search) => &self.lib.query,
            Some(Menu::Commands) => &self.commands.query,
            Some(Menu::Name | Menu::Bookmark) => &self.lib.input,
            _ => &self.sub.query,
        }
    }

    fn change_field<F>(&mut self, edit: F)
    where
        F: FnOnce(&mut Editor, &mut String, usize),
    {
        if self.menu == Some(Menu::Commands) {
            let before = self.commands.query.clone();
            edit(&mut self.editor, &mut self.commands.query, 160);
            if self.commands.query != before {
                self.commands.filter();
                self.page = 0;
            }
            return;
        }
        let (value, limit) = match self.menu {
            Some(Menu::Network) => (&mut self.url, 8192),
            Some(Menu::Name | Menu::Bookmark) => (&mut self.lib.input, 120),
            Some(Menu::Search) => {
                self.rows = Default::default();
                self.offset = 0;
                (&mut self.lib.query, 120)
            }
            Some(Menu::Find | Menu::Align) => (&mut self.sub.query, 160),
            _ => return,
        };
        self.page = 0;
        edit(&mut self.editor, value, limit);
    }

    pub(super) fn replace_field(&mut self, text: &str) {
        self.change_field(|editor, value, limit| {
            if text.len() <= limit && !text.chars().any(char::is_control) {
                *value = text.to_owned();
                *editor = Editor::default();
            }
        });
    }

    pub(super) fn insert(&mut self, text: &str) {
        if text.is_empty() || text.chars().any(char::is_control) {
            return;
        }
        self.change_field(|e, s, n| e.insert(s, text, n));
    }

    pub(super) fn move_caret(&mut self, k: K, ctrl: bool, shift: bool) {
        self.change_field(|editor, value, _| match k {
            K::A if ctrl => {
                editor.anchor = Some(0);
                editor.caret = Some(value.len());
            }
            K::Home | K::End | K::Left | K::Right => {
                editor.select(value, k, shift);
            }
            K::Backspace | K::Delete => editor.erase(value, k, ctrl),
            _ => (),
        });
    }

    pub fn copy_field(&mut self, ctx: &sdl2::Sdl, cut: bool) -> CopyResult {
        let s = self.field_value();
        let selected = self.editor.selection(s);
        if !selected.is_empty() {
            ctx.video()?.clipboard().set_clipboard_text(&s[selected])?;
            if cut {
                self.change_field(|e, s, n| e.insert(s, "", n));
            }
        }
        Ok(())
    }
}

#[test]
fn selection_and_deletion_preserve_utf8() {
    let mut text = String::from("Élève 🐻");
    let mut e = Editor::default();
    e.select(&text, K::Left, true);
    assert_eq!(&text[e.selection(&text)], "🐻");
    e.insert(&mut text, "雪", 120);
    e.erase(&mut text, K::Backspace, false);
    e.select(&text, K::Home, false);
    e.erase(&mut text, K::Delete, false);
    assert_eq!(text, "lève ");
    e.select(&text, K::End, false);
    e.select(&text, K::Right, false);
    e.insert(&mut text, "À", 6);
    assert_eq!(text, "lève ");
}

pub(super) fn matches_all(text: &str, query: &str) -> bool {
    let text = text.to_lowercase();
    query
        .split_whitespace()
        .all(|word| text.contains(&word.to_lowercase()))
}

#[test]
fn multiword_filter_is_unicode_aware() {
    assert!(matches_all("Été bleu.mov", "bleu ÉTÉ"));
    assert!(!matches_all("Été bleu.mov", "bleu hiver"));
    assert!(matches_all("Été bleu.mov", ""));
}
