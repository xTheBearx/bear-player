//! File detail rows, headings, scrolling and empty states.
use super::*;
type Row<'a> = (bool, &'a str, String);
type Point = (i32, i32);
const NAME: i32 = 110;

fn lines<'a>(f: &Font, d: &'a bear_player::Details, w: i32) -> Vec<Row<'a>> {
    let mut lines: Vec<(bool, &str, String)> = vec![];
    for s in &d.sections {
        if !lines.is_empty() {
            lines.push((false, "", String::new()))
        }
        lines.push((true, "", s.title.to_uppercase()));
        for (name, value) in &s.rows {
            let mut name = name.as_str();
            for part in wrap(f, value, TEXT, w - NAME - 30) {
                lines.push((false, name, part));
                name = ""
            }
        }
    }
    lines
}

fn page(h: i32, total: usize, want: usize) -> (usize, usize) {
    let rows = ((h - 10) / 18).max(1) as usize;
    let scroll = want.min(total.saturating_sub(rows));
    (scroll, rows)
}

impl Bar<'_> {
    fn missing_details(&mut self, (x, y): Point, w: i32, p: &Player) {
        let theme = self.theme;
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
    }

    fn detail_header(&mut self, (x, y): Point, w: i32, title: &str) {
        let theme = self.theme;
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
    }

    fn detail_row(&mut self, (x, y): Point, w: i32, (head, name, value): &Row<'_>) {
        let theme = self.theme;
        if *head {
            label(self.c, self.f, value, (x + 14, y), 11., theme.muted, w - 28);
            look::line(self.c, (x + 14, y + 5), (x + w - 15, y + 5), theme.edge);
            return;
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

    /// What the current file is, in the side panel.
    pub(in crate::desktop::view) fn details(
        &mut self,
        (x, y): Point,
        (w, h): Point,
        p: &Player,
    ) -> usize {
        let Some(d) = p.facts() else {
            self.missing_details((x, y), w, p);
            return 0;
        };
        self.button(rect(x + w - 82, y + 5, 70, 24), "Copy", Action::Copy, false);
        let lines = lines(self.f, &d, w);
        let title = d.get("File", "Name").unwrap_or("File details");
        self.detail_header((x, y), w, title);
        let (y, h) = (y + 34, h - 34);
        let (scroll, rows) = page(h, lines.len(), p.ui.scroll);
        for (i, row) in lines.iter().skip(scroll).take(rows).enumerate() {
            let y = y + 18 + i as i32 * 18;
            self.detail_row((x, y), w, row);
        }
        self.scrollbar(
            rect(x + w - 14, y + 2, SCROLL_BAR, h - 4),
            scroll,
            rows,
            lines.len(),
        );
        scroll
    }
}

#[test]
fn resizing_the_details_panel_clamps_scroll_to_the_last_full_page() {
    assert_eq!(page(100, 12, usize::MAX), (7, 5));
    assert_eq!(page(99, 12, 2), (2, 4));
    assert_eq!(page(9, 12, 100), (11, 1));
    assert_eq!(page(50, 0, 1), (0, 2));
}
