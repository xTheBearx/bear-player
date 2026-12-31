//! Apple ProRes after SMPTE RDD 36: the 4:2:2 profiles with ten bits and
//! 4:4:4 with twelve. Alpha is not used.
use super::{Band, Reader, Shape, Strip, crew, dct, each};
use crate::{Media, color::Chroma, demux::number};
/// Order of the coefficients in a block, for whole pictures and for fields.
const SCANS: [[u8; 64]; 2] = [
    [
        0, 1, 8, 9, 2, 3, 10, 11, 16, 17, 24, 25, 18, 19, 26, 27, 4, 5, 12, 20, 13, 6, 7, 14, 21,
        28, 29, 22, 15, 23, 30, 31, 32, 33, 40, 48, 41, 34, 35, 42, 49, 56, 57, 50, 43, 36, 37, 44,
        51, 58, 59, 52, 45, 38, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ],
    [
        0, 8, 1, 9, 16, 24, 17, 25, 2, 10, 3, 11, 18, 26, 19, 27, 32, 40, 33, 34, 41, 48, 56, 49,
        42, 35, 43, 50, 57, 58, 51, 59, 4, 12, 5, 6, 13, 20, 28, 21, 14, 7, 15, 22, 29, 36, 44, 37,
        30, 23, 31, 38, 45, 52, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
    ],
];
/// What the header of a frame says.
pub(crate) struct Frame<'a> {
    pub w: usize,
    pub h: usize,
    pub full: bool,
    /// Zero for whole pictures, else which field comes first: one for the
    /// upper one, two for the lower one.
    pub interlaced: u8,
    /// Primaries, transfer and matrix.
    pub colours: [u8; 3],
    pub alpha: u8,
    /// Four letters of the encoder's maker.
    pub vendor: [u8; 4],
    /// Weights of luma and colour.
    weights: [[u8; 64]; 2],
    pictures: &'a [u8],
}

fn matrices(h: &[u8]) -> Option<[[u8; 64]; 2]> {
    let mut tables = h[20..].as_chunks::<64>().0.iter();
    let mut table = |bit: u8| {
        if h[19] & bit != 0 {
            tables.next().copied().map(Some)
        } else {
            Some(None)
        }
    };
    let luma = table(2)?.unwrap_or([4; 64]);
    let colour = table(1)?.unwrap_or(luma);
    Some([luma, colour])
}
/// Read the header. Matroska leaves out the size and name in front of it.
pub(crate) fn header(b: &[u8]) -> Option<Frame<'_>> {
    let b = if b.get(4..8) == Some(b"icpf") {
        &b[8..]
    } else {
        b
    };
    let size = number(b.get(..2)?) as usize;
    let h = b.get(..size).filter(|h| h.len() >= 20 && h[3] < 2)?;
    let format = h[12] >> 6;
    if format < 2 {
        return None;
    }
    Some(Frame {
        w: number(&h[8..10]) as usize,
        h: number(&h[10..12]) as usize,
        full: format == 3,
        interlaced: match h[12] >> 2 & 3 {
            3 => return None,
            v => v,
        },
        colours: [h[14], h[15], h[16]],
        alpha: h[17] & 15,
        vendor: h[4..8].try_into().ok()?,
        weights: matrices(h)?,
        pictures: &b[size..],
    })
}
/// One picture or field: the data of its slices and how rows are divided.
struct Slices<'a> {
    list: Vec<&'a [u8]>,
    /// First macroblock and width of each slice in a row.
    row: Vec<(usize, usize)>,
}
/// The slices of a picture and what follows it. Those that are cut off or
/// absent are empty.
fn slices(b: &[u8], columns: usize, rows: usize) -> Option<(Slices<'_>, &[u8])> {
    let head = (b.first()? >> 3) as usize;
    let size = number(b.get(1..5)?) as usize;
    let most = 1usize << (b.get(7)? >> 4 & 3);
    if head < 8 {
        return None;
    }
    // Slices become narrower at the end of a row.
    let mut row = vec![];
    let (mut at, mut width) = (0, most);
    while at < columns {
        while width > columns - at {
            width /= 2
        }
        row.push((at, width));
        at += width
    }
    let count = row.len() * rows;
    let sizes = b.get(head..head + 2 * count)?;
    let end = size.min(b.len());
    let mut at = head + 2 * count;
    let list = sizes.as_chunks::<2>().0.iter().map(|&n| {
        let start = at;
        at += u16::from_be_bytes(n) as usize;
        b.get(start..at.min(end)).unwrap_or_default()
    });
    let list = list.collect();
    Some((Slices { list, row }, b.get(size..).unwrap_or_default()))
}
/// A code word: Golomb-Rice for small values and exponential Golomb beyond.
/// The book holds the orders of both and the length at which they change.
#[inline(always)]
fn code(word: u64, book: u8) -> (u32, u32) {
    let (rice, order, change) = (book as u32 >> 5, book as u32 >> 2 & 7, book as u32 & 3);
    let zeros = word.leading_zeros();
    if zeros > change {
        let n = (order + 2 * zeros - change).min(56);
        let v = (word >> (64 - n)) as u32;
        let base = ((change + 1) << rice).wrapping_sub(1 << order);
        return (v.wrapping_add(base), n);
    }
    let n = zeros + 1 + rice;
    let low = (word << (zeros + 1) >> 1 >> (63 - rice)) as u32;
    (zeros << rice | low, n)
}
const FIRST: u8 = 0xb8;
const DC: [u8; 7] = [0x04, 0x28, 0x28, 0x4d, 0x4d, 0x70, 0x70];
const RUN: [u8; 16] = [
    0x06, 0x06, 0x05, 0x05, 0x04, 0x29, 0x29, 0x29, 0x29, 0x28, 0x28, 0x28, 0x28, 0x28, 0x28, 0x4c,
];
const LEVEL: [u8; 10] = [0x04, 0x0a, 0x05, 0x06, 0x04, 0x28, 0x28, 0x28, 0x28, 0x4c];
/// Buffers of a thread.
struct Work {
    band: Band,
    blocks: Vec<dct::Block>,
}

