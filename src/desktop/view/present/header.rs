//! Window and fullscreen menu headings and their click targets.
use super::*;
impl Frame {
    pub(super) fn floating_titles(
        &self,
        b: &mut Bar,
        p: &Player,
        places: &mut Vec<(Menu, i32)>,
        titles: &mut Vec<(Rect, Menu)>,
    ) {
        let mut x = 58;
        let theme = b.theme;
        let open = p.ui.menu.map(home);
        titles.push((rect(18, 18, 38, 36), Menu::Main));
        for (menu, name) in TITLES {
            let name = p.menu_title(menu, name);
            let r = rect(x, 16, measure(b.f, name, TEXT) + 18, 40);
            if x + r.width() as i32 > self.size.0 {
                break;
            }
            places.push((menu, x));
            titles.push((r, menu));
            let on = open == Some(menu) || r.contains_point(p.ui.mouse);
            fill(b.c, r, if on { theme.selection } else { theme.chrome });
            let width = r.width() as i32;
            let ink = if on { theme.on_selection } else { theme.ink };
            b.text
                .label(b.c, name, ((x + 9, 41), width), (b.f, TEXT, ink));
            x = r.right();
            b.buttons.push((r, Action::Menu(menu)));
        }
    }

    pub(super) fn header(&self, b: &mut Bar, p: &Player, targets: &mut Targets) {
        let (w, show) = (self.size.0, self.show);
        let (f, theme, ui) = (b.f, b.theme, &p.ui);
        fill(b.c, rect(0, 0, w, 56), theme.chrome);
        look::line(b.c, (0, 27), (w, 27), theme.edge);
        look::line(b.c, (0, 55), (w, 55), theme.edge);
        let x = header_titles(b, p, targets);
        if let Some(path) = p.list.get(p.idx) {
            let f = crate::ui_type::mono(f);
            let name = filename(path);
            let n = measure(f, &name, TEXT).min(w - x - 40);
            b.text
                .label(b.c, &name, ((w - n - 12, 18), n + 4), (f, TEXT, theme.name))
        }
        toolbar::views(b, ui, w, show);
        guide::inactive(b, ui, w);
    }
}

fn header_titles(b: &mut Bar, p: &Player, targets: &mut Targets) -> i32 {
    let (f, theme, ui) = (b.f, b.theme, &p.ui);
    let mut x = 4;
    let open = ui.menu.map(home);
    for (menu, name) in TITLES {
        let name = p.menu_title(menu, name);
        let r = rect(x, 1, measure(f, name, TEXT) + 18, 26);
        targets.places.push((menu, x));
        targets.titles.push((r, menu));
        if open == Some(menu) {
            fill(b.c, r, theme.selection)
        } else if r.contains_point(ui.mouse) {
            fill(b.c, r, theme.hover)
        }
        let ink = if open == Some(menu) {
            theme.on_selection
        } else {
            theme.ink
        };
        b.text
            .label(b.c, name, ((x + 9, 18), r.width() as i32), (f, TEXT, ink));
        x += r.width() as i32;
        b.buttons.push((r, Action::Menu(menu)))
    }

    x
}
