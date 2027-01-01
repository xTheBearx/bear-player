//! Cache pixel coverage, leaving theme and pressed-state ink to draw time.
use super::geometry::{Paths, Point, paths};
use crate::desktop::{
    look::{Icon, tokens},
    zoom,
};
use sdl2::rect::Point as Pixel;
use sdl2::{pixels::Color, render::WindowCanvas};
use std::{cell::RefCell, collections::BTreeMap};

const LEVELS: usize = 20;
type Mask = [Vec<Pixel>; LEVELS];
type Position = (f32, f32);

#[derive(Default)]
struct Icons {
    scale: f32,
    masks: BTreeMap<usize, Mask>,
    points: Vec<Pixel>,
}

thread_local! {
    static ICONS: RefCell<Icons> = RefCell::new(Icons::default());
}

pub(super) fn draw(c: &mut WindowCanvas, icon: Icon, at: Point, ink: Color) {
    let z = zoom::get();
    let x = zoom::at(at.0 - 8);
    let y = zoom::at(at.1 - 8);
    ICONS.with_borrow_mut(|icons| {
        if z != icons.scale {
            icons.masks.clear();
            icons.scale = z;
        }
        let mask = icons
            .masks
            .entry(icon as usize)
            .or_insert_with(|| rasterize(paths(icon), z));
        let batch = &mut icons.points;
        for (i, pixels) in mask.iter().enumerate() {
            if pixels.is_empty() {
                continue;
            }
            let alpha = ((i + 1) * ink.a as usize / LEVELS) as u8;
            c.set_draw_color(Color::RGBA(ink.r, ink.g, ink.b, alpha));
            batch.clear();
            batch.extend(pixels.iter().map(|p| p.offset(x, y)));
            let _ = c.draw_points(batch.as_slice());
        }
    });
}

fn rasterize(paths: Paths, scale: f32) -> Mask {
    let mut mask = Mask::default();
    let size = (16. * scale).round() as i32;
    let coord = |i: i32| (i as f32 + 0.5) / scale - 8.5;
    for y in 0..size {
        for x in 0..size {
            let level = coverage(paths, (coord(x), coord(y)), scale);
            if level > 0 {
                mask[level - 1].push(Pixel::new(x, y));
            }
        }
    }
    mask
}

fn coverage(paths: Paths, pos: Position, scale: f32) -> usize {
    let radius = tokens::ICON_LINE / 2.;
    let distance = paths
        .iter()
        .flat_map(|path| path.windows(2))
        .map(|s| distance_squared(pos, s[0], s[1]))
        .fold(f32::INFINITY, f32::min)
        .sqrt();
    let weight = (0.5 + (radius - distance) * scale).clamp(0., 1.);
    (weight * LEVELS as f32).round() as usize
}

// Clamp the nearest point to the segment to get round ends and joins.
fn distance_squared(pos: Position, start: Point, end: Point) -> f32 {
    let dx = (end.0 - start.0) as f32;
    let dy = (end.1 - start.1) as f32;
    let x = pos.0 - start.0 as f32;
    let y = pos.1 - start.1 as f32;
    // Repeated points deliberately represent dots.
    let length_squared = (dx * dx + dy * dy).max(1.);
    let along = ((dx * x + dy * y) / length_squared).clamp(0., 1.);
    (x - along * dx).powi(2) + (y - along * dy).powi(2)
}

#[test]
fn round_caps_and_thickness_scale_without_changing_the_shape() {
    let paths = paths(Icon::Plus);
    assert_eq!(coverage(paths, (6., 0.), 1.), LEVELS);
    assert_eq!(coverage(paths, (7., 0.), 1.), 3);
    assert_eq!(coverage(paths, (7., 1.), 1.), 0);
    for z in [1.0_f32, 1.5, 2., 3.] {
        let column = (4.5 * z).floor() as i32;
        let weight: usize = rasterize(paths, z)
            .iter()
            .enumerate()
            .map(|(i, group)| {
                let n = group.iter().filter(|p| p.x == column).count();
                (i + 1) * n
            })
            .sum();
        let width = weight as f32 / LEVELS as f32 / z;
        assert!((width - tokens::ICON_LINE).abs() < 0.05);
    }
}
