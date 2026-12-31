//! Keep queue selection independent of playback, including duplicate paths.

use super::*;
use sdl2::keyboard::Mod;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Rows {
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    pub cursor: Option<usize>,
    pub active: bool,
}

impl Rows {
    pub fn selected(&self, i: usize) -> bool {
        self.selected.contains(&i)
    }
    pub fn count(&self) -> usize {
        self.selected.len()
    }

    fn choose(&mut self, visible: &[usize], i: usize, ctrl: bool, shift: bool) {
        if !ctrl {
            self.selected.clear();
        }
        self.cursor = Some(i);
        self.active = true;
        if shift {
            let a = self.anchor.unwrap_or(i);
            let range = a.min(i)..=a.max(i);
            self.selected
                .extend(visible.iter().copied().filter(|v| range.contains(v)));
        } else {
            self.anchor = Some(i);
            if !self.selected.insert(i) {
                self.selected.remove(&i);
            }
        }
    }

    fn move_cursor(
        &mut self,
        visible: &[usize],
        key: K,
        page: usize,
        shift: bool,
    ) -> Option<usize> {
        let last = visible.len().checked_sub(1)?;
        let here = visible
            .iter()
            .position(|i| Some(*i) == self.cursor)
            .unwrap_or(0);
        let at = match key {
            K::Home => 0,
            K::End => last,
            K::Up => here.saturating_sub(1),
            K::Down => (here + 1).min(last),
            K::PageUp => here.saturating_sub(page),
            K::PageDown => (here + page).min(last),
            _ => return None,
        };
        self.choose(visible, visible[at], false, shift);
        Some(at)
    }
}

type Click = Option<Action>;

impl Player {
    fn visible_rows(&self) -> Vec<usize> {
        let mut rows = self.list.iter().enumerate();
        rows.by_ref()
            .filter_map(|(i, path)| self.ui.lib.accepts(path).then_some(i))
            .collect()
    }

    pub(super) fn select_all(&mut self) {
        let rows = self
            .ui
            .buttons
            .iter()
            .any(|v| matches!(v.1, Action::Track(_)));
        if !rows {
            return;
        }
        let visible = self.visible_rows();
        let rows = &mut self.ui.rows;
        rows.cursor = visible.first().copied();
        rows.anchor = rows.cursor;
        rows.selected = visible.into_iter().collect();
        rows.active = true;
    }

    pub(super) fn row_click(&mut self, i: usize, held: (Mod, bool)) -> Click {
        let (mods, double) = held;
        let ctrl = mods.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
        let shift = mods.intersects(Mod::LSHIFTMOD | Mod::RSHIFTMOD);
        let rows = if shift {
            self.visible_rows()
        } else {
            Vec::new()
        };
        if i >= self.list.len() {
            return None;
        }
        self.ui.rows.choose(&rows, i, ctrl, shift);
        self.ui.pointer_focus(-1, -1);
        if double && !ctrl && !shift {
            self.let_go();
            return Some(Action::Track(i));
        }
        if !ctrl && !shift {
            self.ui.drag = Some(i);
        }
        None
    }

    pub(super) fn queue_key(&mut self, k: K, shift: bool) -> Option<Action> {
        if self.ui.menu.is_some() {
            return None;
        }
        let track = |a| matches!(a, Action::Track(_));
        let focus = self.ui.focused_control().is_some_and(|v| track(v.1));
        if !self.ui.rows.active && !focus {
            return None;
        }
        let page = self.ui.buttons.iter().filter(|v| track(v.1)).count();
        if page == 0 {
            return None;
        }
        let visible = self.visible_rows();
        let rows = &mut self.ui.rows;
        rows.cursor.get_or_insert(self.idx);
        if matches!(k, K::Return | K::KpEnter | K::Space) {
            let i = rows.cursor?;
            return visible.contains(&i).then_some(Action::Track(i));
        }
        if k == K::Escape {
            *rows = Rows::default();
            return Some(Action::Keep);
        }
        let at = rows.move_cursor(&visible, k, page, shift)?;
        let first = (at + 1).saturating_sub(page);
        self.ui.offset = self.ui.offset.clamp(first, at);
        Some(Action::Keep)
    }

    pub(super) fn remove_selection(&mut self) {
        let rows = std::mem::take(&mut self.ui.rows);
        if rows.count() == 0 {
            return;
        }
        let old = self.idx;
        let playing = rows.selected(old);
        let paused = !self.playing;
        if playing {
            self.remember();
        }
        let mut index = 0;
        self.list.retain(|_| {
            let keep = !rows.selected(index);
            index += 1;
            keep
        });
        self.idx = old.saturating_sub(rows.selected.range(..old).count());
        if self.list.is_empty() {
            self.clear();
        } else if playing {
            self.media = None;
            self.load(self.idx.min(self.list.len() - 1));
            self.playing &= !paused;
        } else {
            self.reset_order();
        }
    }

    pub(super) fn context_menu(&mut self, x: i32, y: i32) -> Option<Action> {
        if self.ui.menu.is_some() {
            return None;
        }
        let row = match self.hit(x, y) {
            Some(Action::Track(i) | Action::Drop(i)) => {
                if !self.ui.rows.selected(i) {
                    self.ui.rows.choose(&[], i, false, false);
                }
                Some(i)
            }
            _ if self.on_film(x, y) => None,
            _ => return None,
        };
        self.ui.context = (x, y);
        Some(Action::Menu(Menu::Context(row)))
    }
}

#[test]
fn filtered_ranges_follow_indices_even_with_ten_thousand_items() {
    let visible: Vec<_> = (0..10_000).step_by(2).collect();
    let mut rows = Rows::default();
    rows.choose(&visible, 2, false, false);
    rows.choose(&visible, 10, false, true);
    assert_eq!(rows.count(), 5);
    assert!(!rows.selected(3));
    rows.choose(&visible, 4, true, false);
    assert!(!rows.selected(4));
    rows.move_cursor(&visible, K::End, 10, false);
    assert_eq!(rows.cursor, Some(9998));
    rows.move_cursor(&visible, K::PageUp, 10, true);
    assert_eq!(rows.count(), 11);
    rows.move_cursor(&visible, K::Home, 10, false);
    assert!(rows.selected(0));
}
