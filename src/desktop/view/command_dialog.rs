//! Put the command filter and results in a stable, keyboard-first dialog.

use super::*;
use look::tokens::{DIALOG_MARGIN, DIALOG_TITLE, MENU_ROW, SCROLL_BAR};

const TITLE: &str = "Search commands";

struct Layout {
    panel: Rect,
    field: Rect,
    list: Rect,
    capacity: usize,
}

impl Layout {
    fn new((w, h): (i32, i32)) -> Self {
        let margin = DIALOG_MARGIN + 2;
        let top = DIALOG_TITLE + 4 + margin;
        let overhead = top + 28 + 6 + margin;
        let rows = ((h - 16 - overhead) / MENU_ROW).clamp(1, 14);
        let width = (w - 16).clamp(1, 552);
        let height = rows * MENU_ROW + overhead;
        let panel = rect((w - width) / 2, (h - height) / 2, width, height);
        let left = panel.x() + margin;
        let inner = width - 2 * margin;
        let field = rect(left, panel.y() + top, inner, 28);
        let list = rect(left, field.bottom() + 6, inner, rows * MENU_ROW);
        Self {
            panel,
            field,
            list,
            capacity: rows as usize,
        }
    }

    fn row(&self, n: usize, scroll: bool) -> Rect {
        let width = self.list.width() as i32 - if scroll { SCROLL_BAR } else { 0 };
        let y = self.list.y() + n as i32 * MENU_ROW;
        rect(self.list.x(), y, width, MENU_ROW)
    }
}

pub(super) fn draw(b: &mut Bar, p: &mut Player, size: (i32, i32)) {
    let layout = Layout::new(size);
    let (list, capacity) = (layout.list, layout.capacity);
    p.refresh_commands(capacity);
    let first = p.ui.page;
    let total = p.ui.commands.results.len();
    p.ui.long = total > capacity;
    p.ui.reveal = false;
    b.dialog(layout.panel, TITLE, Action::Hide);
    b.field(layout.field, TITLE, p);
    results(b, &p.ui, &layout);
    let bar = rect(
        list.right() - SCROLL_BAR,
        list.y(),
        SCROLL_BAR,
        list.height() as i32,
    );
    b.scrollbar(bar, first, capacity, total);
}

fn results(b: &mut Bar, ui: &Desktop, layout: &Layout) {
    let commands = &ui.commands;
    let first = ui.page;
    if commands.results.is_empty() {
        empty(b, layout.row(0, false));
    }
    for (n, item) in commands
        .results
        .iter()
        .enumerate()
        .skip(first)
        .take(layout.capacity)
    {
        let r = layout.row(n - first, ui.long);
        let words = format!("{}    {}", item.name, item.shortcut);
        if item.enabled {
            let selected = commands.cursor == Some(n);
            choice(b, r, &words, (n, selected));
        } else {
            disabled(b, r, &words);
        }
    }
}

fn choice(b: &mut Bar, r: Rect, words: &str, (n, selected): (usize, bool)) {
    let mut theme = b.theme;
    if selected || r.contains_point(b.mouse) {
        fill(b.c, r, theme.selection);
        theme = theme.selected();
    }
    b.entry_text(r, words, theme);
    b.labels.mark(b.buttons.len(), words, selected);
    b.buttons.push((r, Action::RunCommand(n)));
}

fn disabled(b: &mut Bar, r: Rect, words: &str) {
    let mut theme = b.theme;
    theme.ink = theme.faint;
    theme.muted = theme.faint;
    b.entry_text(r, words, theme);
    b.labels.mark(b.buttons.len(), words, false);
    b.buttons.push((r, Action::Keep));
}

fn empty(b: &mut Bar, r: Rect) {
    let text = "No matching commands";
    let at = (r.x() + 12, r.center().y + 4);
    b.labels.note(r, text);
    label(
        b.c,
        text,
        (at, r.width() as i32 - 24),
        (b.f, TEXT, b.theme.muted),
    );
}

#[test]
fn results_fill_the_list_and_leave_the_scrollbar_clear() {
    for size in [(320, 180), (560, 340), (860, 480), (1920, 1080)] {
        let layout = Layout::new(size);
        assert!(layout.panel.x() >= 8 && layout.panel.y() >= 8);
        assert!(layout.field.bottom() < layout.list.y());
        let last = layout.capacity - 1;
        assert_eq!(layout.row(last, true).bottom(), layout.list.bottom());
        assert_eq!(layout.row(0, false).right(), layout.list.right());
        assert_eq!(
            layout.row(0, true).right(),
            layout.list.right() - SCROLL_BAR
        );
    }
}
