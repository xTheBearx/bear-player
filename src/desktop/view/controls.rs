//! Draw the transport, volume indicators, menus and detail widgets.

use super::*;
use look::tokens::{MENU_ROW, SCROLL_BAR};

mod details;
mod transport;
/// Height of a row in a menu.
pub(super) fn tall(row: &(String, Action, bool), first: bool) -> i32 {
    match row.1 {
        Action::Keep if row.0.is_empty() => 9,
        Action::Keep if first => 24,
        Action::Keep => 31,
        Action::Slide(_) => 28,
        _ => MENU_ROW,
    }
}

// A menu toggle gets a check only. An actual choice also keeps its row
// highlighted while the pointer moves through the other alternatives.
fn choice_row(a: Action) -> bool {
    use Action::*;
    matches!(
        a,
        Recent(_)
            | Choose(..)
            | Audio(_)
            | Chapter(_)
            | Device(_)
            | Channels(_)
            | Subtitle(_)
            | Second(_)
            | Page(_)
            | View(_)
            | Accent(_)
            | Size(_)
            | SelectLook(_)
            | Tab(Some(_))
            | Track(_)
            | Filter(_)
            | Repair(mend::Choice::Start(..))
    )
}

fn current_file(a: Action, p: &Player) -> bool {
    match a {
        Action::Recent(i) => {
            p.ui.history
                .recent
                .get(i)
                .is_some_and(|(path, _)| p.list.get(p.idx) == Some(path))
        }
        Action::Track(i) => p.ui.menu == Some(Menu::Disc) && p.idx == i,
        _ => false,
    }
}
impl Bar<'_> {
    pub(super) fn sheet(
        &mut self,
        (x, y, width): (i32, i32, i32),
        page: flyout::Page<'_>,
        p: &Player,
    ) -> Rect {
        let area = rect(x, y, width, page.height());
        self.sheet_body(area, page, p);
        area
    }

    pub(super) fn sheet_body(&mut self, area: Rect, page: flyout::Page<'_>, p: &Player) {
        let theme = self.theme;
        fill(self.c, area, theme.panel);
        look::frame(self.c, area, theme.edge);
        self.buttons.push((area, Action::Keep));
        self.sheet_rows((area.x(), area.y(), area.width() as i32), &page, p);
        let h = area.height() as i32 - 8;
        let right = area.right() - SCROLL_BAR - 1;
        let bar = rect(right, area.y() + 4, SCROLL_BAR, h);
        self.scrollbar(bar, page.first, page.count, page.items.len());
    }

    fn sheet_rows(&mut self, (x, y, width): (i32, i32, i32), page: &flyout::Page<'_>, p: &Player) {
        let theme = self.theme;
        let mut y = y + 4;
        let margin = if page.count < page.items.len() {
            SCROLL_BAR
        } else {
            0
        };
        for (i, row) in page.rows().iter().enumerate() {
            let index = i + page.first;
            let h = tall(row, index == 0);
            let r = rect(x + 1, y, width - 2 - margin, h);
            let open = p.ui.beside.open;
            let shown = matches!(row.1, Action::Beside(s) if open == Some(s));
            let active = row.2 || current_file(row.1, p);
            let marked = active && choice_row(row.1);
            if page.cursor == Some(index) || shown || marked {
                fill(self.c, r, theme.selection);
                self.theme = theme.selected();
            }
            self.sheet_row(r, (&row.0, row.1, active), p);
            self.theme = theme;
            y += h
        }
    }

    fn heading(&mut self, r: Rect, name: &str) {
        let x = r.x();
        let width = r.width() as i32;
        self.labels.note(r, name);
        if r.height() != 24 {
            let y = r.y() + 4;
            let end = (r.right() - 1, y);
            look::line(self.c, (x, y), end, self.theme.edge)
        }
        let pos = (x + 26, r.bottom() - 7);
        let ink = self.theme.muted;
        self.text
            .label(self.c, name, (pos, width - 38), (self.f, 11., ink))
    }

    fn sheet_row(&mut self, r: Rect, row: (&str, Action, bool), p: &Player) {
        let (name, a, active) = row;
        let x = r.x();
        let width = r.width() as i32;
        match a {
            Action::Keep => self.heading(r, name),
            Action::Field => self.field(r, name, p),
            Action::Slide(dial) => {
                let at = rect(x + 26, r.y(), width - 38, r.height() as i32);
                self.dial(at, (name, 82), dial, p)
            }
            Action::Tab(Some(i)) => {
                let h = r.height() as i32;
                let left = rect(x, r.y(), width - 32, h);
                self.entry(left, name, a, active);
                let right = rect(left.right(), r.y(), 32, h);
                self.cross(right, Action::CloseTab(i))
            }
            _ => self.entry(r, name, a, active),
        }
    }
    pub(super) fn primary(&mut self, r: Rect, s: &str, a: Action) {
        let t = self.theme;
        if !matches!(a, Action::Keep) {
            self.theme.outline = t.accent;
        }
        self.button(r, s, a, false);
        self.theme = t;
    }

    pub(super) fn button(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let theme = self.theme;
        let enabled = !matches!(a, Action::Keep);
        let hover = enabled && r.contains_point(self.mouse);
        theme.button(self.c, r, active, hover);
        let fg = match (enabled, active) {
            (false, _) => theme.faint,
            (_, true) => theme.on_chip,
            _ => theme.ink,
        };
        let width = r.width() as i32;
        let n = measure(self.f, s, TEXT);
        let inset = if width > 160 && n < width - 24 {
            10
        } else {
            ((width - n) / 2).max(5)
        };
        let y = r.center().y + 4;
        self.text.label(
            self.c,
            s,
            ((r.x() + inset, y), width - inset - 4),
            (self.f, TEXT, fg),
        );
        self.labels.mark(self.buttons.len(), s, active);
        self.buttons.push((r, a))
    }
    /// A tab with a line under the chosen one. Returns its width.
    pub(super) fn tab(
        &mut self,
        (x, y): (i32, i32),
        (icon, s): (Icon, &str),
        a: Action,
        active: bool,
    ) -> i32 {
        let theme = self.theme;
        let r = rect(x, y, measure(self.f, s, TEXT) + 40, 27);
        if active || r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        if active {
            let line = rect(x, r.bottom() - 2, r.width() as i32, 2);
            fill(self.c, line, theme.accent)
        }
        let color = if active { theme.ink } else { theme.muted };
        theme.icon(self.c, icon, (x + 17, y + 13), color);
        let room = r.width() as i32 - 31;
        self.text
            .label(self.c, s, ((x + 31, y + 18), room), (self.f, TEXT, color));
        self.labels.mark(self.buttons.len(), s, active);
        self.buttons.push((r, a));
        r.width() as i32
    }
    fn tool_color(&mut self, r: Rect, active: bool) -> Color {
        let theme = self.theme;
        if r.contains_point(self.mouse) {
            let pressed = look::pressed(r);
            let surface = if pressed { theme.down } else { theme.hover };
            fill(self.c, r, surface);
            look::frame(self.c, r, theme.outline);
        } else if active {
            fill(self.c, r, theme.chip);
            return theme.on_chip;
        }
        theme.ink
    }

    /// A button without a frame until the mouse is over it.
    pub(super) fn flat(&mut self, r: Rect, icon: Icon, a: Action, active: bool) {
        let theme = self.theme;
        let color = self.tool_color(r, active);
        theme.icon(self.c, icon, (r.center().x, r.center().y), color);
        self.buttons.push((r, a))
    }
    pub(super) fn captions(&mut self, r: Rect, p: &Player) {
        let active = p.cc && !p.cues.is_empty();
        let color = self.tool_color(r, active);
        let n = measure(self.f, "CC", TEXT);
        let x = r.center().x - n / 2;
        let at = (x, r.center().y + 4);
        self.text
            .label(self.c, "CC", (at, n + 2), (self.f, TEXT, color));
        self.buttons.push((r, Action::Key(K::C)))
    }
    pub(super) fn glass(&mut self, r: Rect) {
        look::glass(self.c, r);
        self.covers.push(r)
    }
    /// One line of a menu. Long gaps separate a value or key from the name.
    pub(super) fn entry(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let mut theme = self.theme;
        if r.contains_point(self.mouse) || active && matches!(a, Action::Edit(_)) {
            fill(self.c, r, theme.selection);
            theme = theme.selected();
        }
        if active {
            look::tick(self.c, r.x() + 9, r.center().y, theme.accent)
        }
        self.entry_text(r, s, theme);
        self.labels.mark(self.buttons.len(), s, active);
        self.buttons.push((r, a))
    }

    pub(super) fn entry_text(&mut self, r: Rect, s: &str, theme: Theme) {
        let width = r.width() as i32;
        let y = r.center().y + 4;
        let (name, more) = s.split_once("    ").unwrap_or((s, ""));
        let more = match more.trim() {
            "›" => "▸",
            other => other,
        };
        let n = measure(self.f, more, TEXT).min(width / 2);
        self.text.label(
            self.c,
            name.trim(),
            ((r.x() + MENU_ROW, y), width - 40 - n),
            (self.f, TEXT, theme.ink),
        );
        self.text.label(
            self.c,
            more,
            ((r.right() - n - 12, y), n + 4),
            (self.f, TEXT, theme.muted),
        );
    }
    pub(super) fn scrollbar(&mut self, r: Rect, first: usize, shown: usize, all: usize) {
        if let Some(thumb) = thumb_rect(r, first, shown, all) {
            self.buttons.push((r, Action::Scroll(first, shown, all)));
            look::round(
                self.c,
                thumb,
                look::tokens::CONTROL_RADIUS,
                self.theme.muted,
            );
        }
    }
}

