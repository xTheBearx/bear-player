//! Compose the frame and publish the hit targets for the next input pass.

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

fn fallback(surface: &mut Surface, p: &mut Player) {
    surface.uploaded = None;
    surface.program = None;
    #[cfg(any(windows, target_os = "linux"))]
    if p.retry_pixels() {
        return;
    }
    p.ui.card = bear_player::Card::Fixed;
    if let Some(m) = &mut p.media {
        m.keep_planes(p.ui.card)
    }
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
        let full = ui.full;
        let hidden = ui.hidden || full;
        let top = if hidden {
            0
        } else if ui.lib.tabs(0).len() > 1 {
            56 + TAB_ROW
        } else {
            56
        };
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

    fn draw_film(
        &self,
        surface: &mut Surface,
        c: &mut WindowCanvas,
        f: &Font,
        p: &mut Player,
        theme: Theme,
    ) -> Result<(), String> {
        let (w, h) = self.size;
        let (top, side, vh) = (self.top, self.side, self.vh);
        let ui = &p.ui;
        let full = ui.full;
        let film = rect(0, top, w - side, vh);
        c.set_viewport(zoom::area(film));
        let bar = floating_bar(w, h);
        let lift = if full && !ui.hidden { h - bar.y() } else { 0 };
        transitions::prepare(surface, p);
        stage(surface, c, f, p, (w - side, vh), lift, theme)?;
        if std::mem::take(&mut surface.failed) {
            fallback(surface, p);
            stage(surface, c, f, p, (w - side, vh), lift, theme)?
        }
        c.set_viewport(None);
        p.ui.film = Some(film);
        p.ui.placement.grip = (side > 0).then(|| rect(film.right(), top, SPLITTER, vh));
        p.ui.covers.clear();

        Ok(())
    }

    fn draw_controls(&self, b: &mut Bar, p: &Player) -> Result<Targets, String> {
        let (w, h) = self.size;
        let ui = &p.ui;
        let full = ui.full;
        let bottom = self.bottom;
        let (mut places, mut titles) = (vec![], vec![]);
        let mut scroll = ui.scroll;
        let track;
        if full {
            (scroll, track) = b.floating((w, h), p);
            b.changed_volume(w, p);
            if ui.menu.is_some() {
                self.floating_titles(b, p, &mut places, &mut titles)
            }
        } else {
            self.header(b, p, &mut places, &mut titles);
            tabs::draw(b, p, w);
            if self.show {
                scroll = self.side_panel(b, p)
            }
            track = transport(b, p, w, bottom);
            footer(b, p, w, bottom);
        }

        let floor = if full { track.2 - 6 } else { bottom };
        self.preview(b, p, floor)?;
        Ok(Targets {
            places,
            titles,
            scroll,
            track,
        })
    }

    fn floating_titles(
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
            label(b.c, b.f, name, (x + 9, 41), TEXT, ink, width);
            x = r.right();
            b.buttons.push((r, Action::Menu(menu)));
        }
    }

    fn header(
        &self,
        b: &mut Bar,
        p: &Player,
        places: &mut Vec<(Menu, i32)>,
        titles: &mut Vec<(Rect, Menu)>,
    ) {
        let (w, show) = (self.size.0, self.show);
        let (f, theme, ui) = (b.f, b.theme, &p.ui);
        fill(b.c, rect(0, 0, w, 56), theme.chrome);
        look::line(b.c, (0, 27), (w, 27), theme.edge);
        look::line(b.c, (0, 55), (w, 55), theme.edge);
        let mut x = 4;
        let open = ui.menu.map(home);
        for (menu, name) in TITLES {
            let name = p.menu_title(menu, name);
            let r = rect(x, 1, measure(f, name, TEXT) + 18, 26);
            places.push((menu, x));
            titles.push((r, menu));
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
            label(b.c, f, name, (x + 9, 18), TEXT, ink, r.width() as i32);
            x += r.width() as i32;
            b.buttons.push((r, Action::Menu(menu)))
        }
        if let Some(path) = p.list.get(p.idx) {
            let f = crate::ui_type::mono(f);
            let name = filename(path);
            let n = measure(f, &name, TEXT).min(w - x - 40);
            label(b.c, f, &name, (w - n - 12, 18), TEXT, theme.name, n + 4)
        }
        toolbar::views(b, ui, w, show);
        guide::inactive(b, ui, w);
    }

    fn side_panel(&self, b: &mut Bar, p: &Player) -> usize {
        let Self {
            size: (w, _),
            top,
            bottom,
            vh,
            compact,
            ..
        } = *self;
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
        if let Some(grip) = ui.placement.grip {
            let over = grip.contains_point(b.mouse) || ui.placement.moving;
            fill(b.c, grip, if over { theme.accent } else { theme.chrome });
            if !over {
                look::frame(b.c, grip, theme.edge);
            }
        }
        if ui.facts {
            scroll = b.details(x, y, width, bottom - y, p)
        } else {
            b.queue(x, y, width, bottom, p)
        }

        scroll
    }

    fn preview(&self, b: &mut Bar, p: &Player, floor: i32) -> Result<(), String> {
        let (w, h) = self.size;
        let (f, theme, ui) = (b.f, b.theme, &p.ui);
        // Pictures of other positions stand on the seek bar.
        if let Some(tile) = &ui.capture.tile
            && w >= 260
            && h >= 300
        {
            let mut x = (ui.mouse.0 - 112).clamp(8, w - 232);
            if let Some(sides) = &tile.sides
                && w >= 520
            {
                x = x.clamp(144, w - 368);
                neighbours(b.c, sides, x, floor)?;
            }
            let creator = b.c.texture_creator();
            let mut tex = creator
                .create_texture_streaming(PixelFormatEnum::RGB24, 224, 126)
                .map_err(|e| e.to_string())?;
            upload(&mut tex, &tile.data, 224 * 3)?;
            fill(b.c, rect(x - 3, floor - 160, 230, 156), theme.panel);
            look::frame(b.c, rect(x - 4, floor - 161, 232, 158), theme.edge);
            let place = rect(x, floor - 157, 224, 126);
            b.c.copy(&tex, None, zoom::area(place))?;
            let at = (x + 92, floor - 13);
            label(b.c, f, &clock(tile.time), at, TEXT, theme.ink, 144);
        }

        Ok(())
    }
}

