//! The start page shares the Recent permission and queue command paths.
use super::*;
type Recent<'a> = (&'a std::path::Path, f64);

fn count(keep: bool, total: usize, height: i32) -> usize {
    let room = ((height - 102) / 26).max(0) as usize;
    if keep { total.min(room).min(5) } else { 0 }
}

pub(super) fn draw(b: &mut Bar, p: &Player, film: Rect) {
    if p.media.is_some() || !p.list.is_empty() || p.loader.busy() {
        return;
    }
    let h = &p.ui.history;
    let n = count(h.keep, h.recent.len(), film.height() as i32);
    let width = (film.width() as i32 - 26).clamp(250, 520);
    let x = film.center().x - width / 2;
    let height = if n == 0 { 58 } else { n as i32 * 26 + 100 };
    let top = film.center().y - height / 2;
    let mut y = top;
    if n > 0 {
        let heading = "Recently played";
        let at = (x, top + 16);
        label(b.c, b.f, heading, at, 15., b.theme.ink, width);
        y += 27;
        for (i, (file, time)) in h.recent.iter().take(n).enumerate() {
            let area = rect(x, y, width, 26);
            recent(b, area, (file, *time), i);
            y += 26;
        }
        y += 12;
    }
    commands(b, (x, y), width);
}

fn commands(b: &mut Bar, (x, y): (i32, i32), width: i32) {
    let new = rect(x, y, 102, 28);
    b.button(new, "New queue", Action::Tab(None), false);
    let open = rect(x + 108, y, 107, 28);
    b.primary(open, "Open files…", Action::Dialog(Dialog::Open));
    let text = "Or drop files and folders here";
    label(b.c, b.f, text, (x, y + 49), TEXT, b.theme.muted, width);
}

fn recent(b: &mut Bar, area: Rect, (path, time): Recent<'_>, index: usize) {
    let theme = b.theme;
    let over = area.contains_point(b.mouse);
    fill(b.c, area, if over { theme.hover } else { theme.panel });
    let y = area.center().y + 4;
    let name = filename(path);
    let width = area.width() as i32 - 100;
    let face = crate::ui_type::mono(b.f);
    label(
        b.c,
        face,
        &name,
        (area.x() + 10, y),
        TEXT,
        theme.name,
        width,
    );
    let ink = if over { theme.ink } else { theme.muted };
    let pos = (area.right() - 80, y);
    label(b.c, b.f, &clock(time), pos, TEXT, ink, 72);
    b.buttons.push((area, Action::Recent(index)));
}

#[test]
fn recent_files_are_opt_in_and_never_cover_the_start_actions() {
    assert_eq!(count(false, 30, 1200), 0);
    assert_eq!(count(true, 30, 1200), 5);
    assert_eq!(count(true, 30, 110), 0);
    assert_eq!(count(true, 2, 320), 2);
}
