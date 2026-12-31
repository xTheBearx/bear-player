//! Draw one bounded page and publish only the controls visible over it.
use super::*;
use look::Theme;

struct Grid<'a> {
    canvas: &'a mut WindowCanvas,
    font: &'a Font,
    theme: Theme,
    mouse: (i32, i32),
    buttons: &'a mut Vec<(Rect, Action)>,
    labels: &'a mut access::Labels,
}

fn preview(c: &mut WindowCanvas, box_: Rect, data: &[u8]) {
    let creator = c.texture_creator();
    let format = PixelFormatEnum::RGB24;
    let texture = creator.create_texture_streaming(format, 160, 90);
    let Ok(mut texture) = texture else {
        return;
    };
    if upload(&mut texture, data, 480).is_err() {
        return;
    }
    let scale = (box_.width() / 16).min(box_.height() / 9).max(1);
    let dest = Rect::from_center(box_.center(), scale * 16, scale * 9);
    let _ = c.copy(&texture, None, zoom::area(dest));
}

impl Grid<'_> {
    fn button(&mut self, area: Rect, command: Command, selected: bool) {
        let t = self.theme;
        let (background, edge) = if selected {
            (t.selection, t.accent)
        } else if area.contains_point(self.mouse) {
            (t.hover, t.outline)
        } else {
            (t.button, t.edge)
        };
        fill(self.canvas, area, background);
        look::frame(self.canvas, area, edge);
        self.buttons.push((area, Action::Gallery(command)));
    }

    fn text(&mut self, text: &str, at: (i32, i32), width: i32) {
        let ink = self.theme.ink;
        label(self.canvas, text, (at, width), (self.font, 13., ink));
    }

    fn header(&mut self, browser: &Browser, w: i32) {
        let n = browser.files.len();
        let start = browser.first();
        let end = (start + PAGE).min(n);
        let title = if n == 0 {
            "Folder images".into()
        } else {
            format!("Folder images · {}–{end} of {n}", start + 1)
        };
        self.text(&title, (16, 30), w - 290);
        for (x, name, action, active) in [
            (w - 266, "Previous", Command::Previous, start > 0),
            (w - 180, "Next", Command::Next, end < n),
            (w - 94, "Close", Command::Close, true),
        ] {
            if active {
                self.labels.mark(self.buttons.len(), name, false);
                self.button(Rect::new(x, 10, 78, 28), action, false);
                self.text(name, (x + 10, 29), 60);
            }
        }
    }

    fn tile(&mut self, browser: &Browser, slot: usize, area: Rect) {
        let index = browser.first() + slot;
        let path = &browser.files[index];
        let chosen = browser.selected == index;
        let name = filename(path);
        self.labels.mark(self.buttons.len(), &name, chosen);
        self.labels.focused(self.buttons.len(), chosen);
        self.button(area, Command::Open(index), chosen);
        let normal = self.theme;
        if chosen {
            self.theme = normal.selected();
        }
        let x = area.x() + 8;
        let width = area.width().saturating_sub(16).max(1);
        let height = area.height().saturating_sub(36).max(1);
        let region = Rect::new(x, area.y() + 6, width, height);
        let center = (x, region.center().y);
        match &browser.tiles[slot] {
            Some(v) if v.is_empty() => {
                self.text("No preview", center, width as i32);
            }
            Some(v) => preview(self.canvas, region, v),
            None => self.text("Loading…", center, width as i32),
        }
        self.text(&name, (x, area.bottom() - 10), width as i32);
        self.theme = normal;
    }

    fn draw(&mut self, browser: &Browser, (w, h): (i32, i32)) {
        let area = Rect::new(0, 0, w as u32, h as u32);
        fill(self.canvas, area, self.theme.window);
        self.header(browser, w);
        if !browser.status.is_empty() {
            self.labels.note(area, &browser.status);
            self.text(&browser.status, (16, h / 2), w - 32);
            return;
        }
        let columns = COLUMNS as i32;
        let width = ((w - 24) / columns).max(10);
        let height = ((h - 78) / 3).max(10);
        let count = (browser.files.len() - browser.first()).min(PAGE);
        for slot in 0..count {
            let x = 16 + (slot as i32 % columns) * width;
            let y = 50 + (slot as i32 / columns) * height;
            let area = Rect::new(x, y, width as u32 - 8, height as u32 - 8);
            self.tile(browser, slot, area);
        }
        let hint = "Arrows to move · Enter to open · Esc to return";
        self.text(hint, (16, h - 12), w - 32);
    }
}

impl Player {
    pub(crate) fn gallery_draw(&mut self, c: &mut WindowCanvas, f: &Font) {
        let ui = &mut self.ui;
        let Some(browser) = &ui.gallery.browser else {
            return;
        };
        let Ok(size) = zoom::size(c) else {
            return;
        };
        ui.buttons.clear();
        ui.labels.clear();
        ui.input_owner = ui.menu;
        ui.titles.clear();
        let mut grid = Grid {
            canvas: c,
            font: f,
            theme: ui.history.look.theme(ui.history.accent),
            mouse: ui.mouse,
            buttons: &mut ui.buttons,
            labels: &mut ui.labels,
        };
        grid.draw(browser, size);
    }
}
