//! Compose the frame and publish the hit targets for the next input pass.

mod facts;
mod film;
mod header;
use facts::footer;
#[cfg(test)]
mod tests;
use super::menus;
#[path = "toolbar.rs"]
mod toolbar;
use super::*;
use look::tokens::{SPLITTER, TAB_ROW};
use toolbar::transport;

#[derive(Default)]
struct Targets {
    places: Vec<(Menu, i32)>,
    titles: Vec<(Rect, Menu)>,
    scroll: usize,
    track: (i32, i32, i32),
}

struct Frame {
    size: (i32, i32),
    top: i32,
    bottom: i32,
    vh: i32,
    side: i32,
    show: bool,
    compact: bool,
}

impl Frame {
    fn layout(ui: &Desktop, (w, h): (i32, i32)) -> Self {
        let hidden = ui.hidden || ui.full;
        let top = Self::top(ui, hidden);
        let bottom = if hidden { h } else { h - 112 };
        let show = !hidden && (!ui.collapsed || ui.facts);
        let compact = ui.layout == Layout::Compact && show;
        let side = if show && ui.layout == Layout::Split {
            ui.placement.panel(w) + SPLITTER
        } else {
            0
        };
        let vh = if compact {
            ((bottom - top) / 3).max(110)
        } else {
            bottom - top
        };

        Self {
            size: (w, h),
            top,
            bottom,
            vh,
            side,
            show,
            compact,
        }
    }

    fn top(ui: &Desktop, hidden: bool) -> i32 {
        if hidden {
            0
        } else if ui.lib.tabs(0).len() > 1 {
            56 + TAB_ROW
        } else {
            56
        }
    }

    fn draw_controls(&self, b: &mut Bar, p: &Player) -> Result<Targets, String> {
        let (w, h) = self.size;
        let (ui, full, bottom) = (&p.ui, p.ui.full, self.bottom);
        let mut t = Targets {
            scroll: ui.scroll,
            ..Targets::default()
        };
        if full {
            (t.scroll, t.track) = b.floating((w, h), p);
            b.changed_volume(w, p);
            if ui.menu.is_some() {
                self.floating_titles(b, p, &mut t.places, &mut t.titles)
            }
        } else {
            self.header(b, p, &mut t);
            tabs::draw(b, p, w);
            if let Some(film) = ui.film {
                start::draw(b, p, film);
            }
            if self.show {
                t.scroll = self.side_panel(b, p)
            }
            t.track = transport(b, p, w, bottom);
            footer(b, p, w, bottom);
        }
        let floor = if full { t.track.2 - 6 } else { bottom };
        self.preview(b, p, floor)?;
        Ok(t)
    }

    fn side_panel(&self, b: &mut Bar, p: &Player) -> usize {
        let (w, vh) = (self.size.0, self.vh);
        let (top, bottom) = (self.top, self.bottom);
        let compact = self.compact;
        let (theme, ui) = (b.theme, &p.ui);
        let mut scroll = ui.scroll;
        let (x, y, width) = if compact {
            (0, top + vh, w)
        } else {
            let side = ui.placement.panel(w);
            (w - side, top, side)
        };
        fill(b.c, rect(x, y, width, bottom - y), theme.panel);
        if compact {
            look::line(b.c, (x, y), (x + width, y), theme.edge)
        } else {
            look::line(b.c, (x, y), (x, bottom), theme.edge)
        }
        splitter(b, ui);
        if ui.facts {
            scroll = b.details((x, y), (width, bottom - y), p)
        } else {
            b.queue((x, y), width, bottom, p)
        }

        scroll
    }
}

fn splitter(b: &mut Bar, ui: &Desktop) {
    let theme = b.theme;
    if let Some(grip) = ui.placement.grip {
        let over = grip.contains_point(b.mouse) || ui.placement.moving;
        fill(b.c, grip, if over { theme.accent } else { theme.chrome });
        if !over {
            look::frame(b.c, grip, theme.edge);
        }
    }
}

