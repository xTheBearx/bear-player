// ITU T.81 sequential and progressive DCT with Huffman codes, and the Motion
// JPEG arrangements of AVI and QuickTime.
use super::{Media, color, idct};
mod picture;
mod preview;
mod region;
mod scan;
pub(super) use preview::photo;
pub(super) use region::region;
pub(super) const Z: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
// Tables K.3 to K.6. Motion JPEG often leaves them out.
const DC: [[u8; 16]; 2] = [
    [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0],
    [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0],
];
const AC_LUMA: ([u8; 16], [u8; 162]) = (
    [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 125],
    [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52,
        0xd1, 0xf0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25,
        0x26, 0x27, 0x28, 0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45,
        0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64,
        0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83,
        0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99,
        0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6,
        0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3,
        0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8,
        0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ],
);
const AC_CHROMA: ([u8; 16], [u8; 162]) = (
    [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 119],
    [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33,
        0x52, 0xf0, 0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18,
        0x19, 0x1a, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44,
        0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63,
        0x64, 0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a,
        0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97,
        0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4,
        0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca,
        0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7,
        0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa,
    ],
);
const FAST: u32 = 9;
#[derive(Clone)]
struct Table {
    /// Length and symbol for short codes.
    fast: [(u8, u8); 1 << FAST],
    /// By length, the end of its codes in 16 bits and the offset of symbols.
    ends: [(u32, i32); 17],
    symbols: Vec<u8>,
}
impl Table {
    fn new(counts: &[u8], symbols: &[u8]) -> Option<Self> {
        let mut t = Self {
            fast: [(0, 0); 1 << FAST],
            ends: [(0, 0); 17],
            symbols: symbols.to_vec(),
        };
        let (mut code, mut k) = (0u32, 0);
        for n in 1..=16 {
            let count = counts[n - 1] as usize;
            t.ends[n].1 = k as i32 - code as i32;
            for i in 0..count {
                if n as u32 <= FAST {
                    let shift = FAST - n as u32;
                    let at = ((code + i as u32) << shift) as usize;
                    t.fast
                        .get_mut(at..at + (1 << shift))?
                        .fill((n as u8, symbols[k + i]))
                }
            }
            code += count as u32;
            k += count;
            if code > 1 << n {
                return None;
            }
            t.ends[n].0 = code << (16 - n);
            code <<= 1
        }
        Some(t)
    }
}
fn word(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
// The next marker which is not an escaped byte.
fn marker(data: &[u8], from: usize) -> Option<usize> {
    let b = data.get(from..)?;
    b.windows(2)
        .position(|w| w[0] == 255 && !matches!(w[1], 0 | 255))
        .map(|i| from + i)
}
#[derive(Clone, Default)]
struct Component {
    pitch: usize,
    offset: (usize, usize),
    scale: usize,
    id: u8,
    /// Sampling factors.
    x: usize,
    y: usize,
    quant: usize,
    /// Tables of the first scan.
    steps: Option<[i32; 64]>,
    dc: usize,
    ac: usize,
    previous: i32,
    /// Blocks in a row, with padding, and those with samples of the picture.
    row: usize,
    size: (usize, usize),
    samples: Vec<u8>,
    /// Coefficients of all blocks for progressive pictures.
    coefficients: Vec<i16>,
}
/// A decoded picture with its planes one after another.
pub(super) struct Picture {
    pub w: usize,
    pub h: usize,
    pub planes: Vec<u8>,
    pub depth: usize,
    pub chroma: color::Chroma,
    /// Samples use the limited range.
    pub limited: bool,
    /// Parts were missing or wrong.
    pub damaged: bool,
    /// Transformation from EXIF, 1 to 8.
    pub orientation: usize,
}
#[derive(Clone, Copy)]
enum Target {
    Full,
    Preview,
    Region([usize; 4]),
}
struct Decoder {
    target: Target,
    tables: [Option<Table>; 8],
    steps: [Option<[i32; 64]>; 4],
    interval: usize,
    adobe: Option<u8>,
    jfif: bool,
    /// One for odd and two for even lines, counted from zero, in AVI.
    polarity: u8,
    limited: bool,
    orientation: usize,
}
#[derive(Default)]
struct Frame {
    window: Option<region::Window>,
    scale: usize,
    w: usize,
    h: usize,
    depth: usize,
    progressive: bool,
    parts: Vec<Component>,
    /// Largest sampling factors.
    x: usize,
    y: usize,
    seen: bool,
    damaged: bool,
}
impl Decoder {
    fn new() -> Self {
        let dc: [u8; 12] = std::array::from_fn(|i| i as u8);
        let [a, b, c, d] = [
            Table::new(&DC[0], &dc),
            Table::new(&DC[1], &dc),
            Table::new(&AC_LUMA.0, &AC_LUMA.1),
            Table::new(&AC_CHROMA.0, &AC_CHROMA.1),
        ];
        Self {
            target: Target::Full,
            tables: [a, b, None, None, c, d, None, None],
            steps: [None; 4],
            interval: 0,
            adobe: None,
            jfif: false,
            polarity: 0,
            limited: false,
            orientation: 1,
        }
    }
    /// Read one image, and return the position after it.
    fn image(&mut self, data: &[u8], hint: usize) -> Option<(Frame, usize)> {
        let mut pos = data.windows(2).position(|w| w == [255, 216])? + 2;
        let mut frame = Frame::default();
        self.interval = 0;
        while let Some(at) = marker(data, pos) {
            let code = data[at + 1];
            pos = at + 2;
            if matches!(code, 0x01 | 0xd0..=0xd8) {
                continue;
            }
            if code == 0xd9 {
                break;
            }
            let rest = &data[pos..];
            let Some(d) = word(rest, 0).and_then(|n| rest.get(2..n)) else {
                // The header ends early, or a wrong length follows a scan.
                frame.damaged = true;
                if frame.seen {
                    continue;
                }
                return None;
            };
            pos += d.len() + 2;
            match code {
                0xdb => self.quantizers(d)?,
                0xc4 => self.huffman(d)?,
                0xdd => self.interval = word(d, 0)?,
                0xc0..=0xc2 if frame.parts.is_empty() => {
                    frame.progressive = code == 0xc2;
                    frame.header(d, data, (hint, self))?
                }
                // Lossless, differential and arithmetic modes.
                0xc0..=0xcf => return None,
                0xda => {
                    pos = self.scan(&mut frame, d, data, pos)?;
                    frame.seen = true
                }
                0xe0..=0xef | 0xfe => self.application(code, d),
                _ => (),
            }
        }
        frame.seen.then_some((frame, pos))
    }
    fn quantizers(&mut self, mut d: &[u8]) -> Option<()> {
        while let Some(&id) = d.first() {
            let wide = id >> 4 != 0;
            let n = if wide { 128 } else { 64 };
            let values = d.get(1..1 + n)?;
            *self.steps.get_mut(id as usize & 15)? = Some(std::array::from_fn(|i| {
                if wide {
                    i32::from(values[2 * i]) << 8 | i32::from(values[2 * i + 1])
                } else {
                    values[i].into()
                }
            }));
            d = &d[1 + n..]
        }
        Some(())
    }
    fn huffman(&mut self, mut d: &[u8]) -> Option<()> {
        while let Some(&id) = d.first() {
            let counts = d.get(1..17)?;
            let n = counts.iter().map(|&x| x as usize).sum::<usize>();
            let at = (id >> 4) as usize * 4 + (id & 15) as usize;
            if id & 15 > 3 {
                return None;
            }
            *self.tables.get_mut(at)? = Some(Table::new(counts, d.get(17..17 + n)?)?);
            d = &d[17 + n..]
        }
        Some(())
    }
    fn application(&mut self, code: u8, d: &[u8]) {
        match code {
            0xe0 if d.starts_with(b"JFIF") => self.jfif = true,
            0xe0 if d.starts_with(b"AVI1") => self.polarity = *d.get(4).unwrap_or(&0),
            0xe1 if d.starts_with(b"Exif\0\0") => {
                self.orientation = orientation(&d[6..]).unwrap_or(1)
            }
            0xee if d.starts_with(b"Adobe") => self.adobe = d.get(11).copied(),
            0xfe if d.starts_with(b"CS=ITU601") => self.limited = true,
            _ => (),
        }
    }
}
impl Component {
    fn store(&mut self, a: &mut [i32; 64], at: usize, depth: usize, any: bool) {
        // The middle level is part of the DC, which is also how others round.
        a[0] = a[0].clamp(-32768, 32767) + (8 << (depth - 1));
        if self.scale != 0 {
            self.small(a, at, depth);
            return;
        }
        let bytes = if depth == 8 { 1 } else { 2 };
        let Some((start, stride)) = self.place(at, bytes) else {
            return;
        };
        let rows = self.samples[start..].chunks_mut(stride).take(8);
        if depth > 8 {
            preview::wide(a, rows);
            return;
        }
        if !any {
            let v = idct::flat(a[0]).clamp(0, 255) as u8;
            for row in rows {
                row[..8].fill(v)
            }
            return;
        }
        idct::inverse(a);
        for (row, a) in rows.zip(a.as_chunks::<8>().0) {
            for (v, &a) in row[..8].iter_mut().zip(a) {
                *v = a.clamp(0, 255) as u8
            }
        }
    }
}
type Hints<'a> = (usize, &'a Decoder);