/// Keep drawing and drag calculations identical even on a very short track.
pub(in crate::desktop) fn thumb_rect(
    r: Rect,
    first: usize,
    shown: usize,
    all: usize,
) -> Option<Rect> {
    if all <= shown {
        return None;
    }
    let h = r.height() as i32;
    let size = (f64::from(h) * shown as f64 / all as f64) as i32;
    let size = size.max(look::tokens::MIN_HANDLE).min(h);
    let fraction = first.min(all - shown) as f64 / (all - shown) as f64;
    let top = (f64::from(h - size) * fraction).round() as i32;
    Some(rect(r.x(), r.y() + top, r.width() as i32, size))
}

#[test]
fn command_rows_and_scrolling_obey_the_same_geometry_at_both_ends() {
    let row = ("command".to_string(), Action::Hide, false);
    assert_eq!(tall(&row, true), 24);
    assert_eq!(tall(&row, false), 24);
    let area = rect(22, 12, SCROLL_BAR, 200);
    assert!(thumb_rect(area, 0, 3, 3).is_none());
    for first in [0, 5000, 9997, usize::MAX] {
        let thumb = thumb_rect(area, first, 3, 10000).unwrap();
        assert_eq!(thumb.width(), 12);
        assert_eq!(thumb.height(), 24);
        assert!(area.contains_rect(thumb));
        if first >= 9997 {
            assert_eq!(thumb.bottom(), area.bottom());
        }
    }
}
