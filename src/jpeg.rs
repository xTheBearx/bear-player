// ITU T.81 sequential and progressive DCT with Huffman codes, and the Motion
// JPEG arrangements of AVI and QuickTime.
use super::{Media, color, idct};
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
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    bits: u64,
    left: u32,
    /// Zero bits added after the end.
    extra: u32,
}
impl Reader<'_> {
    #[inline]
    fn fill(&mut self) {
        if self.left >= 32 {
            return;
        }
        if let Some(b) = self.data.get(self.pos..self.pos + 4) {
            let v = u32::from_be_bytes(b.try_into().unwrap());
            // Four bytes without a marker or escape.
            if (!v).wrapping_sub(0x0101_0101) & v & 0x8080_8080 == 0 {
                self.bits |= u64::from(v) << (32 - self.left);
                self.left += 32;
                self.pos += 4;
                return;
            }
        }
        while self.left <= 56 {
            match self.data.get(self.pos..) {
                Some([255, 0, ..]) => {
                    self.bits |= 255 << (56 - self.left);
                    self.pos += 2
                }
                Some([255, ..] | []) | None => self.extra += 8,
                Some(&[v, ..]) => {
                    self.bits |= u64::from(v) << (56 - self.left);
                    self.pos += 1
                }
            }
            self.left += 8
        }
    }
    #[inline]
    fn get(&mut self, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let v = self.bits >> (64 - n);
        self.bits <<= n;
        self.left -= n;
        v as u32
    }
    fn bit(&mut self) -> bool {
        self.fill();
        self.get(1) != 0
    }
    // At most 16 bits, which leaves as many for a value.
    #[inline]
    fn symbol(&mut self, t: &Table) -> Option<usize> {
        self.fill();
        let (n, v) = t.fast[(self.bits >> (64 - FAST)) as usize];
        if n > 0 {
            self.get(n as u32);
            return Some(v as usize);
        }
        let v = (self.bits >> 48) as u32;
        let n = (1..=16).find(|&n| v < t.ends[n].0)?;
        let code = self.get(n as u32) as i32;
        t.symbols
            .get((code + t.ends[n].1) as usize)
            .map(|&v| v as usize)
    }
    #[inline]
    fn value(&mut self, n: usize) -> i32 {
        let v = self.get(n as u32) as i32;
        if n > 0 && v < 1 << (n - 1) {
            v + 1 - (1 << n)
        } else {
            v
        }
    }
    fn whole(&self) -> bool {
        self.left >= self.extra
    }
    /// Continue after the next restart marker and return its number.
    fn restart(&mut self) -> Option<usize> {
        let at = marker(self.data, self.pos)?;
        let n = self.data[at + 1];
        if !(0xd0..0xd8).contains(&n) {
            return None;
        }
        (self.pos, self.bits, self.left, self.extra) = (at + 2, 0, 0, 0);
        Some(n as usize & 7)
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
struct Decoder {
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
        let t = [
            Table::new(&DC[0], &dc),
            Table::new(&DC[1], &dc),
            Table::new(&AC_LUMA.0, &AC_LUMA.1),
            Table::new(&AC_CHROMA.0, &AC_CHROMA.1),
        ];
        let [a, b, c, d] = t;
        Self {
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
                    frame.header(d, data, hint)?;
                    frame.progressive = code == 0xc2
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
    fn scan(&self, frame: &mut Frame, d: &[u8], data: &[u8], pos: usize) -> Option<usize> {
        let n = *d.first()? as usize;
        if frame.parts.is_empty() || !(1..=4).contains(&n) {
            return None;
        }
        let mut which = vec![];
        for a in d.get(1..1 + 2 * n)?.as_chunks::<2>().0 {
            let i = frame.parts.iter().position(|c| c.id == a[0])?;
            let c = &mut frame.parts[i];
            (c.dc, c.ac) = ((a[1] >> 4) as usize & 3, 4 + (a[1] & 3) as usize);
            c.previous = 0;
            if c.steps.is_none() {
                c.steps = self.steps[c.quant]
            }
            c.steps?;
            if which.contains(&i) {
                return None;
            }
            which.push(i)
        }
        let &[first, last, bits] = d.get(1 + 2 * n..4 + 2 * n)? else {
            return None;
        };
        let band = if frame.progressive {
            let (first, last) = (first as usize, last as usize);
            if last > 63 || first > last || (first == 0) != (last == 0) || first > 0 && n > 1 {
                return None;
            }
            (first, last, bits >> 4 != 0, u32::from(bits & 15))
        } else {
            (0, 63, false, 0)
        };
        if band.3 > 13 {
            return None;
        }
        let mut r = Reader {
            data,
            pos,
            bits: 0,
            left: 0,
            extra: 0,
        };
        // A scan of one component has no padding.
        let (cols, rows) = if n == 1 {
            frame.parts[which[0]].size
        } else {
            (frame.w.div_ceil(8 * frame.x), frame.h.div_ceil(8 * frame.y))
        };
        let total = cols * rows;
        let interval = if self.interval == 0 {
            total
        } else {
            self.interval
        };
        let mut start = 0;
        while start < total {
            let end = (start + interval).min(total);
            let mut run = 0;
            for unit in start..end {
                let at = (unit % cols, unit / cols);
                let good = which.iter().try_for_each(|&i| {
                    let (c, progressive) = (&mut frame.parts[i], frame.progressive);
                    let (x, y) = if n == 1 { (1, 1) } else { (c.x, c.y) };
                    for k in 0..x * y {
                        let block = (at.1 * y + k / x) * c.row + at.0 * x + k % x;
                        if progressive {
                            self.refine(&mut r, c, block, band, &mut run)?
                        } else {
                            self.block(&mut r, c, block, frame.depth)?
                        }
                    }
                    r.whole().then_some(())
                });
                if good.is_none() {
                    frame.damaged = true;
                    break;
                }
            }
            for &i in &which {
                frame.parts[i].previous = 0
            }
            start = end;
            if start < total {
                let Some(n) = r.restart() else {
                    frame.damaged = true;
                    break;
                };
                // Later markers show how many intervals are missing.
                let lost = (n + 8 - (start / interval - 1) % 8) % 8;
                if lost > 0 {
                    frame.damaged = true;
                    if lost < 4 {
                        start += lost * interval
                    }
                }
            }
        }
        Some(r.pos)
    }
    #[inline]
    fn block(&self, r: &mut Reader, c: &mut Component, at: usize, depth: usize) -> Option<()> {
        let (dc, ac) = (self.tables[c.dc].as_ref()?, self.tables[c.ac].as_ref()?);
        let steps = c.steps.as_ref()?;
        let n = r.symbol(dc)?;
        if n > 16 {
            return None;
        }
        c.previous = c.previous.wrapping_add(r.value(n));
        let mut a = [0i32; 64];
        a[0] = c.previous.wrapping_mul(steps[0]);
        let mut i = 1;
        let mut any = false;
        while i < 64 {
            let token = r.symbol(ac)?;
            let n = token & 15;
            if n == 0 {
                if token != 0xf0 {
                    break;
                }
                i += 16;
                continue;
            }
            i += token >> 4;
            if i > 63 {
                return None;
            }
            a[Z[i]] = r.value(n).wrapping_mul(steps[i]);
            any = true;
            i += 1
        }
        c.store(&mut a, at, depth, any);
        Some(())
    }
    // Annex G: first and following approximations of a band.
    fn refine(
        &self,
        r: &mut Reader,
        c: &mut Component,
        at: usize,
        (first, last, again, low): (usize, usize, bool, u32),
        run: &mut usize,
    ) -> Option<()> {
        let a = c.coefficients.get_mut(64 * at..64 * at + 64)?;
        let one = 1i16 << low;
        if first == 0 {
            if again {
                if r.bit() {
                    a[0] |= one
                }
            } else {
                let n = r.symbol(self.tables[c.dc].as_ref()?)?;
                if n > 16 {
                    return None;
                }
                c.previous = c.previous.wrapping_add(r.value(n));
                a[0] = (c.previous << low) as i16
            }
            return Some(());
        }
        let ac = self.tables[c.ac].as_ref()?;
        let correct = |r: &mut Reader, v: &mut i16| {
            if r.bit() && *v & one == 0 {
                *v = v.wrapping_add(if *v > 0 { one } else { -one })
            }
        };
        let mut i = first;
        while *run == 0 && i <= last {
            let token = r.symbol(ac)?;
            let (mut zeros, n) = (token >> 4, token & 15);
            if n == 0 && zeros < 15 {
                *run = (1 << zeros) + r.get(zeros as u32) as usize;
                break;
            }
            if !again {
                i += zeros;
                if n > 0 {
                    *a.get_mut(*Z.get(i)?)? = (r.value(n) << low) as i16;
                }
                i += 1;
                continue;
            }
            let new = match n {
                0 => 0,
                1 if r.bit() => one,
                1 => -one,
                _ => return None,
            };
            while i <= last {
                let v = &mut a[Z[i]];
                i += 1;
                if *v != 0 {
                    correct(r, v)
                } else if zeros == 0 {
                    *v = new;
                    break;
                } else {
                    zeros -= 1
                }
            }
        }
        if *run > 0 {
            *run -= 1;
            if again {
                for &k in &Z[i..=last] {
                    if a[k] != 0 {
                        correct(r, &mut a[k])
                    }
                }
            }
        }
        Some(())
    }
}
impl Component {
    fn store(&mut self, a: &mut [i32; 64], at: usize, depth: usize, any: bool) {
        // The middle level is part of the DC, which is also how others round.
        a[0] = a[0].clamp(-32768, 32767) + (8 << (depth - 1));
        let bytes = if depth == 8 { 1 } else { 2 };
        let stride = 8 * self.row * bytes;
        let start = at / self.row * 8 * stride + at % self.row * 8 * bytes;
        let Some(out) = self.samples.get_mut(start..) else {
            return;
        };
        let rows = out.chunks_mut(stride).take(8);
        if depth > 8 {
            idct::inverse_wide(a);
            for (row, a) in rows.zip(a.as_chunks::<8>().0) {
                for (v, &a) in row.as_chunks_mut::<2>().0.iter_mut().zip(a) {
                    *v = (a.clamp(0, 4095) as u16).to_le_bytes()
                }
            }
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
impl Frame {
    fn header(&mut self, d: &[u8], data: &[u8], hint: usize) -> Option<()> {
        self.depth = *d.first()? as usize;
        (self.h, self.w) = (word(d, 1)?, word(d, 3)?);
        if self.h == 0 {
            // The number of lines follows the first scan.
            let i = data.windows(4).position(|w| w == [255, 0xdc, 0, 4]);
            self.h = i.and_then(|i| word(data, i + 4)).unwrap_or(hint)
        }
        let n = *d.get(5)? as usize;
        if !matches!(self.depth, 8 | 12)
            || self.w == 0
            || self.h == 0
            || !(1..=4).contains(&n)
            || self.w * self.h * 3 > super::LIMIT
        {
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
        for c in &mut self.parts {
            c.row = self.w.div_ceil(8 * self.x) * c.x;
            let rows = self.h.div_ceil(8 * self.y) * c.y;
            c.size = (
                (self.w * c.x).div_ceil(8 * self.x),
                (self.h * c.y).div_ceil(8 * self.y),
            );
            let blocks = c.row * rows;
            if self.depth == 8 {
                c.samples = vec![128; 64 * blocks]
            } else {
                c.samples = [0, 8].repeat(64 * blocks)
            }
            // Only progressive pictures touch these pages.
            c.coefficients = vec![0; 64 * blocks]
        }
        Some(())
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
    fn picture(self, d: &Decoder) -> Picture {
        use color::Chroma::*;
        let (w, h) = (self.w, self.h);
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let p = &self.parts;
        // How often the samples of a component repeat.
        let ratio = |c: &Component| {
            (self.x.is_multiple_of(c.x) && self.y.is_multiple_of(c.y))
                .then(|| (self.x / c.x, self.y / c.y))
        };
        let direct = match p.len() {
            1 | 2 if ratio(&p[0]) == Some((1, 1)) => Some(Mono),
            3 if ratio(&p[0]) == Some((1, 1)) && ratio(&p[1]) == ratio(&p[2]) => {
                match ratio(&p[1]) {
                    Some((1, 1)) => Some(C444),
                    Some((2, 1)) => Some(C422),
                    Some((2, 2)) => Some(C420),
                    Some((1, 2)) => Some(C440),
                    Some((4, 1)) => Some(C411),
                    _ => None,
                }
            }
            _ => None,
        };
        let named = p.len() == 3 && (p[0].id, p[1].id, p[2].id) == (b'R', b'G', b'B');
        let rgb = p.len() >= 3 && (d.adobe == Some(0) && !d.jfif || named);
        let mut chroma = direct.unwrap_or(if p.len() < 3 { Mono } else { C444 });
        let plane = |c: &Component, chroma: color::Chroma, first: bool, out: &mut Vec<u8>| {
            let stride = 8 * c.row * bytes;
            if direct.is_some() {
                let (dx, dy) = if first {
                    (1, 1)
                } else {
                    chroma.factors().unwrap_or((1, 1))
                };
                for row in c.samples.chunks(stride).take(h.div_ceil(dy)) {
                    out.extend_from_slice(&row[..w.div_ceil(dx) * bytes])
                }
            } else {
                for y in 0..h {
                    let row = &c.samples[y * c.y / self.y * stride..][..stride];
                    for x in 0..w {
                        let at = x * c.x / self.x * bytes;
                        out.extend_from_slice(&row[at..at + bytes])
                    }
                }
            }
        };
        let mut planes = Vec::with_capacity(w * h * 3 * bytes);
        let order: &[usize] = match (chroma, rgb) {
            (Mono, _) => &[0],
            // Planes are in the order green, blue and red.
            (C444, true) => &[1, 2, 0],
            _ => &[0, 1, 2],
        };
        for &i in order {
            plane(&p[i], chroma, i == 0, &mut planes)
        }
        if rgb && chroma == C444 {
            chroma = Rgb
        }
        // Four components are cyan, magenta, yellow and black, which Adobe
        // stores inverted, and the first three possibly as luma and chroma.
        if p.len() == 4 && self.depth == 8 {
            let mut black = vec![];
            plane(&p[3], C444, true, &mut black);
            if d.adobe != Some(2) {
                chroma = Rgb;
                if !rgb {
                    planes.rotate_left(w * h)
                }
            }
            for (i, plane) in planes.chunks_mut(w * h).enumerate() {
                for (v, &k) in plane.iter_mut().zip(&black) {
                    let (a, k) = (i32::from(*v), i32::from(k));
                    *v = match (d.adobe, i) {
                        (Some(2), 0) => (255 - a) * k * 257 >> 16,
                        (Some(2), _) => ((128 - a) * k * 257 >> 16) + 128,
                        (Some(_), _) => a * k * 257 >> 16,
                        (None, _) => (255 - a) * (255 - k) * 257 >> 16,
                    } as u8
                }
            }
        }
        Picture {
            w,
            h,
            planes,
            depth: self.depth,
            chroma,
            limited: d.limited,
            damaged: self.damaged,
            orientation: d.orientation,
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
impl Picture {
    // The size of every plane.
    fn sizes(&self) -> Vec<(usize, usize)> {
        let mut v = vec![(self.w, self.h)];
        if let Some((x, y)) = self.chroma.factors() {
            v.extend([(self.w.div_ceil(x), self.h.div_ceil(y)); 2])
        }
        v
    }
    // Build all planes from samples at positions of the old ones.
    fn map(
        &mut self,
        size: (usize, usize),
        chroma: color::Chroma,
        at: impl Fn((usize, usize), (usize, usize), usize, usize) -> (usize, usize),
    ) {
        let bytes = if self.depth == 8 { 1 } else { 2 };
        let old = std::mem::take(&mut self.planes);
        let sizes = self.sizes();
        (self.w, self.h) = size;
        self.chroma = chroma;
        let mut start = 0;
        for (from, to) in sizes.into_iter().zip(self.sizes()) {
            for y in 0..to.1 {
                for x in 0..to.0 {
                    let (x, y) = at(from, to, x, y);
                    let i = start + (y * from.0 + x) * bytes;
                    self.planes.extend_from_slice(&old[i..i + bytes])
                }
            }
            start += from.0 * from.1 * bytes
        }
    }
    /// Cut or extend by up to a macroblock, or scale to any other size.
    fn fit(&mut self, w: usize, h: usize) {
        if (self.w, self.h) == (w, h) {
            return;
        }
        let near = self.w.abs_diff(w) < 16 && self.h.abs_diff(h) < 16;
        self.map((w, h), self.chroma, |from, to, x, y| {
            if near {
                (x.min(from.0 - 1), y.min(from.1 - 1))
            } else {
                (x * from.0 / to.0, y * from.1 / to.1)
            }
        })
    }
    /// Turn the picture as its camera was held.
    pub(super) fn upright(&mut self) {
        use color::Chroma::*;
        let kind = std::mem::replace(&mut self.orientation, 1);
        if kind == 1 {
            return;
        }
        let turned = kind > 4;
        if turned && self.chroma == C411 {
            let (w, h) = (self.w, self.h);
            let bytes = if self.depth == 8 { 1 } else { 2 };
            let mut out = self.planes[..w * h * bytes].to_vec();
            for row in self.planes[w * h * bytes..].chunks(w.div_ceil(4) * bytes) {
                for x in 0..w {
                    out.extend_from_slice(&row[x / 4 * bytes..][..bytes])
                }
            }
            (self.planes, self.chroma) = (out, C444)
        }
        let (size, chroma) = if turned {
            let chroma = match self.chroma {
                C422 => C440,
                C440 => C422,
                c => c,
            };
            ((self.h, self.w), chroma)
        } else {
            ((self.w, self.h), self.chroma)
        };
        self.map(size, chroma, |(w, h), _, x, y| match kind {
            2 => (w - 1 - x, y),
            3 => (w - 1 - x, h - 1 - y),
            4 => (x, h - 1 - y),
            5 => (y, x),
            6 => (y, h - 1 - x),
            7 => (w - 1 - y, h - 1 - x),
            _ => (w - 1 - y, x),
        })
    }
    pub(super) fn show(&self, m: &mut Media) -> Option<()> {
        let signal = color::Signal {
            full: !self.limited || self.chroma == color::Chroma::Rgb,
            ..Default::default()
        };
        m.picture(&self.planes, self.depth, self.chroma, signal)
    }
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
mod tests {
    use super::*;
    fn fixture(text: &str) -> Vec<u8> {
        let (mut out, mut bits, mut n) = (vec![], 0u32, 0);
        for c in text.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => continue,
            };
            bits = bits << 6 | u32::from(v);
            n += 6;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8)
            }
        }
        out
    }
    // The same coefficients in several scans, and with restart markers.
    #[test]
    fn progressive_scans_and_restarts() {
        let a = fixture(include_str!("../tests/fixtures/progressive.jpg.b64"));
        let b = fixture(include_str!("../tests/fixtures/restart.jpg.b64"));
        let p = decode(&a, 0).unwrap();
        let q = decode(&b, 0).unwrap();
        assert_eq!((p.w, p.h, p.chroma), (40, 24, color::Chroma::C420));
        assert!(!p.damaged && !q.damaged);
        assert_eq!(p.planes, q.planes);
        // Two images follow each other for the fields of a frame.
        let pair = decode(&[&b[..], &b[..]].concat(), 48).unwrap();
        assert_eq!((pair.w, pair.h), (40, 48));
        assert_eq!(pair.planes[40..80], q.planes[..40]);
        for (data, good) in [(&a, &p), (&b, &q)] {
            for n in 0..data.len() - 2 {
                // Files which were cut off show the part they have.
                if let Some(cut) = decode(&data[..n], 0) {
                    assert_eq!(cut.planes.len(), good.planes.len())
                }
            }
        }
        // One lost interval leaves the others alone.
        let at = marker(&b, b.windows(2).position(|w| w == [255, 0xd0]).unwrap()).unwrap();
        let next = b.windows(2).position(|w| w == [255, 0xd1]).unwrap();
        let lost = decode(&[&b[..at], &b[next..]].concat(), 0).unwrap();
        assert!(lost.damaged);
        for y in 16..24 {
            let row = 40 * y + 16..40 * y + 40;
            assert_eq!(lost.planes[row.clone()], q.planes[row])
        }
    }
    #[test]
    fn upright_pictures() {
        let mut p = Picture {
            w: 3,
            h: 2,
            planes: vec![1, 2, 3, 4, 5, 6],
            depth: 8,
            chroma: color::Chroma::Mono,
            limited: false,
            damaged: false,
            orientation: 6,
        };
        p.upright();
        assert_eq!((p.w, p.h, &p.planes[..]), (2, 3, &[4, 1, 5, 2, 6, 3][..]));
        p.orientation = 8;
        p.upright();
        assert_eq!((p.w, p.h, &p.planes[..]), (3, 2, &[1, 2, 3, 4, 5, 6][..]));
        assert_eq!(
            orientation(b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0"),
            Some(6)
        );
    }
}
