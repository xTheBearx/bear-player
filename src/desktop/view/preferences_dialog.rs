//! Search and edit one draft. Apply keeps the window open.
use super::*;
use Action::Preference as Pref;
use preferences::{Change, Choice, Draft, Page};

type Point = (i32, i32);
type Item<'a> = (&'a str, Action, bool);
const WIDTH: i32 = 748;
const HEIGHT: i32 = 454;
const PAGES_WIDTH: i32 = 170;
const PAGE_ROW: i32 = 26;

pub(super) fn draw(b: &mut Bar, p: &mut Player, (w, h): Point, page: Page) {
    let close = Pref(Change::Close);
    if w < WIDTH || h < HEIGHT {
        small(b, (w, h), close);
        return;
    }
    if p.ui.preferences.draft.is_none() {
        p.begin_preferences();
    }
    let area = rect((w - WIDTH) / 2, (h - HEIGHT) / 2, WIDTH, HEIGHT);
    b.dialog(area, "Preferences", close);
    let pages = p.preference_pages();
    categories(b, p, area, &pages);
    let at = (area.x() + 196, area.y() + 64);
    if pages.is_empty() {
        let text = "No matching settings";
        label(b.c, text, (at, 440), (b.f, TEXT, b.theme.muted));
    } else {
        let rows = p.preference_rows(page);
        choices(b, p, at, &rows);
    }
    footer(b, p, area);
    if p.ui.preferences.saving {
        b.labels.clear();
        b.buttons.clear();
        b.buttons.push((rect(0, 0, w, h), Action::Keep));
    }
}

fn small(b: &mut Bar, (w, h): Point, close: Action) {
    let area = rect(4, (h - 84) / 2, w - 8, 84);
    b.dialog(area, "Preferences", close);
    let at = (area.x() + 12, area.y() + 64);
    label(
        b.c,
        "Enlarge the window to edit",
        (at, w - 32),
        (b.f, TEXT, b.theme.ink),
    );
}

fn categories(b: &mut Bar, p: &Player, area: Rect, pages: &[(Page, &str)]) {
    let (x, y) = (area.x() + 13, area.y() + 47);
    fill(b.c, rect(x + PAGES_WIDTH, y, 1, 344), b.theme.edge);
    search(b, p, (x, y));
    let Some(Menu::Preferences(current)) = p.ui.menu else {
        return;
    };
    for (i, (target, name)) in pages.iter().enumerate() {
        let slot = rect(x, y + 32 + PAGE_ROW * i as i32, PAGES_WIDTH, PAGE_ROW);
        let selected = *target == current.category();
        let ink = row_color(b, slot, selected);
        label(
            b.c,
            name,
            ((x + 9, slot.center().y + 4), PAGES_WIDTH - 18),
            (b.f, TEXT, ink),
        );
        b.labels.mark(b.buttons.len(), name, selected);
        b.buttons.push((slot, Pref(Change::Go(*target))));
    }
}

fn search(b: &mut Bar, p: &Player, (x, y): Point) {
    let prefs = &p.ui.preferences;
    let search = rect(x, y, 159, 26);
    if prefs.searching {
        look::focus(b.c, search, b.theme.accent);
    } else {
        look::frame(b.c, search, b.theme.edge);
    }
    b.theme
        .icon(b.c, Icon::Find, (x + 13, y + 13), b.theme.muted);
    let (hint, ink) = if prefs.query.is_empty() {
        ("Search settings", b.theme.muted)
    } else {
        (prefs.query.as_str(), b.theme.ink)
    };
    label(b.c, hint, ((x + 26, y + 17), 129), (b.f, TEXT, ink));
    b.labels.mark(b.buttons.len(), "Search settings", false);
    b.labels.focused(b.buttons.len(), prefs.searching);
    b.buttons.push((search, Pref(Change::Search)));
}

fn row_color(b: &mut Bar, r: Rect, selected: bool) -> Color {
    if selected {
        fill(b.c, r, b.theme.selection);
        return b.theme.on_selection;
    }
    if r.contains_point(b.mouse) {
        fill(b.c, r, b.theme.hover);
    }
    b.theme.ink
}

