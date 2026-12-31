//! Preview text captions on the current frame before committing their style.
use super::*;
use captions::{Captions, Edit, Field};
use dials::Pill;

const FONT_ROWS: usize = 7;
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
        label(b.c, b.f, hint, at, TEXT, b.theme.ink, size.0 - 24);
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
    label(b.c, b.f, "Preview", title, TEXT, b.theme.ink, 95);
    fill(b.c, preview, Color::RGB(43, 59, 70));
    movie(b.c, p, s, zoom::area(preview));
    cc.preview(b.c, b.f, preview);
    let font = controls(b, cc, fields);
    footer(b, area, cc.editor.focus);
    if let Some(cursor) = cc.editor.cursor {
        font_list(b, cc, font, cursor);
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

fn controls(b: &mut Bar, cc: &Captions, fields: Rect) -> Rect {
    let x = fields.x();
    let row = |i| rect(x + 96, fields.y() + i * STEP, 248, 32);
    for (i, field) in Field::ALL.into_iter().enumerate() {
        let r = row(i as i32);
        let pos = (x, r.center().y + 4);
        label(b.c, b.f, field.name(), pos, TEXT, b.theme.ink, 94);
        let index = cc.selected(field);
        if field == Field::Font {
            font_button(b, r, &cc.font_label(index));
        } else {
            options(b, field, r, index);
        }
        focus(b, r, cc.editor.focus == Some(i));
    }
    row(0)
}

fn focus(b: &mut Bar, r: Rect, active: bool) {
    if active {
        let mut outline = r;
        outline.set_x(r.x() - 1);
        outline.set_y(r.y() - 1);
        outline.set_width(r.width() + 2);
        outline.set_height(r.height() + 2);
        look::frame(b.c, outline, b.theme.accent);
    }
}

fn options(b: &mut Bar, field: Field, r: Rect, chosen: usize) {
    let mut pill = Pill::default();
    pill.aim(chosen);
    let names = field.labels();
    let opts = names.iter().enumerate().map(|(i, s)| {
        let pick = Action::Edit(Edit::Pick(field, i));
        (None, s.as_str(), pick)
    });
    let opts = opts.collect::<Vec<_>>();
    let width = (r.width() as i32 - 2) / opts.len() as i32;
    let at = (r.x(), r.y(), r.height() as i32);
    b.switch(at, &opts, Some(width), &pill);
    if field == Field::Color {
        swatches(b, r, width, chosen);
    }
}

fn swatches(b: &mut Bar, r: Rect, step: i32, chosen: usize) {
    let y = r.center().y;
    for (i, (_, color)) in captions::COLORS.iter().enumerate().skip(1) {
        let center = r.x() + 1 + step * i as i32 + step / 2;
        let swatch = rect(center - 12, y - 8, 24, 16);
        fill(b.c, swatch, *color);
        look::frame(b.c, swatch, b.theme.outline);
        if i == chosen {
            look::tick(b.c, center - 4, y, Color::BLACK);
        }
        if r.contains_point(b.mouse) && (b.mouse.0 - center).abs() <= step / 2 {
            let name = captions::COLORS[i].0;
            label(b.c, b.f, name, (r.x() - 49, y + 4), 11., b.theme.muted, 46);
        }
    }
}

fn font_button(b: &mut Bar, r: Rect, name: &str) {
    let color = if r.contains_point(b.mouse) {
        b.theme.hover
    } else {
        b.theme.window
    };
    fill(b.c, r, color);
    look::frame(b.c, r, b.theme.outline);
    let y = r.center().y;
    let width = r.width() as i32 - 38;
    label(
        b.c,
        b.f,
        name,
        (r.x() + 10, y + 4),
        TEXT,
        b.theme.ink,
        width,
    );
    let arrow = Icon::Down;
    b.theme.icon(b.c, arrow, r.right() - 15, y, b.theme.ink);
    b.buttons.push((r, Action::Edit(Edit::ToggleFont)));
}

fn font_list(b: &mut Bar, cc: &Captions, r: Rect, cursor: usize) {
    let count = cc.fonts.len() + 1;
    let shown = count.min(FONT_ROWS);
    let first = cursor.saturating_sub(shown / 2).min(count - shown);
    let x = r.x();
    let y = r.bottom();
    let w = r.width() as i32;
    let list = rect(x, y, w, shown as i32 * 25 + 2);
    fill(b.c, list, b.theme.panel);
    look::frame(b.c, list, b.theme.outline);
    let active = cc.selected(Field::Font);
    for i in first..first + shown {
        let row = rect(x + 1, y + 1 + (i - first) as i32 * 25, w - 2, 25);
        if cursor == i {
            fill(b.c, row, b.theme.selection);
        }
        let pick = Action::Edit(Edit::Pick(Field::Font, i));
        let name = cc.font_label(i).replace("    ", " ");
        b.entry(row, &name, pick, i == active);
    }
    let track = rect(r.right() - 6, y + 1, 5, shown as i32 * 25);
    b.scrollbar(track, first, shown, count);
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
        b.button(button, name, Action::Edit(action), action == Edit::Apply);
        focus(b, button, focus_row == Some(Field::ALL.len() + i));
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
