// The queue: its title row with what can be done to it, and its files.
use super::*;

/// Height of the title row and of a file.
const HEAD: i32 = 36;
const ROW: i32 = 26;
/// What the floating queue needs for this many files.
pub(super) fn height(rows: i32) -> i32 {
    HEAD + 8 + ROW * rows
}
pub(super) fn files(n: usize) -> String {
    match n {
        1 => "1 file".into(),
        _ => format!("{n} files"),
    }
}
/// Menus that belong to the queue and open at its title row.
pub(super) fn owns(menu: Menu, ui: &Desktop) -> bool {
    matches!(
        menu,
        Menu::Tabs
            | Menu::AddTo
            | Menu::Library
            | Menu::Search
            | Menu::Name
            | Menu::Bookmark
            | Menu::Saved
            | Menu::Marks
    ) || menu == Menu::Network && ui.append
}
/// Left end, top and width of such a menu of a given height.
pub(super) fn place(menu: Menu, head: Option<Rect>, (w, h): (i32, i32), tall: i32) -> [i32; 3] {
    let wide = match menu {
        Menu::Tabs => 260,
        Menu::AddTo | Menu::Library => 270,
        _ => 318,
    };
    let last = w - wide - 6;
    let (x, y) = match head {
        Some(r) if menu == Menu::Tabs => (r.x() + 6, r.bottom() - 3),
        Some(r) => (r.right() - 6 - wide, r.bottom() - 3),
        None => (last, 90),
    };
    // Rather over the title row than with a part out of sight.
    [x.min(last), y.min(h - 14 - tall).max(54), wide]
}

fn queue_rows(y: i32, bottom: i32, searching: bool) -> (i32, usize) {
    // The search box must not hide the results.
    let y = if searching { y + 60 } else { y };
    let top = y + HEAD + 1;
    let rows = ((bottom - top) / ROW).max(0) as usize;
    (top, rows)
}

#[test]
fn search_reserves_space_before_calculating_visible_rows() {
    assert_eq!(queue_rows(10, 307, false), (47, 10));
    assert_eq!(queue_rows(10, 307, true), (107, 7));
    assert_eq!(queue_rows(10, 60, true), (107, 0));
}

