//! Draw the transport, volume indicators, menus and detail widgets.

use super::*;
use look::tokens::{MENU_ROW, SCROLL_BAR};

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
impl Bar<'_> {
    pub(super) fn sheet(
        &mut self,
        (x, y, width): (i32, i32, i32),
        page: flyout::Page<'_>,
        p: &Player,
    ) -> Rect {
        let theme = self.theme;
        let area = rect(x, y, width, page.height());
        fill(self.c, area, theme.panel);
        look::frame(self.c, area, theme.edge);
        self.buttons.push((area, Action::Keep));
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
            if page.cursor == Some(index) || shown {
                fill(self.c, r, theme.selection);
                self.theme = theme.selected();
            }
            self.sheet_row(r, row, p);
            self.theme = theme;
            y += h
        }
        let h = area.height() as i32 - 8;
        let right = area.right() - SCROLL_BAR - 1;
        let bar = rect(right, area.y() + 4, SCROLL_BAR, h);
        self.scrollbar(bar, page.first, page.count, page.items.len());
        area
    }

    fn sheet_row(&mut self, r: Rect, row: &menus::Row, p: &Player) {
        let (name, a, active) = row;
        let x = r.x();
        let width = r.width() as i32;
        match *a {
            Action::Keep => {
                self.labels.note(r, name);
                if r.height() != 24 {
                    let y = r.y() + 4;
                    let end = (r.right() - 1, y);
                    look::line(self.c, (x, y), end, self.theme.edge)
                }
                let pos = (x + 26, r.bottom() - 7);
                let ink = self.theme.muted;
                label(self.c, self.f, name, pos, 11., ink, width - 38)
            }
            Action::Field => self.field(r, name, p),
            Action::Slide(dial) => {
                let at = rect(x + 26, r.y(), width - 38, r.height() as i32);
                self.dial(at, name, 82, dial, p)
            }
            Action::Tab(Some(i)) => {
                let h = r.height() as i32;
                let left = rect(x, r.y(), width - 32, h);
                self.entry(left, name, *a, *active);
                let right = rect(left.right(), r.y(), 32, h);
                self.cross(right, Action::CloseTab(i))
            }
            _ => self.entry(r, name, *a, *active),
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
        label(
            self.c,
            self.f,
            s,
            (r.x() + inset, y),
            TEXT,
            fg,
            width - inset - 4,
        );
        self.labels.mark(self.buttons.len(), s, active);
        self.buttons.push((r, a))
    }
    /// A tab with a line under the chosen one. Returns its width.
    pub(super) fn tab(
        &mut self,
        x: i32,
        y: i32,
        icon: Icon,
        s: &str,
        a: Action,
        active: bool,
    ) -> i32 {
        let theme = self.theme;
        let r = rect(x, y, measure(self.f, s, TEXT) + 40, 27);
        if active || r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        if active {
            fill(
                self.c,
                rect(x, r.bottom() - 2, r.width() as i32, 2),
                theme.accent,
            )
        }
        let color = if active { theme.ink } else { theme.muted };
        theme.icon(self.c, icon, (x + 17, y + 13), color);
        label(
            self.c,
            self.f,
            s,
            (x + 31, y + 18),
            TEXT,
            color,
            r.width() as i32 - 31,
        );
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
    /// The seek bar with missing parts, chapters and loop marks. The track is
    /// given by its left end, its width and the top of the area to click.
    pub(super) fn position(&mut self, (left, width, top): (i32, i32, i32), p: &Player) {
        let theme = self.theme;
        let y = top + 15;
        let duration = p.media.as_ref().map_or(0., Playback::duration);
        let place = |t: f64| {
            let part = if duration > 0. { t / duration } else { 0. };
            left + (width as f64 * part.clamp(0., 1.)) as i32
        };
        let x = place(p.pos);
        p.ui.analysis
            .bars(self.c, rect(left, y, width, 1), theme.edge);
        fill(self.c, rect(left, y - 1, width, 3), theme.outline);
        if x > left {
            fill(self.c, rect(left, y - 1, x - left, 3), theme.accent)
        }
        if let Some(m) = p.media.as_ref().filter(|_| duration > 0.) {
            // Parts of the file that are not there.
            for &(a, z) in &m.missing {
                let (a, z) = (place(a), place(z).max(place(a) + 2));
                fill(self.c, rect(a, y - 4, z - a, 9), theme.chrome);
                for x in (a..z).step_by(4) {
                    fill(self.c, rect(x, y - 3, 2.min(z - x), 7), theme.warn)
                }
            }
            for (t, _) in &m.chapters {
                fill(self.c, rect(place(*t) - 1, y - 5, 2, 11), theme.muted)
            }
            for t in p.marks.into_iter().flatten() {
                fill(self.c, rect(place(t) - 1, y - 8, 3, 17), theme.ink)
            }
        }
        theme.thumb(self.c, x, y, 6);
        self.buttons
            .push((rect(left - 8, top, width + 16, 28), Action::Seek))
    }
    /// A line that is full at the loudest volume, with a mark at 100 %.
    /// Returns where the volume is on it.
    pub(super) fn loudness(&mut self, x: i32, y: i32, width: i32, thick: u32, p: &Player) -> i32 {
        let theme = self.theme;
        let top = y - thick as i32 / 2;
        let place = |v: f32| x + (width as f32 * v / LOUDEST).round() as i32;
        let (whole, end) = (place(1.), place(p.volume));
        let mut part = |from: i32, to: i32, color| {
            if to > from {
                fill(self.c, rect(from, top, to - from, thick as i32), color)
            }
        };
        part(x, x + width, theme.outline);
        part(x, end.min(whole), theme.accent);
        // More than is in the file.
        part(whole, end, theme.warn);
        fill(
            self.c,
            rect(whole, top - 3, 1, thick as i32 + 6),
            theme.muted,
        );
        end
    }
    /// The volume in the corner of a full screen, for a while after a change.
    pub(super) fn changed_volume(&mut self, w: i32, p: &Player) {
        let Some(r) = volume_plate(w, p) else { return };
        look::glass(self.c, r);
        let (theme, y) = (self.theme, r.center().y);
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        theme.icon(self.c, icon, (r.x() + 21, y), theme.ink);
        self.loudness(r.x() + 44, y, 140, 4, p);
        let text = if p.volume == 0. {
            "Muted".into()
        } else {
            format!("{:.0} %", p.volume * 100.)
        };
        let n = measure(self.f, &text, 14.);
        let x = r.right() - 16 - n;
        label(self.c, self.f, &text, (x, y + 5), 14., theme.ink, n + 4)
    }
    pub(super) fn volume(&mut self, x: i32, y: i32, width: i32, p: &Player) {
        let theme = self.theme;
        let icon = if p.volume == 0. || p.audio.silent() {
            Icon::Muted
        } else {
            Icon::Volume
        };
        self.flat(rect(x, y - 16, 32, 32), icon, Action::Key(K::M), false);
        let x = x + 38;
        let end = self.loudness(x, y, width, 3, p);
        theme.thumb(self.c, end, y, 5);
        self.buttons
            .push((rect(x - 4, y - 14, width + 8, 28), Action::Volume))
    }
    pub(super) fn captions(&mut self, r: Rect, p: &Player) {
        let active = p.cc && !p.cues.is_empty();
        let color = self.tool_color(r, active);
        let n = measure(self.f, "CC", TEXT);
        let x = r.center().x - n / 2;
        let at = (x, r.center().y + 4);
        label(self.c, self.f, "CC", at, TEXT, color, n + 2);
        self.buttons.push((r, Action::Key(K::C)))
    }
    pub(super) fn glass(&mut self, r: Rect) {
        look::glass(self.c, r);
        self.covers.push(r)
    }
    fn floating_title(&mut self, w: i32, p: &Player) {
        let (theme, ui) = (self.theme, &p.ui);
        let title = p
            .list
            .get(p.idx)
            .map_or("Bear Player".into(), |v| filename(v));
        let count = format!("{} of {}", p.idx + 1, p.list.len());
        let count = if p.list.len() > 1 { count.as_str() } else { "" };
        let more = measure(self.f, count, TEXT);
        let taken = if ui.over.is_some() { 336 } else { 0 };
        let taken = volume_plate(w, p).map_or(taken, |r| w - r.x());
        let room = w - 32 - 44 - 28 - more - taken;
        let face = crate::ui_type::mono(self.f);
        let n = measure(face, &title, 13.).min(room.max(40));
        let gap = if more > 0 { 14 } else { 0 };
        let r = rect(16, 16, 44 + n + gap + more + 16, 40);
        self.glass(r);
        let menu = Action::Menu(super::Menu::Main);
        self.flat(rect(18, 18, 38, 36), Icon::Menu, menu, false);
        label(self.c, face, &title, (62, 41), 13., theme.name, n + 2);
        let x = 62 + n + gap;
        label(self.c, self.f, count, (x, 41), TEXT, theme.muted, more + 4);
    }
    fn floating_buttons(&mut self, bar: Rect, p: &Player) {
        let ui = &p.ui;
        let y = bar.y() + 60;
        let middle = bar.center().x;
        let play = if p.playing { Icon::Pause } else { Icon::Play };
        for (dx, size, icon, key) in [
            (-64, 36, Icon::Previous, K::P),
            (-22, 44, play, K::Space),
            (28, 36, Icon::Next, K::N),
        ] {
            let r = rect(middle + dx, y - size / 2, size, size);
            self.flat(r, icon, Action::Key(key), false)
        }
        let x = bar.right() - 12;
        let queue = ui.over == Some(false);
        for (dx, icon, a, active) in [
            (117, Icon::Queue, Action::ToggleQueue, queue),
            (78, Icon::Details, Action::Details, ui.over == Some(true)),
            (39, Icon::Leave, Action::Key(K::F), false),
        ] {
            self.flat(rect(x - dx, y - 18, 36, 36), icon, a, active)
        }
    }
    fn floating_status(&mut self, bar: Rect, w: i32, p: &Player) {
        let theme = self.theme;
        // Playing or paused shows on the button already.
        let status = status(p);
        let ordinary = matches!(status.as_str(), "Playing" | "Paused");
        if !ordinary && p.ui.capture.tile.is_none() {
            let n = measure(self.f, &status, TEXT).min(w - 80);
            let r = rect((w - n) / 2 - 14, bar.y() - 40, n + 28, 30);
            look::glass(self.c, r);
            let color = if notable(p) { theme.warn } else { theme.ink };
            let (x, y) = (r.x() + 14, r.y() + 19);
            label(self.c, self.f, &status, (x, y), TEXT, color, n + 4)
        }
    }
    /// Title, panel and controls over a picture that fills the screen.
    /// Return the details scroll position and active timeline endpoints.
    pub(super) fn floating(
        &mut self,
        (width, height): (i32, i32),
        p: &Player,
    ) -> (usize, (i32, i32, i32)) {
        let ui = &p.ui;
        let bar = floating_bar(width, height);
        let mut scroll = ui.scroll;
        // The panel ends above the controls.
        if let Some(facts) = ui.over {
            let room = bar.y() - 32;
            let paths = p.list.iter();
            let rows = paths.filter(|v| ui.lib.accepts(v)).count() as i32;
            let rows = rows.clamp(3, 40);
            let height = if facts { 560 } else { queue::height(rows) };
            let r = rect(width - 336, 16, 320, height.min(room));
            self.glass(r);
            if facts {
                scroll = self.details(r.x(), r.y(), 320, r.height() as i32, p)
            } else {
                self.queue(r.x(), r.y(), 319, r.bottom() - 6, p)
            }
        }
        self.floating_title(width, p);
        self.glass(bar);
        let track = self.floating_track(p, bar);
        self.floating_buttons(bar, p);
        self.floating_status(bar, width, p);
        (scroll, track)
    }
    /// One line of a menu. Long gaps separate a value or key from the name.
    pub(super) fn entry(&mut self, r: Rect, s: &str, a: Action, active: bool) {
        let mut theme = self.theme;
        if r.contains_point(self.mouse) {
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

    fn entry_text(&mut self, r: Rect, s: &str, theme: Theme) {
        let width = r.width() as i32;
        let y = r.center().y + 4;
        let (name, more) = s.split_once("    ").unwrap_or((s, ""));
        let more = match more.trim() {
            "›" => "▸",
            other => other,
        };
        let n = measure(self.f, more, TEXT).min(width / 2);
        label(
            self.c,
            self.f,
            name.trim(),
            (r.x() + MENU_ROW, y),
            TEXT,
            theme.ink,
            width - 40 - n,
        );
        label(
            self.c,
            self.f,
            more,
            (r.right() - n - 12, y),
            TEXT,
            theme.muted,
            n + 4,
        );
    }
    /// What the current file is, in the side panel.
    pub(super) fn details(&mut self, x: i32, y: i32, w: i32, h: i32, p: &Player) -> usize {
        let theme = self.theme;
        let Some(d) = p.facts() else {
            let text = if p.loader.busy() {
                "Reading…"
            } else {
                "No file is open"
            };
            label(
                self.c,
                self.f,
                text,
                (x + 14, y + 22),
                TEXT,
                theme.muted,
                w - 28,
            );
            return 0;
        };
        self.button(rect(x + w - 82, y + 5, 70, 24), "Copy", Action::Copy, false);
        const NAME: i32 = 110;
        let mut lines: Vec<(bool, &str, String)> = vec![];
        for s in &d.sections {
            if !lines.is_empty() {
                lines.push((false, "", String::new()))
            }
            lines.push((true, "", s.title.to_uppercase()));
            for (name, value) in &s.rows {
                let mut name = name.as_str();
                for part in wrap(self.f, value, TEXT, w - NAME - 30) {
                    lines.push((false, name, part));
                    name = ""
                }
            }
        }
        let title = d.get("File", "Name").unwrap_or("File details");
        label(
            self.c,
            self.f,
            title,
            (x + 14, y + 21),
            TEXT,
            theme.name,
            w - 104,
        );
        look::line(self.c, (x, y + 34), (x + w, y + 34), theme.edge);
        let (y, h) = (y + 34, h - 34);
        let rows = ((h - 10) / 18).max(1) as usize;
        let scroll = p.ui.scroll.min(lines.len().saturating_sub(rows));
        for (i, (head, name, value)) in lines.iter().skip(scroll).take(rows).enumerate() {
            let y = y + 18 + i as i32 * 18;
            if *head {
                label(self.c, self.f, value, (x + 14, y), 11., theme.muted, w - 28);
                look::line(self.c, (x + 14, y + 5), (x + w - 15, y + 5), theme.edge);
                continue;
            }
            label(
                self.c,
                self.f,
                name,
                (x + 14, y),
                TEXT,
                theme.muted,
                NAME - 6,
            );
            label(
                self.c,
                self.f,
                value,
                (x + NAME + 14, y),
                TEXT,
                theme.ink,
                w - NAME - 20,
            )
        }
        self.scrollbar(
            rect(x + w - 14, y + 2, SCROLL_BAR, h - 4),
            scroll,
            rows,
            lines.len(),
        );
        scroll
    }
    pub(super) fn scrollbar(&mut self, r: Rect, first: usize, shown: usize, all: usize) {
        if let Some(thumb) = super::thumb_rect(r, first, shown, all) {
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
