//! Preview text captions on the current frame before committing their style.
use super::*;
use captions::{Captions, Edit, Field};

const LIST_ROWS: usize = 20;
const STEP: i32 = 42;

struct Layout {
    area: Rect,
    preview: Rect,
    fields: Rect,
}

fn layout((w, h): (i32, i32)) -> Layout {
    let width = (w - 16).clamp(376, 828);
    let stacked = width < 540;
    let height = if stacked {
        (h - 12).clamp(464, 534)
    } else {
        384
    };
    let area = rect((w - width) / 2, (h - height) / 2, width, height);
    let x = area.x() + 16;
    let y = area.y() + 72;
    let fields = rect(area.right() - 360, area.bottom() - 331, 344, 242);
    let preview = if stacked {
        rect(x, y, width - 32, fields.y() - y - 8)
    } else {
        rect(x, y, fields.x() - x - 18, 236)
    };
    Layout {
        area,
        preview,
        fields,
    }
}

pub(super) fn draw(b: &mut Bar, p: &Player, s: &Surface, size: (i32, i32)) {
    if size.0 < 392 || size.1 < 396 || (size.0 < 556 && size.1 < 476) {
        let r = rect(4, (size.1 - 84) / 2, size.0 - 8, 84);
        b.dialog(r, "Caption appearance", Action::Edit(Edit::Cancel));
        let at = (r.x() + 12, r.y() + 64);
        let hint = "Enlarge the window to edit";
        label(b.c, hint, (at, size.0 - 24), (b.f, TEXT, b.theme.ink));
        return;
    }
    let cc = &p.ui.sub;
    let Layout {
        area,
        preview,
        fields,
    } = layout(size);
    b.dialog(area, "Caption appearance", Action::Edit(Edit::Cancel));
    let title = (preview.x(), preview.y() - 9);
    label(b.c, "Preview", (title, 95), (b.f, TEXT, b.theme.ink));
    fill(b.c, preview, b.theme.window);
    movie(b.c, p, s, zoom::area(preview));
    cc.preview(b.c, b.f, preview);
    let button = controls(b, &p.ui, fields);
    footer(b, area, cc.editor.focus);
    if let Some(cursor) = cc.list_cursor() {
        dropdown(b, cc, button, cursor);
    }
}

fn movie(c: &mut WindowCanvas, p: &Player, surface: &Surface, target: Rect) {
    let Some((path, shown, place, native)) = &surface.last else {
        return;
    };
    if p.list.get(p.idx) != Some(path) || p.media.is_none() {
        return;
    }
    let dest = fit(*shown, target);
    if *native {
        if let Some(card) = &surface.program {
            let _ = card.draw(c, *place, dest);
        }
    } else if let Some((_, _, _, tex)) = &surface.cached {
        let _ = place.draw(c, tex, dest);
    }
}

fn fit(shown: Rect, target: Rect) -> Rect {
    let (w, h) = (shown.width() as f64, shown.height() as f64);
    let sx = target.width() as f64 / w;
    let sy = target.height() as f64 / h;
    let scale = sx.min(sy);
    let (dx, dy) = ((w * scale) as i32, (h * scale) as i32);
    let center = target.center();
    rect(center.x - dx / 2, center.y - dy / 2, dx, dy)
}

fn controls(b: &mut Bar, ui: &Desktop, fields: Rect) -> Rect {
    let cc = &ui.sub;
    let x = fields.x();
    let row = |i| rect(x + 96, fields.y() + i * STEP, 248, 32);
    for (i, field) in Field::ALL.into_iter().enumerate() {
        let r = row(i as i32);
        let pos = (x, r.center().y + 4);
        label(b.c, field.name(), (pos, 94), (b.f, TEXT, b.theme.ink));
        let index = cc.selected(field);
        let first = b.buttons.len();
        let list = field.dropdown(cc.fonts.len());
        if list {
            choice_button(b, r, &cc.field_label(field, index), field);
            swatch(b, r, field, index);
        } else {
            options(b, field, r, ui);
        }
        let active = cc.editor.focus == Some(i);
        let offset = if list { 0 } else { cc.focused_option(field) };
        b.labels.focused(first + offset, active);
        focus(b, r, active);
    }
    row(cc.editor.focus.unwrap_or(0) as i32)
}

fn focus(b: &mut Bar, r: Rect, active: bool) {
    if active {
        let mut outline = r;
        outline.set_x(r.x() - 1);
        outline.set_y(r.y() - 1);
        outline.set_width(r.width() + 2);
        outline.set_height(r.height() + 2);
        look::focus(b.c, outline, b.theme.accent);
    }
}

fn options(b: &mut Bar, field: Field, r: Rect, ui: &Desktop) {
    let pill = &ui.caption_pills[field as usize];
    let names = ui.sub.option_labels(field);
    let opts = names.iter().enumerate().map(|(i, s)| {
        let pick = Action::Edit(Edit::Pick(field, i));
        (None, s.as_str(), pick)
    });
    let opts = opts.collect::<Vec<_>>();
    let width = (r.width() as i32 - 2) / opts.len() as i32;
    let at = (r.x(), r.y(), r.height() as i32);
    b.switch(at, &opts, Some(width), pill);
}