impl Frame {
    fn size(&mut self, d: &[u8], data: &[u8], hint: usize) -> Option<()> {
        self.depth = *d.first()? as usize;
        (self.h, self.w) = (word(d, 1)?, word(d, 3)?);
        if self.h == 0 {
            // The number of lines follows the first scan.
            let i = data.windows(4).position(|w| w == [255, 0xdc, 0, 4]);
            self.h = i.and_then(|i| word(data, i + 4)).unwrap_or(hint)
        }
        let supported = matches!(self.depth, 8 | 12);
        (supported && self.w > 0 && self.h > 0).then_some(())
    }
    fn header(&mut self, d: &[u8], b: &[u8], cfg: Hints<'_>) -> Option<()> {
        let (hint, decoder) = cfg;
        self.size(d, b, hint)?;
        let n = *d.get(5)? as usize;
        if !(1..=4).contains(&n) {
            return None;
        }
        for a in d.get(6..6 + 3 * n)?.as_chunks::<3>().0 {
            let (x, y) = ((a[1] >> 4) as usize, (a[1] & 15) as usize);
            if !(1..=4).contains(&x) || !(1..=4).contains(&y) || a[2] > 3 {
                return None;
            }
            let (x, y) = if n == 1 { (1, 1) } else { (x, y) };
            self.parts.push(Component {
                id: a[0],
                x,
                y,
                quant: a[2] as usize,
                ..Default::default()
            })
        }
        self.x = self.parts.iter().map(|c| c.x).max()?;
        self.y = self.parts.iter().map(|c| c.y).max()?;
        self.allocate(decoder)
    }
    // Transform the coefficients of a progressive picture.
    fn finish(&mut self) {
        if !self.progressive {
            return;
        }
        for c in &mut self.parts {
            let Some(steps) = c.steps else { continue };
            let coefficients = std::mem::take(&mut c.coefficients);
            for (at, block) in coefficients.as_chunks::<64>().0.iter().enumerate() {
                let mut a = [0; 64];
                let mut any = false;
                for (&k, step) in Z.iter().zip(steps) {
                    a[k] = i32::from(block[k]) * step;
                    any |= k > 0 && a[k] != 0
                }
                c.store(&mut a, at, self.depth, any)
            }
        }
    }
}
fn orientation(b: &[u8]) -> Option<usize> {
    let big = b.starts_with(b"MM");
    let short = |at: usize| {
        let v = b.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(v)
        } else {
            u16::from_le_bytes(v)
        } as usize)
    };
    let word = |at: usize| {
        let (a, b) = (short(at)?, short(at + 2)?);
        Some(if big { a << 16 | b } else { b << 16 | a })
    };
    let at = word(4)?;
    let entry = (0..short(at)?).find(|i| short(at + 2 + 12 * i) == Some(0x112))?;
    short(at + 2 + 12 * entry + 8).filter(|v| (1..=8).contains(v))
}
// QuickTime format B stores offsets of the segments in front, without their
// markers, and does not escape the coded data. Restore the usual form.
fn format_b(data: &[u8]) -> Option<Vec<u8>> {
    let long = |at: usize| super::be(data, at);
    let mut out = vec![];
    let mut start = 0;
    loop {
        if data.get(start + 4..start + 8)? != b"mjpg" {
            break;
        }
        let size = long(start + 8)?;
        let part = data.get(start..)?;
        let part = &part[..size.min(part.len())];
        out.extend([255, 216]);
        for (at, code) in [(20, 0xdb), (24, 0xc4), (28, 0xc0), (32, 0xda)] {
            let at = long(start + at)?;
            if at > 0 {
                out.extend([255, code]);
                out.extend(part.get(at..at + word(part, at)?)?)
            }
        }
        for &v in part.get(long(start + 36)?..)? {
            out.push(v);
            if v == 255 {
                out.push(0)
            }
        }
        out.extend([255, 217]);
        let next = long(start + 16)?;
        if next == 0 {
            break;
        }
        start += next
    }
    (!out.is_empty()).then_some(out)
}
/// Decode a picture. With the height a container gives, half as many lines
/// mean that two images with the fields follow each other.
pub(super) fn decode(data: &[u8], height: usize) -> Option<Picture> {
    let copy;
    let mut data = data;
    if data.get(4..8) == Some(b"mjpg") {
        copy = format_b(data)?;
        data = &copy
    }
    let mut d = Decoder::new();
    let (mut a, end) = d.image(data, height)?;
    a.finish();
    let (lines, polarity) = (a.h, d.polarity);
    let mut first = a.picture(&d);
    if lines >= height * 3 / 4 {
        return Some(first);
    }
    let second = d.image(data.get(end..)?, height);
    let second = second.map(|(mut b, _)| {
        b.finish();
        b.picture(&d)
    });
    // Without a hint that there are fields the size is just different.
    if second.is_none() && polarity == 0 {
        return Some(first);
    }
    let second = second
        .filter(|b| (b.w, b.h, b.chroma, b.depth) == (first.w, lines, first.chroma, first.depth));
    // Odd lines, counted from zero, are the first polarity.
    let bottom = usize::from(polarity == 1);
    let bytes = if first.depth == 8 { 1 } else { 2 };
    let mut planes = vec![];
    let mut start = 0;
    first.damaged |= second.as_ref().is_none_or(|b| b.damaged);
    let sizes = first.sizes();
    first.h = 2 * lines;
    for ((w, h), (_, rows)) in sizes.into_iter().zip(first.sizes()) {
        let line = w * bytes;
        for y in 0..rows {
            let from = match &second {
                Some(b) if y % 2 != bottom => b,
                _ => &first,
            };
            planes.extend_from_slice(&from.planes[start + y / 2 * line..][..line])
        }
        start += h * line
    }
    first.planes = planes;
    Some(first)
}
/// Decode one frame of a video.
pub(super) fn frame(m: &mut Media, data: &[u8]) -> Option<()> {
    m.room()?;
    let mut p = decode(data, m.h)?;
    if p.damaged {
        if !m.recovery {
            return None;
        }
        m.recovered += 1
    }
    p.fit(m.w, m.h);
    p.show(m)
}
#[cfg(test)]
mod tests;