fn update_indicators(p: &mut Player) -> bool {
    let menu_changed =
        p.ui.menu == Some(Menu::Disc) && p.ui.disc_picture.as_mut().is_some_and(|pic| pic.tick());
    p.ui.pills[0].aim(p.ui.layout as usize);
    p.ui.pills[1].aim(p.sound.fine as usize);
    p.ui.pills[2].aim(p.sound.dynamics);
    p.ui.pills[3].aim(p.ui.defaults.group);
    if let Some(d) = p.ui.preferences.draft.as_ref() {
        p.ui.pills[4].aim(preferences::Choice::Scheme.index(d));
    }
    for field in captions::Field::ALL {
        if !field.dropdown(p.ui.sub.fonts.len()) {
            p.ui.caption_pills[field as usize].aim(p.ui.sub.selected(field));
        }
    }

    menu_changed
}

fn palette(ui: &Desktop) -> Theme {
    if ui.full && ui.history.look != Look::Contrast {
        look::floating(ui.history.accent)
    } else {
        ui.history.look.theme(ui.history.accent)
    }
}

fn hide_controls(ui: &Desktop) -> bool {
    ui.hidden && !ui.menu.is_some_and(modal)
}

// SDL2's software renderer draws into the window surface. Keep its controls
// and hit targets intact between progress ticks. Accelerated swap chains
// cannot promise that the last back buffer is still available.
pub(in crate::desktop) fn picture_only(
    surface: &mut Surface,
    (c, f): (&mut WindowCanvas, &Font),
    p: &mut Player,
    events: &sdl2::EventPump,
) -> Result<bool, String> {
    let size = zoom::size(c)?;
    let frame = Frame::layout(&p.ui, size);
    let film = rect(0, frame.top, size.0 - frame.side, frame.vh);
    // The expanded Cinema queue sits on top of the video, unlike the
    // separate side and bottom panels in Split and Compact layouts.
    let overlay = frame.show && !frame.compact && frame.side == 0;
    if overlay || p.ui.film != Some(film) || c.info().name != "software" {
        return Ok(false);
    }
    // Clear letterboxing and the last caption, never the entire canvas.
    let area = zoom::area(film);
    c.set_draw_color(BG);
    c.fill_rect(area)?;
    frame.draw_film(surface, (c, f, palette(&p.ui)), p)?;
    card::flush(c)?;
    let updated = c
        .window()
        .surface(events)
        .and_then(|s| s.update_window_rects(&[area]));
    Ok(updated.is_ok())
}

pub(in crate::desktop) fn present(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    f: &Font,
    p: &mut Player,
) -> Result<(), String> {
    let (w, h) = zoom::size(c)?;
    if w < 100 || h < 100 {
        return Ok(());
    }
    c.set_draw_color(BG);
    c.clear();
    feedback::tick(p);
    let menu_changed = update_indicators(p);
    let ui = &p.ui;
    let full = ui.full;
    let theme = palette(ui);

    let frame = Frame::layout(ui, (w, h));
    p.ui.covers.clear();
    frame.draw_film(surface, (c, f, theme), p)?;
    if p.ui.gallery.active() {
        p.gallery_draw(c, f);
        c.present();
        return Ok(());
    }

    frame.draw_bar(surface, (c, f, theme), p, (full, menu_changed))
}

impl Frame {
    fn draw_bar(
        &self,
        surface: &mut Surface,
        (c, f, theme): (&mut WindowCanvas, &Font, Theme),
        p: &mut Player,
        flags: (bool, bool),
    ) -> Result<(), String> {
        // Popups also borrow the surface, so lend the cache to the bar for this pass.
        let fresh = ui_type::LabelCache::new(surface.creator);
        let mut text = std::mem::replace(&mut surface.text, fresh);
        let b = Bar {
            text: &mut text,
            c,
            f,
            labels: access::Labels::new(p.ui.labels.enabled),
            buttons: vec![],
            covers: vec![],
            head: None,
            offset: p.ui.offset,
            mouse: p.ui.mouse,
            theme,
        };
        let result = self.present_controls(b, p, surface, flags);
        surface.text = text;
        result
    }
}