fn choices(b: &mut Bar, p: &Player, (x, y): (i32, i32), rows: &[menus::Row]) {
    let Some((title, rest)) = rows.split_first() else {
        return;
    };
    let prefs = &p.ui.preferences;
    let Some(d) = prefs.draft.as_ref() else {
        return;
    };
    label(b.c, &title.0, ((x, y), 526), (b.f, 15., b.theme.ink));
    let list = rows_at(b, p, (x, y), rest);
    if matches!(p.ui.menu, Some(Menu::Preferences(Page::Main))) {
        preview(b, (x, y + 142), d);
    }
    if let Some((r, c, cursor)) = list {
        popup(b, r, c, cursor);
    }
}

type Rows<'a> = &'a [menus::Row];
type OpenList = Option<(Rect, Choice, usize)>;

fn preference_row((x, y): Point, index: usize, total: usize) -> Rect {
    let split = total > 13;
    let (step, width) = if split { (24, 255) } else { (34, 534) };
    let left = x + (index / 13) as i32 * 268;
    let top = y + 12 + (index % 13) as i32 * step;
    rect(left, top, width, step.min(28))
}

fn rows_at(b: &mut Bar, p: &Player, at: Point, rest: Rows<'_>) -> OpenList {
    let prefs = &p.ui.preferences;
    let d = prefs.draft.as_ref()?;
    let mut list = None;
    for (i, (name, action, on)) in rest.iter().enumerate() {
        let r = preference_row(at, i, rest.len());
        let focus = i == prefs.focus && !prefs.searching;
        let group = matches!(action, Pref(Change::List(Choice::Scheme)));
        let offset = if group { Choice::Scheme.index(d) } else { 0 };
        b.labels.focused(b.buttons.len() + offset, focus);
        if let Pref(Change::List(choice)) = *action {
            let slot = field(b, r, (name, choice), (d, &p.ui.pills[4]));
            if let Some((open, cursor)) = prefs.listed
                && open == choice
            {
                list = Some((slot, choice, cursor));
            }
            if focus {
                look::focus(b.c, slot, b.theme.accent);
            }
        } else {
            control(b, r, (name, *action, *on), focus);
        }
    }
    list
}

fn control(b: &mut Bar, r: Rect, (name, a, on): Item<'_>, focus: bool) {
    use Change::*;
    match a {
        Action::Keep => {
            let at = (r.x(), r.center().y + 4);
            label(
                b.c,
                name,
                (at, r.width() as i32),
                (b.f, TEXT, b.theme.muted),
            );
        }
        Pref(Button(_) | Card | SkipMissing | Recent | Recovery) => {
            b.tick_row(r, (name, a, on));
        }
        Pref(Reset | Clear(_)) => {
            b.button(rect(r.x(), r.y(), 206, 28), name, a, false);
        }
        _ => b.entry(r, name, a, on),
    }
    if focus && !matches!(a, Action::Keep) {
        look::focus(b.c, r, b.theme.accent);
    }
}

fn field(
    b: &mut Bar,
    r: Rect,
    (name, choice): (&str, Choice),
    (d, pill): (&Draft, &dials::Pill),
) -> Rect {
    let y = r.center().y;
    if choice != Choice::Scheme && r.contains_point(b.mouse) {
        fill(b.c, r, b.theme.hover);
    }
    label(b.c, name, ((r.x(), y + 4), 122), (b.f, TEXT, b.theme.ink));
    let x = r.x() + 124;
    let labels = choice.labels();
    let picked = choice.index(d);
    if choice == Choice::Scheme {
        return scheme(b, (x, r.y()), pill);
    }
    let at = rect(x, r.y(), 268, 28);
    look::frame(b.c, at, b.theme.edge);
    let ink = b.theme.ink;
    let inset = swatch(b, at, choice, picked);
    b.labels.choice(b.buttons.len(), name, &labels[picked]);
    let name = &labels[picked];
    label(b.c, name, ((x + inset, y + 4), 208), (b.f, TEXT, ink));
    b.theme.icon(b.c, Icon::Down, (at.right() - 14, y), ink);
    b.buttons.push((r, Pref(Change::List(choice))));
    at
}

fn scheme(b: &mut Bar, (x, y): Point, pill: &dials::Pill) -> Rect {
    let options: Vec<_> = Look::ALL
        .into_iter()
        .enumerate()
        .map(|(i, look)| {
            let name = if look == Look::System {
                "System"
            } else {
                look.name()
            };
            (None, name, Pref(Change::Pick(Choice::Scheme, i)))
        })
        .collect();
    let width = b.switch((x, y, 28), &options, Some(101), pill);
    rect(x, y, width, 28)
}