fn summary(p: &Player) -> Vec<String> {
    let mut parts = vec![];
    if let Some(d) = p.loader.details() {
        let short = |s: &String| s.split(" (").next().unwrap_or_default().to_string();
        parts.extend(d.summary.iter().map(short))
    }
    if p.is_still() {
        return parts;
    }
    if p.media.as_ref().is_some_and(|m| m.audio_tracks() > 1) {
        parts.push(format!("Track {}", p.ui.audio_index + 1))
    }
    if p.delay.abs() > 0.01 {
        parts.push(format!("Captions {:+.1} s", p.delay))
    }
    if p.speed != 1. {
        parts.push(format!("{:.2}×", p.speed))
    }
    if p.diagnostics {
        parts.clear()
    }
    parts.push(VERSION.into());
    parts
}

fn footer(b: &mut Bar, p: &Player, w: i32, bottom: i32) {
    let (f, theme) = (b.f, b.theme);
    let status = still::instructions(p);
    let mut end = w - 8;
    for part in summary(p).iter().rev() {
        let n = measure(f, part, TEXT);
        if end - n < w / 2 {
            break;
        }
        let at = (end - n - 8, bottom + 100);
        label(b.c, f, part, at, TEXT, theme.muted, n + 4);
        end -= n + 17;
        look::line(b.c, (end, bottom + 88), (end, bottom + 104), theme.edge)
    }
    let color = if notable(p) { theme.warn } else { theme.muted };
    label(b.c, f, &status, (14, bottom + 100), TEXT, color, end - 22);
}

