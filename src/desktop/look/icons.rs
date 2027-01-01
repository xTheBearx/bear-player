//! Draw 16 px controls in current text ink and fill transport symbols.
use super::{Icon, Theme};
use crate::{desktop::zoom, fill};
use sdl2::{pixels::Color, rect::Rect, render::WindowCanvas};

mod stroke;

mod geometry;
use geometry::Point;
impl Theme {
    pub fn icon(self, c: &mut WindowCanvas, icon: Icon, at: Point, ink: Color) {
        use Icon::*;
        match icon {
            Play | Pause | Previous | Next | Stop => playback(c, icon, at, ink),
            _ => stroke::draw(c, icon, at, ink),
        }
    }
}

fn triangle(c: &mut WindowCanvas, (x, y): Point, size: i32, color: Color) {
    let dir = size.signum();
    let size = size.abs();
    let z = zoom::get();
    for row in zoom::at(y - size)..zoom::at(y + size + 1) {
        let away = ((row as f32 + 0.5) / z - 0.5 - y as f32).abs();
        let n = (size as f32 - away).max(0.) * 1.5;
        let n = (if z == 1. { n.floor() } else { n } * z) as i32;
        let width = n + zoom::thick(1) as i32;
        let left = if dir > 0 {
            zoom::at(x)
        } else {
            zoom::at(x + 1) - width
        };
        c.set_draw_color(color);
        let _ = c.fill_rect(Rect::new(left, row, width as u32, 1));
    }
}

fn playback(c: &mut WindowCanvas, icon: Icon, (x, y): Point, color: Color) {
    match icon {
        Icon::Play => triangle(c, (x - 5, y), 8, color),
        Icon::Pause => {
            fill(c, Rect::new(x - 6, y - 7, 4, 15), color);
            fill(c, Rect::new(x + 3, y - 7, 4, 15), color)
        }
        Icon::Previous => {
            fill(c, Rect::new(x - 6, y - 5, 2, 11), color);
            triangle(c, (x + 6, y), -6, color)
        }
        Icon::Next => {
            fill(c, Rect::new(x + 5, y - 5, 2, 11), color);
            triangle(c, (x - 6, y), 6, color)
        }
        Icon::Stop => fill(c, Rect::new(x - 5, y - 5, 11, 11), color),
        _ => (),
    }
}
