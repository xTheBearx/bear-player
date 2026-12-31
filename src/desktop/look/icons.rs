//! Draw 16 px controls in current text ink and fill transport symbols.
use super::*;

mod stroke;

type Point = (i32, i32);
type Paths = &'static [&'static [Point]];

impl Theme {
    pub fn icon(self, c: &mut WindowCanvas, icon: Icon, at: Point, ink: Color) {
        use Icon::*;
        match icon {
            Play | Pause | Previous | Next | Stop => playback(c, icon, at, ink),
            _ => stroke::draw(c, icon, at, ink),
        }
    }
}

fn paths(icon: Icon) -> Paths {
    use Icon::*;
    match icon {
        Full | Leave => corners(icon),
        Shuffle | Repeat => mode(icon),
        Volume | Muted => speaker(icon),
        Split | Cinema | Compact | Details => layout(icon),
        Menu | Queue | More | Plus => controls(icon),
        Find => &[
            &[(-3, -6), (0, -6), (3, -3), (3, 0), (0, 3), (-3, 3)],
            &[(-3, 3), (-6, 0), (-6, -3), (-3, -6)],
            &[(2, 2), (6, 6)],
        ],
        Cross => &[&[(-4, -4), (4, 4)], &[(-4, 4), (4, -4)]],
        Down => &[&[(-4, -2), (0, 2), (4, -2)]],
        Play | Pause | Previous | Next | Stop => &[],
    }
}

fn layout(icon: Icon) -> Paths {
    const PANEL: &[Point] = &[(-7, -5), (6, -5), (6, 5), (-7, 5), (-7, -5)];
    match icon {
        Icon::Split => &[PANEL, &[(1, -5), (1, 5)]],
        Icon::Compact => &[PANEL, &[(-7, 0), (6, 0)]],
        Icon::Details => &[
            &[(-6, -7), (6, -7), (6, 6), (-6, 6), (-6, -7)],
            &[(0, -4), (0, -4)],
            &[(0, -1), (0, 3)],
        ],
        _ => &[PANEL],
    }
}

fn controls(icon: Icon) -> Paths {
    match icon {
        Icon::Menu => {
            const MID: &[Point] = &[(-7, 0), (6, 0)];
            &[&[(-7, -5), (6, -5)], MID, &[(-7, 5), (6, 5)]]
        }
        Icon::Queue => &[
            &[(-7, -4), (-6, -4)],
            &[(-3, -4), (6, -4)],
            &[(-7, 0), (-6, 0)],
            &[(-3, 0), (6, 0)],
            &[(-7, 4), (-6, 4)],
            &[(-3, 4), (6, 4)],
        ],
        Icon::Plus => &[&[(-6, 0), (6, 0)], &[(0, -6), (0, 6)]],
        _ => &[&[(-5, 0), (-5, 0)], &[(0, 0), (0, 0)], &[(5, 0), (5, 0)]],
    }
}

fn mode(icon: Icon) -> Paths {
    if icon == Icon::Shuffle {
        &[
            &[(-7, -4), (-4, -4), (3, 4), (6, 4)],
            &[(-7, 4), (-4, 4), (3, -4), (6, -4)],
            &[(4, 2), (6, 4), (4, 6)],
            &[(4, -2), (6, -4), (4, -6)],
        ]
    } else {
        &[
            &[(-7, -4), (6, -4)],
            &[(4, -6), (6, -4), (4, -2)],
            &[(6, 4), (-7, 4)],
            &[(-5, 6), (-7, 4), (-5, 2)],
        ]
    }
}

fn speaker(icon: Icon) -> Paths {
    const HORN: &[Point] = &[
        (-7, -2),
        (-4, -2),
        (0, -6),
        (0, 6),
        (-4, 2),
        (-7, 2),
        (-7, -2),
    ];
    if icon == Icon::Muted {
        &[HORN, &[(2, -2), (6, 2)], &[(2, 2), (6, -2)]]
    } else {
        &[HORN, &[(2, -2), (3, 0), (2, 2)], &[(5, -4), (6, 0), (5, 4)]]
    }
}

fn corners(icon: Icon) -> Paths {
    if icon == Icon::Full {
        &[
            &[(-7, -2), (-7, -6), (-3, -6)],
            &[(6, -2), (6, -6), (2, -6)],
            &[(-7, 2), (-7, 6), (-3, 6)],
            &[(6, 2), (6, 6), (2, 6)],
        ]
    } else {
        &[
            &[(-7, -2), (-3, -2), (-3, -6)],
            &[(6, -2), (2, -2), (2, -6)],
            &[(-7, 2), (-3, 2), (-3, 6)],
            &[(6, 2), (2, 2), (2, 6)],
        ]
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