impl Bar<'_> {
    /// A small cross that takes something away.
    pub(super) fn cross(&mut self, r: Rect, a: Action) {
        let theme = self.theme;
        let near = r.contains_point(self.mouse);
        if near {
            fill(self.c, r, theme.hover)
        }
        let color = if near { theme.ink } else { theme.muted };
        theme.icon(self.c, Icon::Cross, (r.center().x, r.center().y), color);
        self.buttons.push((r, a))
    }
    /// A tool of the title row, marked while its menu is open.
    fn tool(&mut self, (x, y): (i32, i32), icon: Icon, menu: Menu, on: bool) {
        let r = rect(x, y + 5, 28, 26);
        if !on {
            return self.flat(r, icon, Action::Menu(menu), false);
        }
        fill(self.c, r, self.theme.selection);
        let (at, ink) = (r.center(), self.theme.ink);
        self.theme.icon(self.c, icon, (at.x, at.y), ink);
        self.buttons.push((r, Action::Menu(menu)))
    }

    fn queue_title(&mut self, (x, y, tools): (i32, i32, i32), p: &Player, visible: usize) {
        let (ui, theme) = (&p.ui, self.theme);
        // The name leads to the other queues.
        let filtered = ui.lib.filter != 0 || !ui.lib.query.is_empty();
        let count = if filtered {
            format!("{} of {}", visible, files(p.list.len()))
        } else {
            files(p.list.len())
        };
        let more = measure(self.f, &count, TEXT);
        let name = ui.lib.title();
        let n = measure(self.f, name, TEXT).min(tools - x - more - 52);
        let r = rect(x + 6, y + 5, n + 34, 26);
        if ui.menu == Some(Menu::Tabs) {
            fill(self.c, r, theme.selection)
        } else if r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        let base = y + 22;
        let heading = ((x + 14, base), n + 2);
        self.text
            .label(self.c, name, heading, (self.f, TEXT, theme.ink));
        theme.icon(self.c, Icon::Down, (x + n + 26, y + 18), theme.ink);
        self.buttons.push((r, Action::Menu(Menu::Tabs)));
        let color = if filtered { theme.warn } else { theme.muted };
        let at = r.right() + 6;
        let counter = ((at, base), more + 4);
        self.text
            .label(self.c, &count, counter, (self.f, TEXT, color));
    }

    fn queue_tools(&mut self, (tools, y): (i32, i32), ui: &Desktop) {
        let open = |m| ui.menu == Some(m);
        self.tool((tools, y), Icon::Plus, Menu::AddTo, open(Menu::AddTo));
        let search = open(Menu::Search) || !ui.lib.query.is_empty();
        self.tool((tools + 28, y), Icon::Find, Menu::Search, search);
        self.tool(
            (tools + 56, y),
            Icon::More,
            Menu::Library,
            open(Menu::Library),
        );
    }

    fn empty_queue(&mut self, (x, top): (i32, i32), width: i32, empty: bool) {
        let text = if empty {
            "This queue is empty. Add files, or drop them here."
        } else {
            "No file here has that name or type."
        };
        for (i, line) in wrap(self.f, text, TEXT, width - 28).iter().enumerate() {
            let y = top + 23 + 18 * i as i32;
            self.text.label(
                self.c,
                line,
                ((x + 14, y), width - 20),
                (self.f, TEXT, self.theme.muted),
            )
        }
    }

    pub(super) fn queue(&mut self, (x, y): (i32, i32), width: i32, bottom: i32, p: &Player) {
        let (ui, theme) = (&p.ui, self.theme);
        self.head = Some(rect(x, y, width, HEAD));
        let visible = p.list.iter().enumerate();
        let visible: Vec<_> = visible.filter(|(_, p)| ui.lib.accepts(p)).collect();
        let tools = x + width - 6 - 3 * 28;

        self.queue_title((x, y, tools), p, visible.len());
        self.queue_tools((tools, y), ui);
        look::line(self.c, (x, y + HEAD), (x + width, y + HEAD), theme.edge);
        let (top, rows) = queue_rows(y, bottom, ui.menu == Some(Menu::Search));
        if visible.is_empty() {
            self.empty_queue((x, top), width, p.list.is_empty());
        }
        let long = visible.len() > rows;
        self.offset = ui.offset.min(visible.len().saturating_sub(rows));
        let current = visible.iter().skip(self.offset).take(rows);
        for (row, &(i, _)) in current.enumerate() {
            let r = rect(x + 1, top + ROW * row as i32, width - 1, ROW);
            self.file_row(r, i, long, p);
        }
        let bar = rect(x + width - 7, top + 2, 6, bottom - top - 4);
        self.scrollbar(bar, self.offset, rows, visible.len())
    }
    fn file_row(&mut self, r: Rect, i: usize, long: bool, p: &Player) {
        let path = &p.list[i];
        let theme = self.theme;
        let x = r.x() - 1;
        let selected = p.ui.rows.selected(i);
        if selected {
            fill(self.c, r, theme.selection)
        } else if r.contains_point(self.mouse) {
            fill(self.c, r, theme.hover)
        }
        self.indicate(r, i, p);
        let base = r.y() + 17;
        self.number(r, i, selected);
        let name = match library::episode(path) {
            Some((s, e)) => format!("S{s:02}E{e:02}  {}", filename(path)),
            None => filename(path),
        };
        let end = r.right() - if long { 38 } else { 30 };
        let room = end - x - 46;
        let face = crate::ui_type::mono(self.f);
        let ink = if selected {
            theme.on_selection
        } else {
            theme.name
        };
        self.text
            .label(self.c, &name, ((x + 42, base), room), (face, TEXT, ink));
        self.buttons.push((r, Action::Track(i)));
        self.cross(rect(end, r.y(), 28, ROW), Action::Drop(i))
    }

    fn number(&mut self, r: Rect, i: usize, selected: bool) {
        let x = r.x() - 1;
        let base = r.y() + 17;
        let hover = r.contains_point(self.mouse);
        let theme = self.theme;
        let number = (i + 1).to_string();
        self.text.label(
            self.c,
            &number,
            ((x + 12, base), 32),
            (
                self.f,
                11.,
                if selected {
                    theme.on_selection
                } else if hover {
                    theme.ink
                } else {
                    theme.muted
                },
            ),
        );
    }

    fn indicate(&mut self, r: Rect, i: usize, p: &Player) {
        let ui = &p.ui;
        let theme = self.theme;
        let width = r.width() as i32 + 1;
        if i == p.idx {
            fill(self.c, rect(r.x(), r.y() + 2, 3, ROW - 4), theme.accent);
        }
        if ui.rows.active && ui.rows.cursor == Some(i) {
            look::frame(self.c, r, theme.accent);
            look::frame(
                self.c,
                rect(r.x() + 1, r.y() + 1, width - 3, ROW - 2),
                theme.accent,
            );
        }
        if ui.hover == Some(i) {
            fill(self.c, rect(r.x(), r.y(), width - 1, 2), theme.accent)
        }
    }
}