fn swatch(b: &mut Bar, r: Rect, choice: Choice, i: usize) -> i32 {
    if choice != Choice::Accent {
        return 8;
    }
    let color = Look::Dark.theme(i.checked_sub(1)).accent;
    let patch = rect(r.x() + 8, r.center().y - 6, 12, 12);
    fill(b.c, patch, color);
    look::frame(b.c, patch, b.theme.outline);
    27
}

fn popup(b: &mut Bar, r: Rect, choice: Choice, cursor: usize) {
    let labels = choice.labels();
    let h = 2 + labels.len() as i32 * 22;
    let width = r.width() as i32;
    let area = rect(r.x(), r.bottom(), width, h);
    fill(b.c, area, b.theme.panel);
    look::frame(b.c, area, b.theme.edge);
    for (i, name) in labels.iter().enumerate() {
        let at = rect(r.x() + 1, area.y() + 1 + i as i32 * 22, width - 2, 22);
        let color = row_color(b, at, i == cursor);
        let pad = swatch(b, at, choice, i);
        label(
            b.c,
            name,
            ((at.x() + pad, at.y() + 15), 195),
            (b.f, TEXT, color),
        );
        b.labels.mark(b.buttons.len(), name, i == cursor);
        b.labels.focused(b.buttons.len(), i == cursor);
        b.buttons.push((at, Pref(Change::Pick(choice, i))));
    }
}

fn preview(b: &mut Bar, (x, y): (i32, i32), d: &Draft) {
    let theme = d.look.theme(d.accent);
    label(b.c, "Preview", ((x, y), 154), (b.f, TEXT, b.theme.muted));
    let r = rect(x, y + 10, 534, 116);
    fill(b.c, r, theme.window);
    look::frame(b.c, r, theme.edge);
    let size = 13. * d.size.unwrap_or(100) as f32 / 100.;
    label(
        b.c,
        "Bear Player",
        ((x + 12, y + 58), 500),
        (b.f, size, theme.ink),
    );
    fill(b.c, rect(x + 1, y + 78, 532, 47), theme.chrome);
    let middle = y + 102;
    for (i, icon) in [Icon::Previous, Icon::Play, Icon::Next]
        .into_iter()
        .enumerate()
    {
        theme.icon(b.c, icon, (x + 22 + 32 * i as i32, middle), theme.ink);
    }
    fill(b.c, rect(x + 120, middle - 1, 398, 3), theme.outline);
    fill(b.c, rect(x + 120, middle - 1, 154, 3), theme.accent);
    theme.thumb(b.c, x + 274, middle, 5);
}

fn footer(b: &mut Bar, p: &Player, area: Rect) {
    let (x, y) = (area.x() + 13, area.bottom() - 41);
    fill(b.c, rect(x, y - 10, WIDTH - 26, 1), b.theme.edge);
    let note = &p.ui.preferences.notice;
    let hint = if note.is_empty() {
        "Ctrl+F searches · Ctrl+Enter applies"
    } else {
        note
    };
    label(b.c, hint, ((x, y + 18), 450), (b.f, TEXT, b.theme.muted));
    let at = |i| rect(area.right() - 265 + 86 * i, y, 80, 28);
    b.primary(at(0), "OK", Pref(Change::Ok));
    b.button(at(1), "Cancel", Pref(Change::Close), false);
    apply_button(b, p, at(2));
}

fn apply_button(b: &mut Bar, p: &Player, r: Rect) {
    let prefs = &p.ui.preferences;
    let outcome = p.ui.feedback.result().filter(|_| !prefs.notice.is_empty());
    if let Some(ok) = outcome {
        let (text, color) = if ok {
            ("✓ Saved", b.theme.pass)
        } else {
            ("✕ Retry", b.theme.fail)
        };
        fill(b.c, r, color);
        label(
            b.c,
            text,
            ((r.x() + 12, r.y() + 18), 65),
            (b.f, TEXT, b.theme.on_state),
        );
        b.labels.mark(b.buttons.len(), text, false);
        b.buttons.push((r, Pref(Change::Apply)));
    } else {
        let name = if prefs.saving {
            "◐ Saving…"
        } else {
            "Apply"
        };
        b.button(r, name, Pref(Change::Apply), false);
    }
}
