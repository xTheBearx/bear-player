//! Draw the viewport, thumbnails and interactive DVD menus.
use super::*;
use bear_player::dvd::MenuPicture;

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

type Painted = Result<(), String>;

impl Frame {
    pub(super) fn draw_film(
        &self,
        surface: &mut Surface,
        context: (&mut WindowCanvas, &Font, Theme),
        p: &mut Player,
    ) -> Result<(), String> {
        let (c, f, theme) = context;
        let (w, h) = self.size;
        let (top, side, vh) = (self.top, self.side, self.vh);
        let ui = &p.ui;
        let full = ui.full;
        let film = rect(0, top, w - side, vh);
        c.set_viewport(zoom::area(film));
        let bar = floating_bar(w, h);
        let lift = if full && !ui.hidden { h - bar.y() } else { 0 };
        transitions::prepare(surface, p);
        stage(surface, (c, f, theme), p, ((w - side, vh), lift))?;
        if std::mem::take(&mut surface.failed) {
            fallback(surface, p);
            stage(surface, (c, f, theme), p, ((w - side, vh), lift))?
        }
        c.set_viewport(None);
        p.ui.film = Some(film);
        let grip = || rect(film.right(), top, SPLITTER, vh);
        p.ui.placement.grip = (side > 0).then(grip);
        p.ui.covers.clear();

        Ok(())
    }

    pub(super) fn preview(&self, b: &mut Bar, p: &Player, y: i32) -> Painted {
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
                neighbours(b.c, sides, x, y)?;
            }
            let creator = b.c.texture_creator();
            let mut tex = creator
                .create_texture_streaming(PixelFormatEnum::RGB24, 224, 126)
                .map_err(|e| e.to_string())?;
            upload(&mut tex, &tile.data, 224 * 3)?;
            fill(b.c, rect(x - 3, y - 160, 230, 156), theme.panel);
            look::frame(b.c, rect(x - 4, y - 161, 232, 158), theme.edge);
            let place = rect(x, y - 157, 224, 126);
            b.c.copy(&tex, None, zoom::area(place))?;
            let at = (x + 92, y - 13);
            label(b.c, &clock(tile.time), (at, 144), (f, TEXT, theme.ink));
        }

        Ok(())
    }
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

struct Disc {
    rect: Rect,
    scale: f64,
}

impl Disc {
    fn fit((x, h): (i32, i32), pic: &MenuPicture) -> Self {
        let width = (x - 24) as f64 / pic.width as f64;
        let scale = width.min((h - 84) as f64 / pic.height as f64);
        let dx = (pic.width as f64 * scale) as i32;
        let dy = (pic.height as f64 * scale) as i32;
        let left = (x - dx) / 2;
        let top = 54 + (h - 54 - dy) / 2;
        Self {
            rect: rect(left, top, dx, dy),
            scale,
        }
    }

    fn button(&self, [x0, y0, x1, y1]: [usize; 4]) -> Rect {
        rect(
            self.rect.x() + (x0 as f64 * self.scale) as i32,
            self.rect.y() + (y0 as f64 * self.scale) as i32,
            ((x1 - x0) as f64 * self.scale) as i32,
            ((y1 - y0) as f64 * self.scale) as i32,
        )
    }

    fn buttons(&self, b: &mut Bar, pic: &MenuPicture) {
        for &(index, bounds) in &pic.buttons {
            let area = self.button(bounds);
            let hover = area.contains_point(b.mouse);
            let color = if hover { b.theme.accent } else { WHITE };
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
            b.buttons.push((area, Action::DiscButton(index)));
        }
    }
}

fn cache(
    surface: &mut Surface,
    pic: &MenuPicture,
    revision: u64,
    (selected, changed): (Option<usize>, bool),
) {
    let data = || pic.composite(selected);
    let stride = pic.width * 3;
    if surface.disc.as_ref().map(|p| p.0) != Some(revision) {
        surface.disc = None;
        if let Ok(mut tex) = surface.creator.create_texture_streaming(
            PixelFormatEnum::RGB24,
            pic.width as u32,
            pic.height as u32,
        ) && upload(&mut tex, &data(), stride).is_ok()
        {
            surface.disc = Some((revision, selected, tex));
        }
    } else if let Some((_, old, tex)) = &mut surface.disc
        && (changed || *old != selected)
    {
        if upload(tex, &data(), stride).is_ok() {
            *old = selected;
        } else {
            surface.disc = None;
        }
    }
}

pub(super) fn disc(
    b: &mut Bar,
    ui: &Desktop,
    surface: &mut Surface,
    ((x, h), changed): ((i32, i32), bool),
) {
    let valid = x >= 200 && h >= 240;
    let Some(pic) = ui.disc_picture.as_ref().filter(|_| valid) else {
        return;
    };
    let disc = Disc::fit((x, h), pic);
    fill(b.c, rect(0, 54, x, h - 54), BG);
    let selected = pic
        .buttons
        .iter()
        .find(|item| disc.button(item.1).contains_point(b.mouse))
        .map(|v| v.0);
    cache(surface, pic, ui.disc_revision, (selected, changed));
    if let Some((_, _, tex)) = &surface.disc
        && b.c.copy(tex, None, zoom::area(disc.rect)).is_ok()
    {
        disc.buttons(b, pic);
    }
}
