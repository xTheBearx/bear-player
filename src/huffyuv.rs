// HuffYUV and FFVHUFF. Differences from a prediction are coded without loss
// by Huffman codes, in words of 32 bits with the lowest byte first.
use crate::{
    Media,
    color::{Chroma, Signal},
    ffv1::pack,
    flac::Bits,
};
/// Codes of one plane. Longer codes come first in the order of values.
struct Codes {
    /// Value and length of short codes.
    quick: Vec<(u16, u8)>,
    /// For each length the first code, the place of its value and the count.
    ranges: [(u32, u32, u32); 33],
    values: Vec<u16>,
    /// Code, length and value where the codes follow no order.
    others: Vec<(u32, usize, u16)>,
}
const QUICK: usize = 12;
impl Codes {
    fn new(lengths: &[u8]) -> Option<Self> {
        let mut c = Self {
            quick: vec![(0, 0); 1 << QUICK],
            ranges: [(0, 0, 0); 33],
            values: vec![],
            others: vec![],
        };
        let mut code = 0u32;
        for n in (1..=32).rev() {
            let place = c.values.len() as u32;
            let first = code;
            for (v, _) in lengths.iter().enumerate().filter(|(_, l)| **l == n) {
                if n as usize <= QUICK {
                    let at = (code as usize) << (QUICK - n as usize);
                    let all = 1 << (QUICK - n as usize);
                    c.quick.get_mut(at..at + all)?.fill((v as u16, n))
                }
                c.values.push(v as u16);
                code = code.wrapping_add(1)
            }
            c.ranges[n as usize] = (first, place, c.values.len() as u32 - place);
            if code & 1 != 0 {
                return None;
            }
            code >>= 1
        }
        Some(c)
    }
    /// The codes of files that contain none.
    fn fixed(lengths: &[u8], codes: &[u8; 256]) -> Self {
        let mut c = Self {
            quick: vec![(0, 0); 1 << QUICK],
            ranges: [(0, 0, 0); 33],
            values: vec![],
            others: vec![],
        };
        for (v, (&n, &code)) in lengths.iter().zip(codes).enumerate() {
            if n as usize <= QUICK {
                let free = QUICK - n as usize;
                let at = (code as usize) << free;
                c.quick[at..at + (1 << free)].fill((v as u16, n))
            } else {
                c.others.push((code as u32, n as usize, v as u16))
            }
        }
        c
    }
    fn read(b: &mut Bits, n: usize) -> Option<Self> {
        let mut lengths = Vec::with_capacity(n);
        while lengths.len() < n {
            let mut count = b.read(3)?;
            let v = b.read(5)? as u8;
            if count == 0 {
                count = b.read(8)?
            }
            if count == 0 || lengths.len() + count > n {
                return None;
            }
            lengths.resize(lengths.len() + count, v)
        }
        Self::new(&lengths)
    }
    #[inline(always)]
    fn next(&self, b: &mut Bits) -> Option<u16> {
        let word = b.peek();
        let (v, n) = self.quick[(word >> (64 - QUICK)) as usize];
        if n > 0 {
            b.skip(n as usize)?;
            return Some(v);
        }
        for n in QUICK + 1..=32 {
            let code = (word >> (64 - n)) as u32;
            let (first, place, count) = self.ranges[n];
            if code.wrapping_sub(first) < count {
                b.skip(n)?;
                return Some(self.values[(place + code - first) as usize]);
            }
        }
        let mut others = self.others.iter();
        let &(_, n, v) = others.find(|o| (word >> (64 - o.1)) as u32 == o.0)?;
        b.skip(n)?;
        Some(v)
    }
}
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
fn median(row: &mut [u16], above: &[u16], left: &mut i32, corner: &mut i32, mask: i32) {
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
    /// `bits` is the size of a pixel in the bitmap header, `height` its rows.
    pub fn new(private: &[u8], bits: usize, height: usize) -> Option<Self> {
        let mut d = Self {
            guess: Guess::Left,
            decorrelate: false,
            order: Order::Planes,
            fields: height > 288,
            fresh: false,
            depth: 8,
            shift: [0; 2],
            chroma: true,
            rgb: false,
            alpha: false,
            codes: vec![],
            planes: vec![],
        };
        let old = private.len() < 4 || bits & 7 != 0 && bits != 12;
        let mut pixel = bits & !7;
        let mut planar = false;
        if old {
            (d.guess, d.decorrelate) = match bits & 7 {
                2 => (Guess::Left, true),
                3 => (Guess::Plane, bits >= 24),
                4 => (Guess::Median, false),
                _ => (Guess::Left, false),
            }
        } else {
            planar = private[3] != 0;
            d.decorrelate = private[0] & 64 != 0;
            d.guess = match private[0] & 63 {
                0 => Guess::Left,
                1 => Guess::Plane,
                2 => Guess::Median,
                _ => return None,
            };
            match private[2] >> 4 & 3 {
                1 => d.fields = true,
                2 => d.fields = false,
                _ => (),
            }
            d.fresh = private[2] & 64 != 0;
            if planar {
                d.depth = (private[1] >> 4) as usize + 1;
                d.shift = [private[1] as usize & 3, private[1] as usize >> 2 & 3];
                d.rgb = private[2] & 1 == 0;
                d.chroma = private[2] & 3 != 0;
                d.alpha = private[2] & 4 != 0;
                if d.depth < 8 || d.shift.iter().any(|&s| s > 2) {
                    return None;
                }
            } else if private[1] != 0 {
                pixel = private[1] as usize
            }
        }
        if !planar {
            d.order = match pixel {
                12 | 8 if bits == 12 || pixel == 12 => Order::Mixed(true),
                16 => Order::Mixed(false),
                24 => Order::Pixels(false),
                32 => Order::Pixels(true),
                _ => return None,
            };
            d.rgb = matches!(d.order, Order::Pixels(_));
            d.shift = match d.order {
                Order::Mixed(small) => [1, small as usize],
                _ => [0; 2],
            }
        }
        if old {
            let lengths = |mut b: &[u8]| {
                let mut out = vec![];
                while out.len() < 256 {
                    let (v, mut n) = (b[0] & 31, b[0] as usize >> 5);
                    b = &b[1..];
                    if n == 0 {
                        n = b[0] as usize;
                        b = &b[1..]
                    }
                    out.resize(out.len() + n, v)
                }
                out
            };
            let luma = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
            let chroma = Codes::fixed(&lengths(&CHROMA_LENGTHS), &CHROMA);
            d.codes = if d.rgb {
                let more = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
                let last = Codes::fixed(&lengths(&LUMA_LENGTHS), &LUMA);
                vec![luma, more, last]
            } else {
                let last = Codes::fixed(&lengths(&CHROMA_LENGTHS), &CHROMA);
                vec![luma, chroma, last]
            }
        } else {
            d.tables(&private[4..])?;
        }
        Some(d)
    }
    /// Read the codes of all planes. Returns how many bytes they take.
    fn tables(&mut self, data: &[u8]) -> Option<usize> {
        let mut b = Bits::new(data);
        let count = match self.order {
            Order::Planes => 1 + 2 * self.chroma as usize + self.alpha as usize,
            _ => 3,
        };
        let n = 1 << self.depth.min(14);
        let codes = (0..count).map(|_| Codes::read(&mut b, n));
        self.codes = codes.collect::<Option<_>>()?;
        Some(b.pos.div_ceil(8))
    }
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
        // A picture that ends early keeps the rows it has.
        let done = match self.order {
            Order::Planes => self.planar(&mut b, &sizes),
            Order::Mixed(small) => self.mixed(&mut b, w, h, small),
            Order::Pixels(alpha) => self.pixels(&mut b, w, h, alpha),
        };
        if done.is_none() && !m.recovery {
            return None;
        }
        let chroma = match (self.rgb && self.chroma, self.chroma, self.shift) {
            (true, ..) => Chroma::Rgb,
            (_, false, _) => Chroma::Mono,
            (.., [0, 0]) => Chroma::C444,
            (.., [0, 1]) => Chroma::C440,
            (.., [1, 0]) => Chroma::C422,
            (.., [1, 1]) => Chroma::C420,
            (.., [2, 0]) => Chroma::C411,
            (.., [2, 2]) => Chroma::C410,
            _ => return None,
        };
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
    fn planar(&mut self, b: &mut Bits, sizes: &[[usize; 2]]) -> Option<()> {
        let mask = (1 << self.depth) - 1;
        let step = 1 + self.fields as usize;
        for ((plane, &[w, h]), codes) in self.planes.iter_mut().zip(sizes).zip(&self.codes) {
            let (mut left, mut corner) = (0, 0);
            for y in 0..h {
                let (before, rest) = plane.split_at_mut(y * w);
                let row = &mut rest[..w];
                for v in row.iter_mut() {
                    *v = codes.next(b)?;
                    if self.depth > 14 {
                        *v = *v << 2 | b.read(2)? as u16
                    }
                }
                if y < step || self.guess != Guess::Median {
                    sum(row, &mut left, mask);
                    if y >= step && self.guess == Guess::Plane {
                        add(row, &before[(y - step) * w..], mask)
                    }
                    continue;
                }
                let above = &before[(y - step) * w..];
                if y == step {
                    // The upper bits were never used.
                    corner = above[0] as i32 & 255
                }
                median(row, above, &mut left, &mut corner, mask)
            }
        }
        Some(())
    }
    fn mixed(&mut self, b: &mut Bits, w: usize, h: usize, small: bool) -> Option<()> {
        // Odd widths do not occur here.
        if w < 4 || w % 2 != 0 {
            return None;
        }
        let step = 1 + self.fields as usize;
        let cw = w / 2;
        let ch = if small { h / 2 } else { h };
        let mut left = [0; 3];
        let mut corner = [0; 3];
        let [luma, blue, red] = &mut self.planes[..] else {
            return None;
        };
        let codes = &self.codes;
        for (plane, place) in [(2, 0), (0, 1), (1, 0), (0, 0)] {
            let v = b.read(8)?;
            let to = [&mut *luma, &mut *blue, &mut *red];
            to[plane][place] = v as u16;
            if (plane, place) != (0, 0) {
                left[plane] = v as i32
            }
        }
        // Chroma rows come with every luma row or every second one.
        let mut cy = 0;
        for y in 0..h {
            let colour = !small
                || if self.guess == Guess::Median {
                    // The first rows are out of step with the later ones.
                    y <= step || y % 2 == 0 && y > 2 * step
                } else {
                    y % 2 == 0
                };
            let colour = colour && cy < ch;
            let from = if y == 0 { 2 } else { 0 };
            let start = y * w;
            if colour {
                for x in (from..w).step_by(2) {
                    luma[start + x] = codes[0].next(b)?;
                    blue[cy * cw + x / 2] = codes[1].next(b)?;
                    luma[start + x + 1] = codes[0].next(b)?;
                    red[cy * cw + x / 2] = codes[2].next(b)?
                }
            } else {
                for v in &mut luma[start..start + w] {
                    *v = codes[0].next(b)?
                }
            }
            let mut finish = |plane: &mut [u16], i: usize, w: usize, y: usize, from: usize| {
                let (before, rest) = plane.split_at_mut(y * w);
                let mut row = &mut rest[from..w];
                if y < step || self.guess != Guess::Median {
                    sum(row, &mut left[i], 255);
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
                    sum(first, &mut left[i], 255);
                    corner[i] = above[n - 1] as i32;
                    (row, above) = (others, &above[n..])
                }
                median(row, above, &mut left[i], &mut corner[i], 255)
            };
            finish(luma, 0, w, y, from);
            if colour {
                finish(blue, 1, cw, cy, from / 2);
                finish(red, 2, cw, cy, from / 2);
                cy += 1
            }
        }
        Some(())
    }
    fn pixels(&mut self, b: &mut Bits, w: usize, h: usize, alpha: bool) -> Option<()> {
        let mut left = [0; 3];
        let [green, blue, red] = &mut self.planes[..] else {
            return None;
        };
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
                let (mut u, v, mut r);
                if self.decorrelate {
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
                (green[x], blue[x], red[x]) = (v & 255, u & 255, r & 255)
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
fn add(row: &mut [u16], other: &[u16], mask: i32) {
    for (v, o) in row.iter_mut().zip(other) {
        *v = ((*v as i32 + *o as i32) & mask) as u16
    }
}
// Codes of the first version, which are not in the file. Lengths come as
// runs: a count in the upper three bits, or in the next byte if that is zero.
const LUMA_LENGTHS: [u8; 42] = [
    34, 36, 35, 69, 135, 232, 9, 16, 10, 24, 11, 23, 12, 16, 13, 10, 14, 8, 15, 8, 16, 8, 17, 20,
    16, 10, 207, 206, 205, 236, 11, 8, 10, 21, 9, 23, 8, 8, 199, 70, 69, 68,
];
const CHROMA_LENGTHS: [u8; 59] = [
    66, 36, 37, 38, 39, 40, 41, 75, 76, 77, 110, 239, 144, 81, 82, 83, 84, 85, 118, 183, 56, 57,
    88, 89, 56, 89, 154, 57, 58, 57, 26, 141, 57, 56, 58, 57, 58, 57, 184, 119, 214, 245, 116, 83,
    82, 49, 80, 79, 78, 77, 44, 75, 41, 40, 39, 38, 37, 36, 34,
];
const LUMA: [u8; 256] = [
    3, 9, 5, 12, 10, 35, 32, 29, 27, 50, 48, 45, 44, 41, 39, 37, 73, 70, 68, 65, 64, 61, 58, 56,
    53, 50, 49, 46, 44, 41, 38, 36, 68, 65, 63, 61, 58, 55, 53, 51, 48, 46, 45, 43, 41, 39, 38, 36,
    35, 33, 32, 30, 29, 27, 26, 25, 48, 47, 46, 44, 43, 41, 40, 39, 37, 36, 35, 34, 32, 31, 30, 28,
    27, 26, 24, 23, 22, 20, 19, 37, 35, 34, 33, 31, 30, 29, 27, 26, 24, 23, 21, 20, 18, 17, 15, 29,
    27, 26, 24, 22, 21, 19, 17, 16, 14, 26, 25, 23, 21, 19, 18, 16, 15, 27, 25, 23, 21, 19, 17, 16,
    14, 26, 25, 23, 21, 18, 17, 14, 12, 17, 19, 13, 4, 9, 2, 11, 1, 7, 8, 0, 16, 3, 14, 6, 12, 10,
    5, 15, 18, 11, 10, 13, 15, 16, 19, 20, 22, 24, 27, 15, 18, 20, 22, 24, 26, 14, 17, 20, 22, 24,
    27, 15, 18, 20, 23, 25, 28, 16, 19, 22, 25, 28, 32, 36, 21, 25, 29, 33, 38, 42, 45, 49, 28, 31,
    34, 37, 40, 42, 44, 47, 49, 50, 52, 54, 56, 57, 59, 60, 62, 64, 66, 67, 69, 35, 37, 39, 40, 42,
    43, 45, 47, 48, 51, 52, 54, 55, 57, 59, 60, 62, 63, 66, 67, 69, 71, 72, 38, 40, 42, 43, 46, 47,
    49, 51, 26, 28, 30, 31, 33, 34, 18, 19, 11, 13, 7, 8,
];
const CHROMA: [u8; 256] = [
    3, 1, 2, 2, 2, 2, 3, 3, 7, 5, 7, 5, 8, 6, 11, 9, 7, 13, 11, 10, 9, 8, 7, 5, 9, 7, 6, 4, 7, 5,
    8, 7, 11, 8, 13, 11, 19, 15, 22, 23, 20, 33, 32, 28, 27, 29, 51, 77, 43, 45, 76, 81, 46, 82,
    75, 55, 56, 144, 58, 80, 60, 74, 147, 63, 143, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76,
    77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 27, 30, 21, 22, 17, 14, 5, 6, 100,
    54, 47, 50, 51, 53, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 4, 117, 118, 92, 94, 121,
    122, 3, 124, 103, 2, 1, 0, 129, 130, 131, 120, 119, 126, 125, 136, 137, 138, 139, 140, 141,
    142, 134, 135, 132, 133, 104, 64, 101, 62, 57, 102, 95, 93, 59, 61, 28, 97, 96, 52, 49, 48, 29,
    32, 25, 24, 46, 23, 98, 45, 44, 43, 20, 42, 41, 19, 18, 99, 40, 15, 39, 38, 16, 13, 12, 11, 37,
    10, 9, 8, 36, 7, 128, 127, 105, 123, 116, 35, 34, 33, 145, 31, 79, 42, 146, 78, 26, 83, 48, 49,
    50, 44, 47, 26, 31, 30, 18, 17, 19, 21, 24, 25, 13, 14, 16, 17, 18, 20, 21, 12, 14, 15, 9, 10,
    6, 9, 6, 5, 8, 6, 12, 8, 10, 7, 9, 6, 4, 6, 2, 2, 3, 3, 3, 3, 2,
];