fn direct(b: &mut Reader, blocks: &mut [dct::Block], weight: i32) -> Option<()> {
    let half = |v: u32| (v >> 1) as i32 ^ -(v as i32 & 1);
    let (v, n) = code(b.window(), FIRST);
    b.pos += n as usize;
    let mut dc = half(v);
    blocks[0][0] = dc.wrapping_mul(weight) as i16;
    let (mut last, mut sign) = (5, 0);
    for block in &mut blocks[1..] {
        let (v, n) = code(b.window(), DC[last.min(6) as usize]);
        b.pos += n as usize;
        // The sign is relative to that of the difference before.
        sign = if v == 0 { 0 } else { sign ^ -(v as i32 & 1) };
        let change = (v.div_ceil(2) as i32 ^ sign).wrapping_sub(sign);
        dc = dc.wrapping_add(change);
        block[0] = dc.wrapping_mul(weight) as i16;
        last = v
    }
    if b.left() == 0 && b.pos > b.data.len() * 8 {
        return None;
    }
    Some(())
}
fn amplitude(b: &mut Reader, level: u32) -> Option<(u32, i32)> {
    let word = b.window();
    let (l, n) = code(word, LEVEL[level.min(9) as usize]);
    let sign = (word << n) as i64 >> 63;
    b.pos += n as usize + 1;
    if b.pos > b.data.len() * 8 {
        return None;
    }
    Some((l.wrapping_add(1), sign as i32))
}
/// Coefficients of all blocks of a component in a slice. Values of the same
/// frequency stand together.
fn coefficients(
    data: &[u8],
    blocks: &mut [dct::Block],
    weights: &[i32; 64],
    scan: &[u8; 64],
) -> Option<()> {
    let mut b = Reader::new(data);
    direct(&mut b, blocks, weights[0])?;
    // Blocks are a power of two: position in the scan above, block below.
    let count = blocks.len();
    let mut at = count - 1;
    let (mut run, mut level) = (4, 2);
    loop {
        let word = b.window();
        if word >> 32 == 0 && b.left() < 32 || b.left() == 0 {
            return Some(());
        }
        let (r, n) = code(word, RUN[run.min(15) as usize]);
        b.pos += n as usize;
        at += r as usize + 1;
        if at >= count * 64 {
            return None;
        }
        let (value, sign) = amplitude(&mut b, level)?;
        (run, level) = (r, value);
        let k = at >> count.trailing_zeros();
        let v = (level as i32 ^ sign).wrapping_sub(sign);
        blocks[at & (count - 1)][scan[k] as usize] = v.wrapping_mul(weights[k]) as i16
    }
}
struct Picture<'a> {
    frame: &'a Frame<'a>,
    twelve: bool,
    /// Scan with rows and columns exchanged.
    scan: [u8; 64],
}

