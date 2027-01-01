//! VC-3 after SMPTE ST 2019-1, known as Avid DNxHD and DNxHR.
use super::{Band, Reader, Shape, Strip, crew, dct, each};
use crate::{Media, color::Chroma, demux::number};
use std::sync::{
    LazyLock,
    atomic::{AtomicUsize, Ordering},
};

mod books;
use books::TABLES;

mod header;
pub(crate) use header::{Head, header, name};
/// Precision of the coefficients: bits which extend a level, rounding and
/// shift of the scaled level, and extra bits of the first coefficient.
#[derive(Clone, Copy)]
struct Precision {
    more: u32,
    round: i32,
    shift: u32,
    first: u32,
}
/// A picture or one field of it.
struct Unit<'a> {
    head: Head,
    /// Places of the rows and all data.
    starts: Vec<usize>,
    data: &'a [u8],
    precision: Precision,
}
struct Work {
    band: Band,
    scales: [[i32; 64]; 2],
    scale: usize,
}
impl<'a> Unit<'a> {
    fn new(b: &'a [u8]) -> Option<Self> {
        let head = header(b)?;
        let table = b.get(0x170..0x170 + head.rows * 4)?;
        let precision = |more, round, shift, first| Precision {
            more,
            round,
            shift,
            first,
        };
        Some(Self {
            starts: table
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| number(v) as usize)
                .collect(),
            data: b.get(head.body..)?,
            precision: match (head.depth, head.full) {
                (8, _) => precision(4, 32, 6, 0),
                (10, false) if head.id != 1271 => precision(6, 8, 4, 0),
                (10, _) => precision(6, 32, 6, 0),
                (_, false) => precision(6, 8, 4, 2),
                _ => precision(6, 32, 4, 2),
            },
            head,
        })
    }
    /// Whether the planes hold green, blue and red.
    fn rgb(&self) -> bool {
        let first = self.starts.first().and_then(|&i| self.data.get(i + 1));
        self.head.rgb && first.is_some_and(|v| v & 16 == 0)
    }

    #[inline(always)]
    fn difference(&self, b: &mut Reader, last: &mut i32) -> Option<i16> {
        let p = self.precision;
        let t = &*TABLES;
        let word = b.window();
        let (n, used) = t.dc[self.head.kind.dc].read(word);
        if n > 16 {
            return None;
        }
        b.pos += used as usize + n as usize;
        if n > 0 {
            // Small values stand for negative ones.
            let v = (word << used >> (64 - n)) as i32;
            let v = if v >> (n - 1) == 0 {
                v + 1 - (1 << n)
            } else {
                v
            };
            *last = last.wrapping_add(v << p.first)
        }
        Some(*last as i16)
    }

    #[inline(always)]
    fn level(&self, symbol: u16, mut word: u64, used: u32) -> (i32, i32, u32, usize) {
        let p = self.precision;
        let run = &TABLES.run[self.head.kind.run];
        let mut i = 0;
        word <<= used;
        let sign = word as i64 >> 63;
        word <<= 1;
        let mut used = used + 1;
        let mut level = (symbol >> 2) as i32;
        if symbol & 1 != 0 {
            level += ((word >> (64 - p.more)) as i32) << 7;
            word <<= p.more;
            used += p.more
        }
        if symbol & 2 != 0 {
            let (r, n) = run.read(word);
            i += r as usize;
            used += n
        }

        (level, sign as i32, used, i)
    }

    #[inline(always)]
    fn coefficient(&self, b: &mut Reader) -> Option<Option<(i32, i32, usize)>> {
        let ac = &TABLES.ac[self.head.kind.ac];
        let word = b.window();
        let (symbol, used) = ac.read(word);
        if symbol == 0 {
            b.pos += used as usize;
            return Some(None);
        }
        if symbol == u16::MAX {
            return None;
        }

        let (level, sign, used, skip) = self.level(symbol, word, used);

        b.pos += used as usize;
        Some(Some((level, sign, skip + 1)))
    }
    /// Decode one block. Returns whether it has more than one value.
    #[inline(always)]
    fn block(
        &self,
        b: &mut Reader,
        (scale, weights): (&[i32; 64], &[u8; 64]),
        last: &mut i32,
        out: &mut dct::Block,
    ) -> Option<bool> {
        let p = self.precision;
        out[0] = self.difference(b, last)?;
        let mut i = 0;
        while let Some((level, sign, advance)) = self.coefficient(b)? {
            i += advance;
            if i > 63 {
                return None;
            }
            let mut v = level * scale[i] + (scale[i] >> 1);
            if p.round < 32 || weights[i] != 32 {
                v += p.round
            }
            let v = v >> p.shift;
            let at = dct::ZIGZAG[i];
            out[(at % 8 * 8 + at / 8) as usize] = ((v ^ sign) - sign) as i16
        }
        Some(i > 0)
    }

    fn quantiser(&self, b: &mut Reader, work: &mut Work, weights: [&[u8; 64]; 2]) -> Option<bool> {
        let h = &self.head;
        let word = b.window();
        let apart = h.mixed && word >> 63 != 0;
        // All macroblocks use the same colours.
        if h.rgb && (word >> 52 & 1 == 0) != self.rgb() {
            return None;
        }
        let scale = (word << usize::from(h.mixed) >> (53 + usize::from(h.mixed))) as usize;
        b.pos += 12;
        if scale != work.scale {
            work.scale = scale;
            for (s, w) in work.scales.iter_mut().zip(weights) {
                *s = w.map(|w| w as i32 * scale as i32)
            }
        }
        Some(apart)
    }
    fn position(&self, n: usize) -> (usize, usize, usize) {
        // Pairs of luma alternate with colour.
        if self.head.full {
            (n / 2 % 3, n % 2, n / 6)
        } else if n & 2 != 0 {
            (1 + n % 2, 0, n / 4)
        } else {
            (0, n % 2, n / 4)
        }
    }
    fn paint(
        &self,
        band: &mut Band,
        (x, apart): (usize, bool),
        (c, column, line): (usize, usize, usize),
        (block, some): (&dct::Block, bool),
    ) {
        let h = &self.head;
        let columns = h.w.div_ceil(16);
        let c = if self.rgb() { [2, 0, 1][c] } else { c };
        let stride = band.stride(c);
        let left = x * (stride / columns) + column * 8;
        let (top, step) = if apart { (line, 2) } else { (line * 8, 1) };
        let out = &mut band.planes[c][top * stride + left..];
        let (step, high) = (step * stride, (1 << h.depth) - 1);
        match (h.depth, some) {
            (8, true) => dct::store::<{ dct::EIGHT }>(block, 0, out, step, 0, high),
            (8, _) => dct::flat::<{ dct::EIGHT }>(block[0], 0, (out, step), (0, high)),
            (10, true) => dct::store::<{ dct::TEN }>(block, 0, out, step, 0, high),
            (10, _) => dct::flat::<{ dct::TEN }>(block[0], 0, (out, step), (0, high)),
            (_, true) => dct::store::<{ dct::TWELVE }>(block, 0, out, step, 0, high),
            _ => dct::flat::<{ dct::TWELVE }>(block[0], 0, (out, step), (0, high)),
        }
    }
    /// Decode a row of macroblocks into the band.
    fn row(&self, work: &mut Work, row: usize) -> Option<()> {
        let h = &self.head;
        let mut b = Reader::new(self.data.get(*self.starts.get(row)?..)?);
        let mut last = [1 << (h.depth + 2); 3];
        let weights = h.kind.weights.map(|w| &TABLES.weights[w]);
        let count = if h.full { 12 } else { 8 };
        let columns = h.w.div_ceil(16);
        for x in 0..columns {
            let apart = self.quantiser(&mut b, work, weights)?;
            for n in 0..count {
                let pos = self.position(n);
                let c = pos.0;
                let table = c.min(1);
                let mut block = [0; 64];
                let some = self.block(
                    &mut b,
                    (&work.scales[table], weights[table]),
                    &mut last[c],
                    &mut block,
                )?;

                self.paint(&mut work.band, (x, apart), pos, (&block, some))
            }
            if b.pos > b.data.len() * 8 {
                return None;
            }
        }
        Some(())
    }

    fn units(self, data: &'a [u8]) -> Vec<Self> {
        let h = &self.head;
        let second = if h.interlaced {
            let size = h.size / 2;
            data.get(size..).and_then(Self::new).filter(|u| {
                let other = &u.head;
                (other.w, other.h, other.depth, other.full) == (h.w, h.h, h.depth, h.full)
            })
        } else {
            None
        };
        let mut units = vec![self];
        units.extend(second);
        units
    }
}
#[derive(Default)]
pub(crate) struct Decoder {
    out: Vec<u8>,
    shape: Shape,
}
impl Decoder {
    pub fn picture(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let first = Unit::new(data)?;
        let h = &first.head;
        let shape = Shape {
            w: h.w,
            h: h.h,
            full: h.full,
            bytes: if h.depth == 8 { 1 } else { 2 },
        }
        .valid()?;
        if shape != self.shape {
            self.shape = shape;
            self.out = vec![0; shape.len()]
        }

        let units = first.units(data);
        let bad = self.decode(&units);
        let whole = units.len() == 1 + usize::from(units[0].head.interlaced);
        let all: usize = units.iter().map(|u| u.head.rows).sum();
        if (bad > 0 || !whole) && !m.recovery || bad == all {
            return None;
        }
        m.recovered += u64::from(bad > 0);

        self.present(m, &units[0])
    }
    fn decode(&mut self, units: &[Unit]) -> usize {
        let shape = self.shape;
        let h = &units[0].head;
        let (interlaced, lower, full) = (h.interlaced, h.lower, h.full);
        let columns = h.w.div_ceil(16);
        let state = || Work {
            band: Band::new(columns, full),
            scales: [[0; 64]; 2],
            scale: usize::MAX,
        };
        let bad = AtomicUsize::new(0);
        let work = |work: &mut Work, mut strip: Strip| {
            for (i, unit) in units.iter().enumerate() {
                if strip.row >= unit.head.rows {
                    continue;
                }
                // A damaged row keeps what the last picture shows.
                if unit.row(work, strip.row).is_none() {
                    bad.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                let line = usize::from(interlaced && (i == 1) != lower);
                strip.put(&work.band, 0..shape.w, line, 1 + usize::from(interlaced))
            }
        };
        let strips = shape.strips(&mut self.out, if interlaced { 32 } else { 16 });
        each(strips, crew(shape.w * shape.h), state, work);

        bad.into_inner()
    }
    fn present(&self, m: &mut Media, first: &Unit) -> Option<()> {
        let h = &first.head;
        let shape = self.shape;
        let (depth, interlaced, lower) = (h.depth, h.interlaced, h.lower);
        let (full, rgb, matrix) = (h.full, first.rgb(), h.matrix);
        m.first_field = interlaced.then_some(usize::from(lower));
        let mut signal = m.signal;
        let chroma = match (full, rgb) {
            (false, _) => Chroma::C422,
            (_, false) => Chroma::C444,
            _ => Chroma::Rgb,
        };
        if matches!(signal.matrix, 0 | 2) {
            signal.matrix = matrix
        }
        super::show(m, &self.out, (depth, chroma, signal), (shape.w, shape.h))
    }
}
