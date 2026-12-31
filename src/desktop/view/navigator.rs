//! Overview of the visible region during still-image magnification.
use super::*;

pub(super) struct Texture<'a> {
    generation: u64,
    area: Rect,
    destination: Rect,
    texture: sdl2::render::Texture<'a>,
}

type View = (Rect, (i32, i32));
type Canvas = WindowCanvas;
type Draw = Result<(), String>;
fn detail(s: &mut Surface, c: &mut Canvas, p: &Player, view: View) -> Draw {
    let (area, window) = view;
    let Some((m, dst)) = p.ui.tiles.display(area, window) else {
        s.detail = None;
        return Ok(());
    };
    let generation = p.ui.generation;
    let key = |d: &Texture| (d.generation, d.area, d.destination);
    if s.detail.as_ref().map(key) != Some((generation, area, dst)) {
        let pic = p.ui.picture.detail(m);
        let (data, w, h, _) = pic.image(&m.output.frames[0], m.source.w, m.source.h);
        let rgb = PixelFormatEnum::RGB24;
        let mut texture = s
            .creator
            .create_texture_streaming(rgb, w as u32, h as u32)
            .map_err(|e| e.to_string())?;
        upload(&mut texture, data, w * 3)?;
        s.detail = Some(Texture {
            generation,
            area,
            destination: dst,
            texture,
        });
    }
    c.copy(&s.detail.as_ref().unwrap().texture, None, dst)
}

pub(super) fn draw(
    surface: &mut Surface,
    c: &mut WindowCanvas,
    p: &Player,
    view: (Rect, (i32, i32)),
) -> Result<(), String> {
    detail(surface, c, p, view)?;
    let (area, (w, h)) = view;
    if !p.is_photo()
        || w < 240
        || h < 180
        || (area.width() <= w as u32 && area.height() <= h as u32)
    {
        return Ok(());
    }
    let Some((_, _, _, texture)) = &surface.cached else {
        return Ok(());
    };
    let f = (130. / area.width() as f64).min(88. / area.height() as f64);
    let scale = |n: i32| (n as f64 * f).round() as i32;
    let (a, b) = (scale(area.width() as i32), scale(area.height() as i32));
    let mini = rect(w - a - 14, h - b - 14, a, b);
    c.set_draw_color(PANEL);
    c.fill_rect(rect(mini.x() - 2, mini.y() - 2, a + 4, b + 4))?;
    let q = texture.query();
    let place = p.ui.picture.place(q.width as usize, q.height as usize);
    place.draw(c, texture, mini)?;
    outline(c, mini, view, f)
}

fn outline(c: &mut Canvas, mini: Rect, view: View, f: f64) -> Draw {
    let (area, (w, h)) = view;
    let window = rect(0, 0, w, h);
    let scale = |n: i32| (n as f64 * f).round() as i32;
    if let Some(visible) = area.intersection(window) {
        let x = mini.x() + scale(visible.x() - area.x());
        let y = mini.y() + scale(visible.y() - area.y());
        c.set_draw_color(GOLD);
        c.draw_rect(rect(
            x,
            y,
            scale(visible.width() as i32),
            scale(visible.height() as i32),
        ))?;
    }
    Ok(())
}
