//! Draw 16 px controls in current text ink and fill transport symbols.
use super::*;

impl Theme {
    pub fn icon(self, c: &mut WindowCanvas, icon: Icon, x: i32, y: i32, color: Color) {
        let block = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            fill(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        let outline = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
            frame(c, Rect::new(x + dx, y + dy, w, h), color)
        };
        match icon {
            Icon::Play
            | Icon::Pause
            | Icon::Previous
            | Icon::Next
            | Icon::Stop
            | Icon::Shuffle
            | Icon::Repeat => transport_icon(c, icon, (x, y), color),
            Icon::Volume | Icon::Muted => volume_icon(c, icon, (x, y), color),
            Icon::Full | Icon::Leave => corners(c, icon, (x, y), color),
            Icon::Split => {
                outline(c, -7, -5, 15, 11);
                block(c, 2, -5, 5, 11)
            }
            Icon::Cinema => outline(c, -7, -5, 15, 11),
            Icon::Compact => {
                outline(c, -7, -5, 15, 11);
                block(c, -7, 0, 15, 5)
            }
            Icon::Menu => {
                for dy in [-5, 0, 5] {
                    block(c, -8, dy - 1, 16, 2)
                }
            }
            Icon::Queue => {
                for dy in [-4, 0, 4] {
                    block(c, -7, dy - 1, 2, 2);
                    block(c, -3, dy - 1, 10, 2)
                }
            }
            Icon::Details => {
                outline(c, -6, -7, 13, 15);
                block(c, -1, -4, 2, 2);
                block(c, -1, 0, 2, 5)
            }
            Icon::Plus => {
                block(c, -6, -1, 12, 2);
                block(c, -1, -6, 2, 12)
            }
            Icon::More => {
                for dx in [-6, -1, 4] {
                    block(c, dx, -1, 3, 3)
                }
            }
            Icon::Find => find_icon(c, (x, y), color),
            Icon::Cross => {
                line(c, (x - 3, y - 3), (x + 3, y + 3), color);
                line(c, (x - 3, y + 3), (x + 3, y - 3), color)
            }
            Icon::Down => {
                for y in [y - 2, y - 1] {
                    line(c, (x - 3, y), (x, y + 3), color);
                    line(c, (x, y + 3), (x + 3, y), color)
                }
            }
        }
    }
}

fn find_icon(c: &mut WindowCanvas, (x, y): (i32, i32), color: Color) {
    let ring = [
        (-3, -6),
        (0, -6),
        (3, -3),
        (3, 0),
        (0, 3),
        (-3, 3),
        (-6, 0),
        (-6, -3),
    ];
    for (i, a) in ring.iter().enumerate() {
        let b = ring[(i + 1) % 8];
        line(c, (x + a.0, y + a.1), (x + b.0, y + b.1), color)
    }
    line(c, (x + 2, y + 2), (x + 6, y + 6), color);
    line(c, (x + 3, y + 2), (x + 7, y + 6), color)
}
fn volume_icon(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    fill(c, Rect::new(x - 7, y - 2, 3, 5), color);
    let z = zoom::get();
    let (left, right) = (zoom::at(x - 4), zoom::at(x + 1));
    for column in left..right {
        let part = (column - left) as f32 / z;
        let high = ((2. + part + 0.5) * z) as i32;
        let middle = zoom::at(y) + (z / 2.) as i32;
        let top = if z == 1. { y - high } else { middle - high };
        let height = 2 * high as u32 + (z == 1.) as u32;
        c.set_draw_color(color);
        let _ = c.fill_rect(Rect::new(column, top, 1, height));
    }
    if icon == Icon::Muted {
        line(c, (x + 3, y - 3), (x + 8, y + 3), color);
        line(c, (x + 3, y + 3), (x + 8, y - 3), color)
    } else {
        line(c, (x + 3, y - 2), (x + 3, y + 2), color);
        line(c, (x + 6, y - 4), (x + 6, y + 4), color)
    }
}
fn transport_icon(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    let triangle = |c: &mut WindowCanvas, x: i32, size: i32, dir: i32| {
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
    };
    let block = |c: &mut WindowCanvas, dx: i32, dy: i32, w: u32, h: u32| {
        fill(c, Rect::new(x + dx, y + dy, w, h), color)
    };
    match icon {
        Icon::Play => triangle(c, x - 5, 8, 1),
        Icon::Pause => {
            block(c, -6, -7, 4, 15);
            block(c, 3, -7, 4, 15)
        }
        Icon::Previous => {
            block(c, -6, -5, 2, 11);
            triangle(c, x + 6, 6, -1)
        }
        Icon::Next => {
            block(c, 5, -5, 2, 11);
            triangle(c, x - 6, 6, 1)
        }
        Icon::Stop => block(c, -5, -5, 11, 11),
        Icon::Shuffle => {
            for (a, b) in [(-4, 4), (4, -4)] {
                line(c, (x - 8, y + a), (x - 4, y + a), color);
                line(c, (x - 4, y + a), (x + 3, y + b), color);
                line(c, (x + 3, y + b), (x + 8, y + b), color);
                line(c, (x + 5, y + b - 3), (x + 8, y + b), color);
                line(c, (x + 5, y + b + 3), (x + 8, y + b), color)
            }
        }
        Icon::Repeat => {
            line(c, (x - 7, y - 4), (x + 7, y - 4), color);
            line(c, (x + 4, y - 7), (x + 7, y - 4), color);
            line(c, (x + 4, y - 1), (x + 7, y - 4), color);
            line(c, (x - 7, y + 4), (x + 7, y + 4), color);
            line(c, (x - 4, y + 7), (x - 7, y + 4), color);
            line(c, (x - 4, y + 1), (x - 7, y + 4), color)
        }

        _ => unreachable!("not a transport icon"),
    }
}

fn corners(c: &mut WindowCanvas, icon: Icon, (x, y): (i32, i32), color: Color) {
    if icon == Icon::Full {
        for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            line(c, (x + 7 * sx, y + 6 * sy), (x + 3 * sx, y + 6 * sy), color);
            line(c, (x + 7 * sx, y + 6 * sy), (x + 7 * sx, y + 2 * sy), color)
        }
    } else {
        for (sx, sy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            line(c, (x + 7 * sx, y + 3 * sy), (x + 3 * sx, y + 3 * sy), color);
            line(c, (x + 3 * sx, y + 7 * sy), (x + 3 * sx, y + 3 * sy), color)
        }
    }
}