fn swatch(b: &mut Bar, r: Rect, field: Field, index: usize) {
    if field != Field::Color || index == 0 {
        return;
    }
    let patch = rect(r.right() - 47, r.center().y - 7, 14, 14);
    fill(b.c, patch, captions::COLORS[index].1);
    look::frame(b.c, patch, b.theme.outline);
}

fn choice_button(b: &mut Bar, r: Rect, name: &str, field: Field) {
    let color = if r.contains_point(b.mouse) {
        b.theme.hover
    } else {
        b.theme.panel
    };
    fill(b.c, r, color);
    look::frame(b.c, r, b.theme.edge);
    let y = r.center().y;
    let width = r.width() as i32 - 57;
    label(
        b.c,
        name,
        ((r.x() + 6, y + 4), width),
        (b.f, TEXT, b.theme.ink),
    );
    b.theme
        .icon(b.c, Icon::Down, (r.right() - 15, y), b.theme.ink);
    b.labels.choice(b.buttons.len(), field.name(), name);
    b.buttons.push((r, Action::Edit(Edit::Toggle(field))));
}

fn visible(count: usize, height: i32, cursor: usize) -> (usize, usize) {
    let room = ((height - 12) / 22).max(1) as usize;
    let shown = count.min(LIST_ROWS).min(room);
    let first = Captions::list_start(cursor, shown, count);
    (first, shown)
}

fn dropdown(b: &mut Bar, cc: &Captions, r: Rect, cursor: usize) {
    let Some(field) = cc.focused_field() else {
        return;
    };
    let count = field.count(cc.fonts.len());
    let height = zoom::size(b.c).map_or(480, |size| size.1);
    let (first, shown) = visible(count, height, cursor);
    let h = shown as i32 * 22 + 2;
    let y = r.bottom().min(height - h - 4).max(4);
    let w = r.width() as i32;
    let list = rect(r.x(), y, w, h);
    fill(b.c, list, b.theme.panel);
    look::frame(b.c, list, b.theme.edge);
    let margin = if shown < count {
        look::tokens::SCROLL_BAR
    } else {
        0
    };
    for i in first..first + shown {
        let top = y + 1 + (i - first) as i32 * 22;
        let row = rect(r.x() + 1, top, w - 2 - margin, 22);
        option(b, cc, row, (field, i, cursor));
    }
    let track = rect(r.right() - margin - 1, y + 1, margin, h - 2);
    b.scrollbar(track, first, shown, count);
}

type OptionRow = (Field, usize, usize);

fn option(b: &mut Bar, cc: &Captions, row: Rect, item: OptionRow) {
    let (field, i, cursor) = item;
    let theme = b.theme;
    if cursor == i {
        fill(b.c, row, theme.selection);
        b.theme = theme.selected();
    }
    let pick = Action::Edit(Edit::Pick(field, i));
    let name = cc.field_label(field, i).replace("    ", " ");
    b.labels.focused(b.buttons.len(), cursor == i);
    b.entry(row, &name, pick, i == cc.selected(field));
    swatch(b, row, field, i);
    b.theme = theme;
}

#[test]
fn list_scrolls_at_twenty_one_and_keeps_the_cursor_visible() {
    assert_eq!(visible(20, 480, 19), (0, 20));
    assert_eq!(visible(21, 480, 20), (1, 20));
    assert_eq!(visible(2500, 480, 2499), (2480, 20));
}

fn footer(b: &mut Bar, area: Rect, focus_row: Option<usize>) {
    let (l, r, y) = (area.x() + 16, area.right() - 16, area.bottom() - 48);
    let rule = rect(area.x() + 2, y - 15, area.width() as i32 - 4, 1);
    fill(b.c, rule, b.theme.edge);
    let buttons = [
        (l, 146, "Reset appearance", Edit::Reset),
        (r - 176, 84, "Apply", Edit::Apply),
        (r - 84, 84, "Cancel", Edit::Cancel),
    ];
    for (i, (x, width, name, action)) in buttons.into_iter().enumerate() {
        let button = rect(x, y, width, 32);
        if action == Edit::Apply {
            b.primary(button, name, Action::Edit(action));
        } else {
            b.button(button, name, Action::Edit(action), false);
        }
        let active = focus_row == Some(Field::ALL.len() + i);
        b.labels.focused(b.buttons.len() - 1, active);
        focus(b, button, active);
    }
}

#[test]
fn rows_and_preview_fit_small_and_large_windows() {
    for (w, h) in [(860, 480), (1100, 680), (400, 480), (1920, 1080)] {
        let ui = layout((w, h));
        assert!(ui.area.x() >= 0 && ui.area.y() >= 0);
        assert!(ui.area.right() <= w && ui.area.bottom() <= h);
        assert!(!ui.preview.has_intersection(ui.fields));
        let wide = fit(rect(0, 0, 1920, 810), ui.preview);
        let tall = fit(rect(0, 0, 480, 960), ui.preview);
        assert_eq!(wide.intersection(ui.preview), Some(wide));
        assert_eq!(tall.intersection(ui.preview), Some(tall));
    }
}
