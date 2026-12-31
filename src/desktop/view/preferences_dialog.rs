//! Show categories, staged controls and a preview inside one settings dialog.

use super::*;
use preferences::{Change, Draft, PAGES, Page};

type Size = (i32, i32);

const WIDTH: i32 = 738;
const HEIGHT: i32 = 454;

pub(super) fn draw(b: &mut Bar, p: &mut Player, (w, h): Size, page: Page) {
    let close = Action::Preference(Change::Close);
    if w < WIDTH || h < HEIGHT {
        let area = rect(4, (h - 84) / 2, w - 8, 84);
        b.dialog(area, "Preferences", close);
        let at = (area.x() + 12, area.y() + 64);
        let hint = "Enlarge the window to edit";
        label(b.c, b.f, hint, at, TEXT, b.theme.ink, w - 32);
        return;
    }
    if p.ui.preferences.draft.is_none() {
        p.begin_preferences();
    }
    let area = rect((w - WIDTH) / 2, (h - HEIGHT) / 2, WIDTH, HEIGHT);
    b.dialog(area, "Preferences", close);
    categories(b, area, page);
    let rows = p.preference_rows(page);
    let origin = (area.x() + 193, area.y() + 65);
    let focus = p.ui.preferences.focus;
    if page == Page::Main || page == Page::Toolbar {
        preview(b, p, area);
    }
    choices(b, origin, &rows, focus);
    footer(b, area, page);
}

fn categories(b: &mut Bar, area: Rect, page: Page) {
    let (x, y) = (area.x() + 13, area.y() + 49);
    let line = rect(x + 166, y, 1, 344);
    fill(b.c, line, b.theme.edge);
    for (i, (target, name)) in PAGES.iter().enumerate() {
        let slot = rect(x, y + 36 * i as i32, 154, 30);
        let change = Action::Preference(Change::Go(*target));
        b.button(slot, name, change, *target == page.category());
    }
}

fn choices(b: &mut Bar, (x, y): (i32, i32), rows: &[menus::Row], focus: usize) {
    let Some((title, rest)) = rows.split_first() else {
        return;
    };
    label(b.c, b.f, &title.0, (x, y), 14., b.theme.ink, 516);
    let split = rest.len() > 13;
    let mut gap = 0;
    let width = if split { 256 } else { 526 };
    for (i, (name, action, on)) in rest.iter().enumerate() {
        let left = x + (i / 13) as i32 * 268;
        let top = y + 11 + (i % 13) as i32 * 24;
        if matches!(action, Action::Preference(Change::Scale(None))) {
            let at = (x, top + 24);
            label(b.c, b.f, "Interface size", at, 14., b.theme.ink, width);
            gap = 36;
        }
        let r = rect(left, top + gap, width, 24);
        if matches!(action, Action::Keep) {
            let at = (left, top + 16);
            label(b.c, b.f, name, at, TEXT, b.theme.muted, width);
        } else {
            b.entry(r, name, *action, *on);
            if i == focus {
                look::frame(b.c, r, b.theme.accent);
            }
        }
    }
}

fn preview(b: &mut Bar, p: &Player, area: Rect) {
    let Some(draft) = &p.ui.preferences.draft else {
        return;
    };
    let (x, y) = (area.x() + 13, area.y() + 239);
    label(b.c, b.f, "Preview", (x, y), TEXT, b.theme.muted, 154);
    let theme = draft.look.theme(p.ui.history.accent);
    let r = rect(x, y + 10, 154, 124);
    fill(b.c, r, theme.window);
    look::frame(b.c, r, theme.outline);
    let size = 13. * draft.size.unwrap_or(100) as f32 / 100.;
    label(b.c, b.f, "Aa", (x + 12, y + 58), size, theme.ink, 120);
    fill(b.c, rect(x + 1, y + 72, 152, 61), theme.chrome);
    fill(b.c, rect(x + 8, y + 80, 138, 3), theme.outline);
    fill(b.c, rect(x + 8, y + 80, 55, 3), theme.accent);
    theme.thumb(b.c, x + 63, y + 81, 5);
    toolbar(b, (x + 15, y + 98), draft, theme);
}

fn toolbar(b: &mut Bar, (x, y): (i32, i32), draft: &Draft, theme: Theme) {
    let controls = [
        (K::P, Icon::Previous),
        (K::Space, Icon::Play),
        (K::N, Icon::Next),
        (K::S, Icon::Stop),
        (K::X, Icon::Shuffle),
        (K::R, Icon::Repeat),
        (K::F, Icon::Full),
    ];
    let mut left = x;
    for (key, icon) in controls {
        if draft.shows(key) {
            theme.icon(b.c, icon, left, y, theme.ink);
            left += 20;
        }
    }
    if draft.shows(K::C) {
        label(b.c, b.f, "CC", (x - 7, y + 28), TEXT, theme.ink, 30);
    }
}

fn footer(b: &mut Bar, area: Rect, page: Page) {
    let (x, y) = (area.x() + 13, area.bottom() - 42);
    fill(b.c, rect(x, y - 10, WIDTH - 26, 1), b.theme.edge);
    let hint = if matches!(page, Page::Assign(_)) {
        "Backspace removes the shortcut · Esc cancels assignment"
    } else {
        "Tab for category · ↑ ↓ select · Enter edits · Ctrl+Enter applies"
    };
    label(b.c, b.f, hint, (x, y + 19), TEXT, b.theme.muted, 514);
    let apply = Action::Preference(Change::Apply);
    let close = Action::Preference(Change::Close);
    let r = rect(area.right() - 191, y, 85, 30);
    b.button(r, "Apply", apply, true);
    let r = rect(area.right() - 98, y, 85, 30);
    b.button(r, "Cancel", close, false);
}
