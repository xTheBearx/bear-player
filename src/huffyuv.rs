// HuffYUV and FFVHUFF. Differences from a prediction are coded without loss
// by Huffman codes, in words of 32 bits with the lowest byte first.
use crate::{
    Media,
    color::{Chroma, Signal},
    ffv1::{layout, pack},
    flac::Bits,
};
mod codes;
mod header;
use codes::Codes;
#[derive(Clone, Copy, PartialEq)]
enum Guess {
    Left,
    /// The sample above is taken away before the left one.
    Plane,
    Median,
}
/// How the samples of a picture are arranged.
#[derive(Clone, Copy, PartialEq)]
enum Order {
    /// Luma and chroma of 4:2:2 or 4:2:0 alternate.
    Mixed(bool),
    /// Blue, green and red of a pixel, bottom row first, with transparency.
    Pixels(bool),
    Planes,
}
pub(crate) struct Decoder {
    guess: Guess,
    decorrelate: bool,
    order: Order,
    /// Two fields are coded in turns.
    fields: bool,
    /// Every picture brings its codes.
    fresh: bool,
    depth: usize,
    shift: [usize; 2],
    /// Colour difference planes, or blue and red ones.
    chroma: bool,
    rgb: bool,
    alpha: bool,
    codes: Vec<Codes>,
    planes: Vec<Vec<u16>>,
}
/// Median of the left, the upper and the plane prediction.
fn median(row: &mut [u16], above: &[u16], (left, corner): (&mut i32, &mut i32), mask: i32) {
    for (v, &top) in row.iter_mut().zip(above) {
        let top = top as i32;
        let slope = (*left + top - *corner) & mask;
        let guess = (*left).min(top).max((*left).max(top).min(slope));
        *left = (guess + *v as i32) & mask;
        *corner = top;
        *v = *left as u16
    }
}
fn sum(row: &mut [u16], left: &mut i32, mask: i32) {
    for v in row {
        *left = (*left + *v as i32) & mask;
        *v = *left as u16
    }
}
impl Decoder {
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        m.room()?;
        let (w, h) = (m.w, m.h);
        let mut words: Vec<u8> = Vec::with_capacity(data.len() + 4);
        for v in data.as_chunks::<4>().0 {
            words.extend(v.iter().rev())
        }
        let mut start = 0;
        if self.fresh {
            start = self.tables(&words)?
        }
        let mut b = Bits::new(words.get(start..)?);
        let sizes = self.resize(w, h);
        // A picture that ends early keeps the rows it has.
        let done = match self.order {
            Order::Planes => self.planar(&mut b, &sizes),
            Order::Mixed(small) => self.mixed(&mut b, w, h, small),
            Order::Pixels(alpha) => self.pixels(&mut b, w, h, alpha),
        };
        if done.is_none() && !m.recovery {
            return None;
        }
        self.display(m)
    }
    fn display(&self, m: &mut Media) -> Option<()> {
        let chroma = layout(self.rgb && self.chroma, self.chroma, self.shift)?;
        let signal = if chroma == Chroma::Rgb {
            Signal {
                full: true,
                ..Default::default()
            }
        } else {
            m.signal
        };
        let used = if self.chroma { 3 } else { 1 };
        m.picture(
            &pack(&self.planes[..used], self.depth),
            self.depth,
            chroma,
            signal,
        )
    }
    fn resize(&mut self, w: usize, h: usize) -> Vec<[usize; 2]> {
        let small = [
            w.div_ceil(1 << self.shift[0]),
            h.div_ceil(1 << self.shift[1]),
        ];
        let count = 1 + 2 * self.chroma as usize + self.alpha as usize;
        let sizes: Vec<[usize; 2]> = (0..count)
            .map(|p| if p == 1 || p == 2 { small } else { [w, h] })
            .collect();
        self.planes.resize(count, vec![]);
        for (p, s) in self.planes.iter_mut().zip(&sizes) {
            p.resize(s[0] * s[1], 0)
        }
        sizes
    }
    fn planar(&mut self, b: &mut Bits, sizes: &[[usize; 2]]) -> Option<()> {
        let mask = (1 << self.depth) - 1;
        let step = 1 + self.fields as usize;
        for ((plane, &[w, h]), codes) in self.planes.iter_mut().zip(sizes).zip(&self.codes) {
            let (mut left, mut corner) = (0, 0);
            for y in 0..h {
                let (before, rest) = plane.split_at_mut(y * w);
                let row = &mut rest[..w];
                read_row(row, codes, b, self.depth)?;
                if y < step || self.guess != Guess::Median {
                    sum(row, &mut left, mask);
                }
                if y < step || self.guess == Guess::Left {
                    continue;
                }
                let above = &before[(y - step) * w..];
                if self.guess == Guess::Plane {
                    add(row, above, mask);
                    continue;
                }
                if y == step {
                    // The upper bits were never used.
                    corner = above[0] as i32 & 255
                }
                median(row, above, (&mut left, &mut corner), mask)
            }
        }
        Some(())
    }
    fn mixed(&mut self, b: &mut Bits, w: usize, h: usize, small: bool) -> Option<()> {
        // Odd widths do not occur here.
        if w < 4 || !w.is_multiple_of(2) {
            return None;
        }
        let step = 1 + self.fields as usize;
        let ch = if small { h / 2 } else { h };

        let mut state = Mixed {
            guess: self.guess,
            step,
            left: [0; 3],
            corner: [0; 3],
        };
        let planes: &mut [Vec<u16>; 3] = self.planes.as_mut_slice().try_into().ok()?;
        state.start(b, planes)?;
        // Chroma rows come with every luma row or every second one.
        let mut cy = 0;
        for y in 0..h {
            let colour = (!small || state.chroma_row(y)) && cy < ch;
            state.line(b, &self.codes, planes, (w, y, colour.then_some(cy)))?;
            cy += usize::from(colour);
        }
        Some(())
    }
    fn pixels(&mut self, b: &mut Bits, w: usize, h: usize, alpha: bool) -> Option<()> {
        let planes: &mut [Vec<u16>; 3] = self.planes.as_mut_slice().try_into().ok()?;
        let [green, blue, red] = planes;
        let mut left = seed_pixel(b, alpha)?;
        let codes = &self.codes;
        let fields = self.fields as usize;
        for y in (0..h).rev() {
            let start = y * w;
            let mut from = 0;
            if y == h - 1 {
                (green[start], blue[start], red[start]) =
                    (left[0] as u16, left[1] as u16, left[2] as u16);
                from = 1
            }
            for x in start + from..start + w {
                (green[x], blue[x], red[x]) = pixel(b, codes, self.decorrelate, alpha)?;
            }
            for (plane, left) in [&mut *green, &mut *blue, &mut *red]
                .into_iter()
                .zip(&mut left)
            {
                sum(&mut plane[start + from..start + w], left, 255);
                if self.guess == Guess::Plane && y & fields == 0 && y + 1 + fields < h {
                    let (row, below) = plane[start..].split_at_mut(w);
                    add(row, &below[fields * w..], 255)
                }
            }
        }
        Some(())
    }
}