fn present_guide(mut b: Bar, p: &mut Player, size: (i32, i32)) {
    guide::draw(&mut b, p, size);
    p.ui.titles.clear();
    p.ui.buttons = b.buttons;
    p.ui.labels = b.labels;
    p.ui.input_owner = p.ui.menu;
    p.ui.film = None;
    tooltip::draw(b.c, b.f, p, b.theme);
    b.c.present();
}

fn present_hidden(mut b: Bar, p: &mut Player, w: i32) {
    b.changed_volume(w, p);
    p.ui.labels.clear();
    p.ui.buttons.clear();
    p.ui.titles.clear();
    b.c.present();
}

impl Frame {
    fn present_controls(
        &self,
        mut b: Bar,
        p: &mut Player,
        surface: &mut Surface,
        (full, menu_changed): (bool, bool),
    ) -> Result<(), String> {
        if p.ui.menu == Some(Menu::Guide) {
            present_guide(b, p, self.size);
            return Ok(());
        }
        if hide_controls(&p.ui) {
            present_hidden(b, p, self.size.0);
            return Ok(());
        }
        let mut targets = if p.ui.menu == Some(Menu::Commands) && p.ui.commands.from_guide {
            guide::draw(&mut b, p, self.size);
            Targets::default()
        } else {
            self.draw_controls(&mut b, p)?
        };
        if let Some(menu) = p.ui.menu {
            let popup = targets.popup(&mut b, menu, self, full);
            popup.draw(&mut b, p, surface, menu_changed);
        }

        targets.publish(b, p);
        Ok(())
    }
}

impl Targets {
    fn popup(&mut self, b: &mut Bar, menu: Menu, frame: &Frame, full: bool) -> Popup {
        if modal(menu) {
            self.titles.clear();
            b.labels.clear();
            b.buttons.clear();
        }
        Popup {
            menu,
            sidebar: frame.show,
            size: frame.size,
            below: if full { 62 } else { 28 },
            places: std::mem::take(&mut self.places),
        }
    }

    fn publish(self, b: Bar, p: &mut Player) {
        let theme = b.theme;
        p.ui.scroll = self.scroll;
        p.ui.offset = b.offset;
        p.ui.track = self.track;
        (p.ui.buttons, p.ui.titles) = (b.buttons, self.titles);
        p.ui.covers = b.covers;
        p.ui.labels = b.labels;
        p.ui.input_owner = p.ui.menu;
        p.ui.refresh_focus();
        if let Some((r, _)) = p.ui.focused_control() {
            look::frame(b.c, r, theme.accent);
            let (x, y) = (r.x() + 1, r.y() + 1);
            let inside = rect(x, y, r.width() as i32 - 2, r.height() as i32 - 2);
            look::frame(b.c, inside, theme.accent);
        }
        tooltip::draw(b.c, b.f, p, theme);
        b.c.present();
    }
}

use super::labels::Row;
use crate::desktop::Menu as M;

struct Popup {
    menu: Menu,
    sidebar: bool,
    size: (i32, i32),
    below: i32,
    places: Vec<(Menu, i32)>,
}
impl Popup {
    fn draw(&self, b: &mut Bar, p: &mut Player, s: &mut Surface, fresh: bool) {
        let (w, h) = self.size;
        match self.menu {
            M::Commands => command_dialog::draw(b, p, self.size),
            M::Defaults | M::Hevc(mend::Prompt::Preview(_)) => {
                s.overlay(b, &p.ui, self.size);
            }
            M::Preferences(page) => {
                preferences_dialog::draw(b, p, self.size, page);
            }
            M::Style => style::draw(b, p, s, self.size),
            M::Sound => b.sound(self.size, p),
            M::Main if p.ui.full => {
                b.buttons.push((rect(0, 0, w, h), Action::Hide));
            }
            menu => {
                let items = menus::rows(menu, p, b, self.sidebar);
                if dialog_name(menu).is_some() {
                    dialog::show(b, p, items, self.size);
                } else {
                    self.show(b, p, items, (s, fresh));
                }
            }
        }
    }

