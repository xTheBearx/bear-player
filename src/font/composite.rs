//! Interpret TrueType component transforms with shared depth and work bounds.
use super::data::{Directory, long, short, signed};
use super::outlines::{Pen, Point, simple};

const PARTS: usize = 64;

pub(super) fn draw(font: &Directory, glyph: usize, pen: &mut Pen) -> Option<()> {
    let mut drawing = Drawing {
        font,
        parts: 0,
        pen,
    };
    drawing.outline(glyph, [1., 0., 0., 1., 0., 0.], 0)
}

struct Drawing<'a> {
    font: &'a Directory,
    pen: &'a mut Pen,
    parts: usize,
}

fn bounds(font: &Directory, glyph: usize) -> Option<(usize, usize)> {
    let loca = font.table(b"loca")?;
    let (from, to) = if short(font.table(b"head")?, 50)? == 0 {
        (2 * short(loca, 2 * glyph)?, 2 * short(loca, 2 * glyph + 2)?)
    } else {
        (long(loca, 4 * glyph)?, long(loca, 4 * glyph + 4)?)
    };
    Some((from, to))
}

fn transform(b: &[u8], flags: usize, index: &mut usize) -> Option<[f32; 6]> {
    let mut at = *index;
    let offset = if flags & 1 != 0 {
        at += 4;
        [signed(b, at - 4)?, signed(b, at - 2)?]
    } else {
        at += 2;
        [*b.get(at - 2)? as i8 as f32, *b.get(at - 1)? as i8 as f32]
    };
    // Otherwise the numbers of two points that shall meet.
    let [x, y] = if flags & 2 != 0 { offset } else { [0.; 2] };
    let mut fraction = || {
        at += 2;
        Some(signed(b, at - 2)? / 16384.)
    };
    let [p, q, r, s] = if flags & 8 != 0 {
        let v = fraction()?;
        [v, 0., 0., v]
    } else if flags & 0x40 != 0 {
        [fraction()?, 0., 0., fraction()?]
    } else if flags & 0x80 != 0 {
        [fraction()?, fraction()?, fraction()?, fraction()?]
    } else {
        [1., 0., 0., 1.]
    };
    *index = at;
    Some([p, q, r, s, x, y])
}

fn place(m: [f32; 6], [x, y]: Point) -> Point {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

fn combine(m: [f32; 6], [p, q, r, s, x, y]: [f32; 6]) -> [f32; 6] {
    let [e, f] = place(m, [x, y]);
    [
        m[0] * p + m[2] * q,
        m[1] * p + m[3] * q,
        m[0] * r + m[2] * s,
        m[1] * r + m[3] * s,
        e,
        f,
    ]
}

impl Drawing<'_> {
    /// Draws a TrueType glyph and those that it is made of.
    fn outline(&mut self, glyph: usize, m: [f32; 6], depth: usize) -> Option<()> {
        self.parts += 1;
        if self.parts > PARTS || depth > 8 {
            return None;
        }
        let (from, to) = bounds(self.font, glyph)?;
        if from == to {
            return Some(());
        }
        let font = self.font;
        let b = font.table(b"glyf")?.get(from..to)?;
        let contours = signed(b, 0)?;
        if contours >= 0. {
            return simple(b, contours as usize, |p| place(m, p), self.pen);
        }
        let mut at = 10;
        loop {
            let (flags, child) = (short(b, at)?, short(b, at + 2)?);
            at += 4;

            let inner = combine(m, transform(b, flags, &mut at)?);
            self.outline(child, inner, depth + 1)?;
            if flags & 0x20 == 0 {
                return Some(());
            }
        }
    }
}