fn planes(data: &[u8]) -> Option<(i32, [&[u8]; 3])> {
    let head = (data.first()? >> 3) as usize;
    let word = |i: usize| data.get(i..i + 2).map(|b| number(b) as usize);
    let scale = match *data.get(1)? as i32 {
        v @ 129.. => (v.min(224) - 96) * 4,
        v => v.max(1),
    };
    let (y, u) = (word(2)?, word(4)?);
    let body = data.get(head..).filter(|_| head >= 6)?;
    let v = if head > 7 {
        word(6)?
    } else {
        body.len().checked_sub(y + u)?
    };
    let parts = [
        body.get(..y)?,
        body.get(y..y + u)?,
        body.get(y + u..y + u + v)?,
    ];

    Some((scale, parts))
}
impl Picture<'_> {
    /// Decode one slice into a band.
    fn slice(&self, work: &mut Work, data: &[u8], first: usize, width: usize) -> Option<()> {
        let (scale, parts) = planes(data)?;
        let grey = parts[1].is_empty() && parts[2].is_empty();
        for (c, part) in parts.into_iter().enumerate() {
            let across = if c == 0 || self.frame.full { 2 } else { 1 };
            let stride = work.band.stride(c);
            let plane = &mut work.band.planes[c];
            let start = first * 8 * across;
            if c > 0 && grey {
                // Without any colour. Encoders of grey pictures do this.
                let grey = if self.twelve { 511 * 4 } else { 511 };
                for line in plane.chunks_mut(stride) {
                    line[start..start + width * 8 * across].fill(grey)
                }
                continue;
            }

            let blocks = &mut work.blocks[..width * 2 * across];
            blocks.fill([0; 64]);
            coefficients(part, blocks, &self.weights(c, scale), &self.scan)?;
            self.paint(blocks, (across, c), (plane, stride, start));
        }
        Some(())
    }
    fn weights(&self, c: usize, scale: i32) -> [i32; 64] {
        let table = &self.frame.weights[c.min(1)];
        std::array::from_fn(|k| {
            let at = self.scan[k] as usize;
            table[at % 8 * 8 + at / 8] as i32 * scale
        })
    }
    fn paint(
        &self,
        blocks: &[dct::Block],
        (across, c): (usize, usize),
        (plane, stride, start): (&mut [u16], usize, usize),
    ) {
        for (i, block) in blocks.iter().enumerate() {
            // Luma goes along the lines of a macroblock, colour down.
            let (x, y) = match (across, c) {
                (1, _) => (i / 2, i % 2),
                (_, 0) => (i / 4 * 2 + i % 2, i / 2 % 2),
                _ => (i / 4 * 2 + i / 2 % 2, i % 2),
            };
            let out = &mut plane[y * 8 * stride + start + x * 8..];
            let plain = block[1..].iter().all(|&v| v == 0);
            match (self.twelve, plain) {
                (false, true) => {
                    dct::flat::<{ dct::SHIFTED }>(block[0], 8192, (out, stride), (4, 1019))
                }
                (false, _) => dct::store::<{ dct::SHIFTED }>(block, 8192, out, stride, 4, 1019),
                (_, true) => dct::flat::<{ dct::TWELVE }>(block[0], 8192, (out, stride), (4, 4091)),
                _ => dct::store::<{ dct::TWELVE }>(block, 8192, out, stride, 4, 4091),
            }
        }
    }

    fn strip(&self, work: &mut Work, mut strip: Strip, pictures: &[Slices], lines: usize) -> usize {
        let f = self.frame;
        let field = f.interlaced > 0;
        let mut bad = 0;
        for (i, p) in pictures.iter().enumerate() {
            let line = if field {
                i ^ usize::from(f.interlaced == 2)
            } else {
                0
            };
            let count = p.row.len();
            let list = p.list[strip.row * count..][..count].iter();
            for (data, &(first, width)) in list.zip(&p.row) {
                // A damaged slice keeps what the last picture shows.
                if self.slice(work, data, first, width).is_some() {
                    let x = first * 16..(first + width) * 16;
                    strip.put(&work.band, x, line, lines / 16)
                } else {
                    bad += 1;
                }
            }
        }
        bad
    }

    fn slices(&self, columns: usize, lines: usize) -> Option<Vec<Slices<'_>>> {
        let f = self.frame;
        let rows = f.h.div_ceil(lines);
        let (first, rest) = slices(f.pictures, columns, rows)?;
        let mut pictures = vec![first];
        if f.interlaced > 0 {
            pictures.extend(slices(rest, columns, rows).map(|s| s.0))
        }

        Some(pictures)
    }
    fn decode(&self, shape: Shape, out: &mut [u8], recovery: bool) -> Option<bool> {
        let f = self.frame;
        let field = f.interlaced > 0;
        let columns = f.w.div_ceil(16);
        let lines = if field { 32 } else { 16 };
        let pictures = self.slices(columns, lines)?;
        let whole = pictures.len() == 1 + usize::from(field);
        let state = || Work {
            band: Band::new(columns, f.full),
            blocks: vec![[0; 64]; 32],
        };
        let bad = std::sync::atomic::AtomicUsize::new(0);

        let work = |work: &mut Work, strip: Strip| {
            let lost = self.strip(work, strip, &pictures, lines);
            if lost > 0 {
                bad.fetch_add(lost, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let strips = shape.strips(out, lines);
        each(strips, crew(f.w * f.h), state, work);
        let bad = bad.into_inner();
        let all: usize = pictures.iter().map(|p| p.list.len()).sum();
        if (bad > 0 || !whole) && !recovery || bad == all {
            return None;
        }
        Some(bad > 0)
    }
}
impl Frame<'_> {
    fn signal(&self, mut signal: super::Signal) -> super::Signal {
        // Values 0 and 2 leave it to the container.
        for (to, v) in [
            &mut signal.primaries,
            &mut signal.transfer,
            &mut signal.matrix,
        ]
        .into_iter()
        .zip(self.colours)
        {
            if !matches!(v, 0 | 2) {
                *to = v as usize
            }
        }
        signal.full = false;

        signal
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    /// Twelve bits, which only the name of the format tells.
    pub twelve: Option<bool>,
    out: Vec<u8>,
    shape: Shape,
}
impl Decoder {
    /// The four letters of the format decide the depth. Without them it
    /// follows from the sampling.
    pub fn new(name: &[u8]) -> Self {
        Self {
            twelve: name.starts_with(b"ap").then_some(name.starts_with(b"ap4")),
            ..Default::default()
        }
    }
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let f = header(data)?;
        let shape = Shape {
            w: f.w,
            h: f.h,
            full: f.full,
            bytes: 2,
        }
        .valid()?;
        if shape != self.shape {
            self.shape = shape;
            self.out = vec![0; shape.len()]
        }
        let twelve = self.twelve.unwrap_or(f.full);
        let field = f.interlaced > 0;
        let scan = SCANS[usize::from(field)].map(|v| v % 8 * 8 + v / 8);
        let picture = Picture {
            frame: &f,
            twelve,
            scan,
        };

        let bad = picture.decode(shape, &mut self.out, m.recovery)?;
        m.recovered += u64::from(bad);
        self.present(m, &f, twelve)
    }
    fn present(&self, m: &mut Media, f: &Frame, twelve: bool) -> Option<()> {
        m.first_field = match f.interlaced {
            0 => None,
            v => Some(v as usize - 1),
        };

        let signal = f.signal(m.signal);
        let chroma = if self.shape.full {
            Chroma::C444
        } else {
            Chroma::C422
        };
        let depth = if twelve { 12 } else { 10 };
        super::show(
            m,
            &self.out,
            (depth, chroma, signal),
            (self.shape.w, self.shape.h),
        )
    }
}
#[test]
fn code_words() {
    let read = |bits: &str, book| {
        let word = u64::from_str_radix(bits, 2).unwrap() << (64 - bits.len());
        code(word, book)
    };
    // Order one of both kinds, change after one zero.
    assert_eq!(read("1", 0x04), (0, 1));
    assert_eq!(read("010", 0x04), (1, 3));
    assert_eq!(read("00111", 0x04), (6, 5));
    // Rice order one: 1x, 01x, 001x and beyond.
    assert_eq!(read("11", 0x28), (1, 2));
    assert_eq!(read("0100", 0x28), (2, 4));
    for book in [FIRST].iter().chain(&DC).chain(&RUN).chain(&LEVEL) {
        for word in [1, 1 << 63, 1 << 30, 0x0123_4567_89ab_cdef] {
            assert!(code(word, *book).1 <= 64)
        }
        assert!(code(0, *book).1 <= 64);
    }
}

#[test]
fn custom_matrices_must_match_header_length() {
    let mut b = [0; 84];
    b[1] = 84;
    b[12] = 0x80;
    b[19] = 2;
    b[20..].fill(13);
    assert_eq!(header(&b).unwrap().weights, [[13; 64]; 2]);
    b[19] = 3;
    assert!(header(&b).is_none());
    b[19] = 1;
    assert_eq!(header(&b).unwrap().weights, [[4; 64], [13; 64]]);
}

#[test]
fn slice_lengths_and_quantiser_are_checked() {
    let data = [48, 129, 0, 1, 0, 2, 1, 2, 3, 4];
    let (scale, parts) = planes(&data).unwrap();
    assert_eq!(scale, 132);
    assert_eq!(parts, [&[1][..], &[2, 3][..], &[4][..]]);
    assert!(planes(&data[..8]).is_none());
}