    fn position(&self, b: &Bar, ui: &Desktop, items: &[Row]) -> (i32, i32, i32) {
        let menu = self.menu;
        let (w, h) = self.size;
        let (below, places) = (self.below, &self.places);
        let home = home(menu);
        let home = places.iter().find(|p| p.0 == home).map(|p| p.1);
        let tallness = flyout::height(items);
        if matches!(menu, M::Context(_)) {
            let (x, y) = ui.context;
            let width = 270.min(w - 8);
            return (x.clamp(0, w - width), y.min(h - tallness - 8).max(0), width);
        }
        if menu == M::Repeat {
            return repeat_position(b, w, tallness);
        }
        let own = queue::owns(menu, ui);
        let [left, top, wide] = queue::place(menu, b.head, (w, h), tallness);
        let (x, y) = match home {
            _ if own => (left, top),
            Some(x) => (x.min(w - 326), below),
            None if menu == M::Disc => (w - 332, 54),
            None => (w - 326, 90),
        };
        let wide = match menu {
            _ if own => wide,
            M::Files => 298,
            _ => 318,
        };
        (x, y, wide)
    }

    fn navigate(&self, b: &mut Bar, ui: &mut Desktop, items: &[Row]) -> Option<usize> {
        let nav = &mut ui.beside.nav;
        if nav.keyboard {
            b.mouse = (-1, -1);
        }
        nav.owner = Some(self.menu);
        nav.parent.update(items);

        nav.parent.index
    }

    fn show(
        &self,
        b: &mut Bar,
        p: &mut Player,
        items: Vec<Row>,
        (surface, menu_changed): (&mut Surface, bool),
    ) {
        let menu = self.menu;
        let (w, h) = self.size;
        let (x, y, wide) = self.position(b, &p.ui, &items);
        let cursor = self.navigate(b, &mut p.ui, &items);
        let (first, count) = page_range(&p.ui, &items, h - y - 14);
        let page = flyout::Page {
            items: &items,
            first,
            count,
            cursor,
        };
        let cancel = dismiss_action(menu);
        b.buttons.push((rect(0, 0, w, h), cancel));
        if menu == Menu::Disc {
            film::disc(b, &p.ui, surface, ((x, h), menu_changed))
        }
        let area = b.sheet((x, y, wide), page, p);
        let beside = flyout::child(b, p, area, self.size);
        p.ui.beside.areas = Some((area, beside));
        p.ui.long = count < items.len();
        p.ui.reveal = false;
        p.ui.page = first;
    }
}

fn repeat_position(b: &Bar, width: i32, height: i32) -> (i32, i32, i32) {
    let mut buttons = b.buttons.iter();
    let above = buttons.find(|b| matches!(b.1, Action::Menu(M::Repeat)));
    let pos = above.map(|(r, _)| (r.x(), r.y() - height));
    let (x, y) = pos.unwrap_or((8, 28));
    (x.min(width - 166).max(4), y.max(4), 158)
}

fn focused(ui: &Desktop, items: &[Row]) -> Option<usize> {
    let focus = ui.focus?;
    items
        .iter()
        .position(|v| matches!(v.1, Action::Slide(d) if d == focus))
}

fn page_range(ui: &Desktop, items: &[Row], room: i32) -> (usize, usize) {
    let keyboard = ui.beside.nav.parent.index;
    let target = if ui.reveal {
        focused(ui, items)
    } else {
        keyboard
    };
    flyout::visible(items, room, ui.page, target)
}