fn update_indicators(p: &mut Player) -> bool {
    let menu_changed = p.ui.menu == Some(super::Menu::Disc)
        && p.ui.disc_picture.as_mut().is_some_and(|pic| pic.tick());
    p.ui.pills[0].aim(p.ui.layout as usize);
    p.ui.pills[1].aim(p.sound.fine as usize);
    p.ui.pills[2].aim(p.sound.dynamics);
    p.ui.pills[3].aim(p.ui.defaults.group);
    if let Some(d) = p.ui.preferences.draft.as_ref() {
        p.ui.pills[4].aim(preferences::Choice::Scheme.index(d));
    }
    for field in captions::Field::ALL.into_iter().filter(|f| !f.dropdown()) {
        p.ui.pills[2 + field as usize].aim(p.ui.sub.selected(field));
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
    let menu_changed = update_indicators(p);
    let ui = &p.ui;
    let full = ui.full;
    let theme = palette(ui);

    let frame = Frame::layout(ui, (w, h));
    frame.draw_film(surface, c, f, p, theme)?;
    if p.ui.gallery.active() {
        p.gallery_draw(c, f);
        c.present();
        return Ok(());
    }
    let ui = &p.ui;
    let mut b = Bar {
        c,
        f,
        buttons: vec![],
        covers: vec![],
        head: None,
        offset: ui.offset,
        mouse: ui.mouse,
        theme,
    };
    if ui.menu == Some(Menu::Guide) {
        guide::draw(&mut b, p, (w, h));
        p.ui.titles.clear();
        p.ui.buttons = b.buttons;
        p.ui.film = None;
        tooltip::draw(b.c, f, p, theme);
        b.c.present();
        return Ok(());
    }
    if hide_controls(ui) {
        b.changed_volume(w, p);
        p.ui.buttons.clear();
        p.ui.titles.clear();
        c.present();
        return Ok(());
    }

    let targets = frame.draw_controls(&mut b, p)?;
    let Targets {
        places,
        mut titles,
        scroll,
        track,
    } = targets;
    if let Some(menu) = ui.menu {
        if modal(menu) {
            titles.clear();
            b.buttons.clear();
        }
        let popup = Popup {
            menu,
            sidebar: frame.show,
            size: (w, h),
            below: if full { 62 } else { 28 },
            places,
        };
        popup.draw(&mut b, p, surface, menu_changed);
    }
    p.ui.scroll = scroll;
    p.ui.offset = b.offset;
    p.ui.track = track;
    (p.ui.buttons, p.ui.titles) = (b.buttons, titles);
    p.ui.covers = b.covers;
    p.ui.input_owner = p.ui.menu;
    p.ui.refresh_focus();
    if let Some((r, _)) = p.ui.focused_control() {
        look::frame(b.c, r, theme.accent);
        let (x, y) = (r.x() + 1, r.y() + 1);
        let inside = rect(x, y, r.width() as i32 - 2, r.height() as i32 - 2);
        look::frame(b.c, inside, theme.accent);
    }
    tooltip::draw(b.c, f, p, theme);
    b.c.present();
    Ok(())
}

use super::Menu as M;
use super::menus::Row;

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
                    dialog::show(b, p, menu, items, self.size);
                } else {
                    self.show(b, p, items, s, fresh);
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

    fn show(
        &self,
        b: &mut Bar,
        p: &mut Player,
        items: Vec<Row>,
        surface: &mut Surface,
        menu_changed: bool,
    ) {
        let menu = self.menu;
        let (w, h) = self.size;
        let (x, y, wide) = self.position(b, &p.ui, &items);
        let nav = &mut p.ui.beside.nav;
        if nav.keyboard {
            b.mouse = (-1, -1);
        }
        nav.owner = Some(menu);
        nav.parent.update(&items);
        let cursor = nav.parent.index;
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
            disc(b, &p.ui, surface, (x, h), menu_changed)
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

fn disc(b: &mut Bar, ui: &Desktop, surface: &mut Surface, (x, h): (i32, i32), menu_changed: bool) {
    use Action::DiscButton;
    let accent = b.theme.accent;
    if x >= 200
        && h >= 240
        && let Some(pic) = &ui.disc_picture
    {
        let scale = ((x - 24) as f64 / pic.width as f64).min((h - 84) as f64 / pic.height as f64);
        let dx = (pic.width as f64 * scale) as i32;
        let dy = (pic.height as f64 * scale) as i32;
        let left = (x - dx) / 2;
        let top = 54 + (h - 54 - dy) / 2;
        fill(b.c, rect(0, 54, x, h - 54), BG);
        let area_for = |[x0, y0, x1, y1]: [usize; 4]| {
            rect(
                left + (x0 as f64 * scale) as i32,
                top + (y0 as f64 * scale) as i32,
                ((x1 - x0) as f64 * scale) as i32,
                ((y1 - y0) as f64 * scale) as i32,
            )
        };
        let selected = pic
            .buttons
            .iter()
            .find(|bttn| area_for(bttn.1).contains_point(b.mouse))
            .map(|v| v.0);
        if surface.disc.as_ref().map(|p| p.0) != Some(ui.disc_revision) {
            surface.disc = None;
            if let Ok(mut tex) = surface.creator.create_texture_streaming(
                PixelFormatEnum::RGB24,
                pic.width as u32,
                pic.height as u32,
            ) && upload(&mut tex, &pic.composite(selected), pic.width * 3).is_ok()
            {
                surface.disc = Some((ui.disc_revision, selected, tex));
            }
        } else if let Some((_, old, tex)) = &mut surface.disc
            && (menu_changed || *old != selected)
        {
            if upload(tex, &pic.composite(selected), pic.width * 3).is_ok() {
                *old = selected;
            } else {
                surface.disc = None;
            }
        }
        if let Some((_, _, tex)) = &surface.disc
            && b.c
                .copy(tex, None, zoom::area(rect(left, top, dx, dy)))
                .is_ok()
        {
            for &(index, bounds) in &pic.buttons {
                let area = area_for(bounds);
                let hover = area.contains_point(b.mouse);
                let color = if hover { accent } else { WHITE };
                look::frame(b.c, area, color);
                if hover {
                    let around = rect(
                        area.x() - 1,
                        area.y() - 1,
                        area.width() as i32 + 2,
                        area.height() as i32 + 2,
                    );
                    look::frame(b.c, around, color)
                }
                b.buttons.push((area, DiscButton(index)));
            }
        }
    }
}

#[test]
fn page_keeps_the_last_rows_visible_after_the_menu_shrinks() {
    let ui = Desktop {
        page: 200,
        ..Desktop::default()
    };
    let items = vec![("row".to_string(), Action::Hide, false); 3];
    let row = controls::tall(&items[0], false);
    assert_eq!(page_range(&ui, &items, row * 2), (1, 2));
    assert_eq!(page_range(&ui, &items, 0), (2, 1));
    assert_eq!(page_range(&ui, &[], 0), (0, 1));
}

#[test]
fn compact_panel_stays_below_the_film_unless_fullscreen() {
    let mut ui = Desktop {
        layout: Layout::Compact,
        ..Desktop::default()
    };
    let layout = Frame::layout(&ui, (900, 600));
    assert!(layout.compact);
    assert_eq!(
        (layout.top, layout.bottom, layout.vh, layout.side),
        (56, 488, 144, 0)
    );
    ui.full = true;
    let layout = Frame::layout(&ui, (900, 600));
    assert!(!layout.show);
    assert_eq!(
        (layout.top, layout.bottom, layout.vh, layout.side),
        (0, 600, 600, 0)
    );
}

fn neighbours(
    c: &mut WindowCanvas,
    sides: &[Vec<u8>; 2],
    x: i32,
    floor: i32,
) -> Result<(), String> {
    let creator = c.texture_creator();
    let mut tex = creator
        .create_texture_streaming(PixelFormatEnum::RGB24, 128, 72)
        .map_err(|e| e.to_string())?;
    for (data, left) in sides.iter().zip([x - 134, x + 230]) {
        upload(&mut tex, data, 128 * 3)?;
        let y = floor - 130;
        fill(c, rect(left - 2, y - 2, 132, 76), PANEL);
        c.copy(&tex, None, zoom::area(rect(left, y, 128, 72)))?;
    }
    Ok(())
}

#[test]
fn hidden_playback_controls_do_not_hide_preferences_or_confirmation() {
    let mut ui = Desktop {
        full: true,
        hidden: true,
        ..Desktop::default()
    };
    assert!(hide_controls(&ui));
    let settings = Menu::Preferences(preferences::Page::Main);
    for menu in [settings, Menu::Playlist, Menu::Decoder(17)] {
        ui.menu = Some(menu);
        assert!(!hide_controls(&ui));
    }
    ui.history.look = Look::Contrast;
    assert_eq!(palette(&ui).ink, Color::WHITE);
}