fn seed_pixel(b: &mut Bits, alpha: bool) -> Option<[i32; 3]> {
    let mut left = [0; 3];
    // Red comes first, or transparency and then red.
    if alpha {
        b.read(8)?;
    }
    for i in [2, 0, 1] {
        left[i] = b.read(8)? as i32
    }
    if !alpha {
        b.read(8)?;
    }
    Some(left)
}
fn pixel(b: &mut Bits, codes: &[Codes], decorrelate: bool, alpha: bool) -> Option<(u16, u16, u16)> {
    let (mut u, v, mut r);
    if decorrelate {
        v = codes[1].next(b)?;
        u = codes[0].next(b)?;
        r = codes[2].next(b)?;
        u = u.wrapping_add(v);
        r = r.wrapping_add(v)
    } else {
        u = codes[0].next(b)?;
        v = codes[1].next(b)?;
        r = codes[2].next(b)?
    }
    if alpha {
        codes[2].next(b)?;
    }
    Some((v & 255, u & 255, r & 255))
}
fn read_row(row: &mut [u16], codes: &Codes, b: &mut Bits, depth: usize) -> Option<()> {
    for v in row.iter_mut() {
        *v = codes.next(b)?;
        if depth > 14 {
            *v = *v << 2 | b.read(2)? as u16
        }
    }
    Some(())
}
fn read_mixed(
    b: &mut Bits,
    codes: &[Codes],
    (luma, blue, red): (&mut [u16], &mut [u16], &mut [u16]),
    from: usize,
) -> Option<()> {
    for x in (from..luma.len()).step_by(2) {
        luma[x] = codes[0].next(b)?;
        blue[x / 2] = codes[1].next(b)?;
        luma[x + 1] = codes[0].next(b)?;
        red[x / 2] = codes[2].next(b)?
    }
    Some(())
}
struct Mixed {
    step: usize,
    guess: Guess,
    left: [i32; 3],
    corner: [i32; 3],
}
impl Mixed {
    fn start(&mut self, b: &mut Bits, planes: &mut [Vec<u16>; 3]) -> Option<()> {
        for (plane, place) in [(2, 0), (0, 1), (1, 0), (0, 0)] {
            let v = b.read(8)?;
            planes[plane][place] = v as u16;
            if (plane, place) != (0, 0) {
                self.left[plane] = v as i32
            }
        }
        Some(())
    }
    fn chroma_row(&self, y: usize) -> bool {
        let step = self.step;
        if self.guess == Guess::Median {
            // The first rows are out of step with the later ones.
            y <= step || y.is_multiple_of(2) && y > 2 * step
        } else {
            y.is_multiple_of(2)
        }
    }
    fn finish(&mut self, plane: &mut [u16], i: usize, (w, y): (usize, usize), from: usize) {
        let step = self.step;
        let (before, rest) = plane.split_at_mut(y * w);
        let mut row = &mut rest[from..w];
        if y < step || self.guess != Guess::Median {
            sum(row, &mut self.left[i], 255);
            if y >= step && self.guess == Guess::Plane {
                add(row, &before[(y - step) * w..], 255)
            }
            return;
        }
        let mut above = &before[(y - step) * w..];
        if y == step {
            // The first samples have no corner yet.
            let n = if i == 0 { 4 } else { 2 };
            let (first, others) = row.split_at_mut(n);
            sum(first, &mut self.left[i], 255);
            self.corner[i] = above[n - 1] as i32;
            (row, above) = (others, &above[n..])
        }
        median(row, above, (&mut self.left[i], &mut self.corner[i]), 255)
    }
}
fn add(row: &mut [u16], other: &[u16], mask: i32) {
    for (v, o) in row.iter_mut().zip(other) {
        *v = ((*v as i32 + *o as i32) & mask) as u16
    }
}

#[cfg(test)]
mod tests;

impl Mixed {
    fn line(
        &mut self,
        b: &mut Bits,
        codes: &[Codes],
        planes: &mut [Vec<u16>; 3],
        (w, y, chroma): (usize, usize, Option<usize>),
    ) -> Option<()> {
        let cw = w / 2;
        let from = if y == 0 { 2 } else { 0 };
        let [luma, blue, red] = planes;
        let data = &mut luma[y * w..(y + 1) * w];
        if let Some(cy) = chroma {
            let u = &mut blue[cy * cw..(cy + 1) * cw];
            let v = &mut red[cy * cw..(cy + 1) * cw];
            read_mixed(b, codes, (data, u, v), from)?;
        } else {
            for v in data {
                *v = codes[0].next(b)?
            }
        }
        self.finish(luma, 0, (w, y), from);
        if let Some(cy) = chroma {
            self.finish(blue, 1, (cw, cy), from / 2);
            self.finish(red, 2, (cw, cy), from / 2);
        }
        Some(())
    }
}
