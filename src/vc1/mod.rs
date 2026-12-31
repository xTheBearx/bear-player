// VC-1: Simple, Main and Advanced profiles of SMPTE ST 421, with progressive
// pictures, interlaced frames and field pairs. Books 91..=122 hold the
// numeric assignments shared with WMV1 and WMV2.
use super::{Bits, FROM_LEFT, FROM_TOP, INTER, SCAN};
use crate::{Media, bits::Lookup, color::Chroma};
use std::sync::{Arc, LazyLock};

mod frame;
mod interpolate;
mod params;
mod picture;
mod planes;
mod reconstruct;
use planes::bitplane;
#[cfg(test)]
use planes::tile;
use reconstruct::inverse;
type Light = [Option<(i32, i32)>; 2];
mod field;
mod field_vectors;
mod filter;
mod inter;
mod interlaced;
mod prediction;
mod residual;
mod tables;
use tables::*;
mod index;
pub(crate) use index::{Indexed, decode, probe};
mod headers;
#[cfg(test)]
mod tests;

type Vector = [i32; 2];
struct Codes {
    books: Vec<Lookup>,
    field_one: Vec<Lookup>,
    field_mixed: Vec<Lookup>,
    pattern: Vec<Lookup>,
    quad: Vec<Lookup>,
    pair: Vec<Lookup>,
    one: Vec<Lookup>,
    four: Vec<Lookup>,
    single: Vec<Lookup>,
    double: Vec<Lookup>,
    first: Vec<Lookup>,
    next: Vec<Lookup>,
    parts: Vec<Lookup>,
}
fn lookups<const N: usize>(tables: &'static [[u32; N]]) -> Vec<Lookup> {
    tables.iter().map(|t| Lookup::codes(t)).collect()
}
static CODES: LazyLock<Codes> = LazyLock::new(|| Codes {
    books: (91..=122).map(Lookup::book).collect(),
    field_one: lookups(&FIELD_ONE),
    field_mixed: lookups(&FIELD_MIXED),
    pattern: lookups(&INTER_CBP),
    quad: lookups(&QUAD_MASK),
    pair: lookups(&PAIR_MASK),
    one: lookups(&INTER_ONE),
    four: lookups(&INTER_FOUR),
    single: lookups(&IMV),
    double: lookups(&FIELD_MV),
    first: lookups(&FIRST_SHAPE),
    next: lookups(&NEXT_SHAPE),
    parts: lookups(&PARTS),
});
fn book(b: &mut Bits, n: usize) -> Option<usize> {
    CODES.books[n - 91].read(b)
}
// The codes 0, 10 and 11, as well as unary numbers up to a limit.
fn table(b: &mut Bits) -> Option<usize> {
    unary(b, true, 2)
}
fn unary(b: &mut Bits, more: bool, limit: usize) -> Option<usize> {
    let mut n = 0;
    while n < limit && b.flag()? == more {
        n += 1
    }
    Some(n)
}
// ST 421 sections 7.1.1.31 and 7.1.3.4. Boundary bits run clockwise
// from the left. Only the two all-macroblock profiles consume MQDIFF.
#[derive(Clone, Copy)]
enum QuantMap {
    Implicit(usize),
    Fixed,
    Boundary(usize, usize),
    Binary(usize),
    Explicit,
}
impl QuantMap {
    fn read(b: &mut Bits, mode: usize, q: usize) -> Option<Self> {
        let edges = match mode {
            0 => return Some(Self::Fixed),
            1 if !b.flag()? => return Some(Self::Fixed),
            1 => match b.get(2)? {
                0 => 15,
                1 => [3, 6, 12, 9][b.get(2)?],
                2 => 1 << b.get(2)?,
                _ if b.flag()? => 0,
                _ => return Some(Self::Explicit),
            },
            2 => return Some(Self::Implicit(Self::delta(b, q + 1)?)),
            _ => return None,
        };
        let alt = Self::delta(b, q + 1)?;
        Some(if edges == 0 {
            Self::Binary(alt)
        } else {
            Self::Boundary(edges, alt)
        })
    }
    fn delta(b: &mut Bits, base: usize) -> Option<usize> {
        let diff = b.get(3)?;
        let n = if diff == 7 { b.get(5)? } else { base + diff };
        (1..=31).contains(&n).then_some(n)
    }
    fn block(
        self,
        b: &mut Bits,
        q: usize,

        (x, y): (usize, usize),
        (w, h): (usize, usize),
    ) -> Option<usize> {
        match self {
            Self::Fixed => Some(q),
            Self::Binary(alt) => Some(if b.flag()? { alt } else { q }),
            Self::Explicit => Self::delta(b, q),

            Self::Implicit(alt) => Some(if Self::boundary(x, y, w, h) { alt } else { q }),
            Self::Boundary(mask, alt) => {
                let edges = (x == 0) as usize
                    | ((y == 0) as usize) << 1
                    | ((x + 1 == w) as usize) << 2
                    | ((y + 1 == h) as usize) << 3;
                Some(if edges & mask != 0 { alt } else { q })
            }
        }
    }

    fn boundary(x: usize, y: usize, w: usize, h: usize) -> bool {
        x == 0 || x + 1 == w || y == 0 || y + 1 == h
    }
}

fn scan(kind: usize, advanced: bool) -> &'static [usize] {
    match (kind, advanced) {
        (0, _) => &INTER,
        (1, false) => &[
            0, 1, 2, 8, 3, 9, 10, 16, 4, 11, 17, 24, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, false) => &[
            0, 4, 1, 8, 5, 12, 9, 2, 16, 6, 13, 20, 10, 24, 17, 14, 28, 21, 18, 3, 25, 29, 7, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        (1, true) => &[
            0, 8, 1, 16, 2, 9, 10, 3, 24, 17, 4, 11, 18, 12, 5, 19, 25, 13, 20, 26, 27, 6, 21, 28,
            14, 22, 29, 7, 30, 15, 23, 31,
        ],
        (2, true) => &[
            0, 1, 4, 2, 5, 8, 9, 12, 6, 16, 13, 10, 20, 3, 17, 14, 24, 7, 28, 21, 18, 25, 29, 22,
            11, 26, 15, 30, 19, 23, 27, 31,
        ],
        _ => &[0, 4, 8, 1, 5, 12, 9, 2, 6, 10, 13, 3, 7, 14, 11, 15],
    }
}

/// Sequence and entry point parameters.
#[derive(Clone, Copy, Default, PartialEq)]
struct Sequence {
    advanced: bool,
    w: usize,
    h: usize,
    largest: [usize; 2],
    post: bool,
    pulldown: bool,
    interlace: bool,
    counter: bool,
    segmented: bool,
    /// Leaky buckets, which entry points describe again.
    buckets: usize,
    fps: f64,
    pan: bool,
    refdist: bool,
    filter: bool,
    fast_uv: bool,
    extended: bool,
    extended_dmv: bool,
    dquant: usize,
    variable: bool,
    overlap: bool,
    quantizer: usize,
    interp: bool,
    /// Scales in eighths for luma and chroma of the output.
    maps: [Option<i32>; 2],
    // Main profile only.
    bframes: bool,
    range: bool,
    multires: bool,
    x8: bool,
}
/// A decoded picture and the motion that direct prediction refers to.
#[derive(Clone, Default)]
struct Frame {
    w: usize,
    h: usize,
    planes: [Vec<u8>; 3],
    strides: [usize; 3],
    /// What to show, where later changes to the samples only matter for
    /// prediction.
    shown: Option<[Vec<u8>; 3]>,
    interlaced: bool,
    reduced: bool,
    /// Vectors of the two fields of every macroblock.
    motion: Vec<[Vector; 2]>,
    /// For field pairs, vectors by parity and whether each refers to a
    /// field of the same parity.
    fields: [Vec<(Vector, bool)>; 2],
}
const I: usize = 1;
const P: usize = 2;
const B: usize = 3;
const BI: usize = 4;
#[derive(Clone, Default)]
struct Params {
    kind: usize,
    interlaced: bool,
    /// The types of both fields.
    pair: Option<[usize; 2]>,
    second: bool,
    bottom: bool,
    top_first: bool,
    skipped: bool,
    rounding: bool,
    reduced: bool,
    /// Halved width and height.
    small: [bool; 2],
    fraction: i32,
    distances: [usize; 2],
    q: usize,
    index: usize,
    half: bool,
    uniform: bool,
    quant: Option<QuantMap>,
    range: usize,
    extend: usize,
    cubic: bool,
    halfpel: bool,
    /// Macroblocks may have four vectors.
    mixed: bool,
    /// Two reference fields, or else the only one has the same parity.
    two: bool,
    same: bool,
    /// Field transform, forward or direct, or four vector flags.
    kinds: Option<Vec<bool>>,
    skips: Option<Vec<bool>>,
    ac: Option<Vec<bool>>,
    smooth: Option<Vec<bool>>,
    overlap: bool,
    selective: bool,
    modes: usize,
    vectors: usize,
    pattern: usize,
    twos: usize,
    fours: usize,
    fixed: Option<usize>,
    luma: usize,
    chroma: usize,
    dc: usize,
}
fn intensity(b: &mut Bits) -> Option<(i32, i32)> {
    let scale = b.get(6)? as i32;
    let shift = b.get(6)? as i32;
    Some((scale, if shift >= 32 { shift - 64 } else { shift }))
}
const B_SCALE: [i32; 21] = [
    128, 85, 170, 64, 192, 51, 102, 153, 204, 43, 215, 37, 74, 111, 148, 185, 222, 32, 96, 160, 224,
];
/// Decodes one picture after the other.
#[derive(Clone, Default)]
pub(crate) struct Decoder {
    s: Sequence,
    ready: bool,
    /// The older and the newer reference.
    refs: [Option<Arc<Frame>>; 2],
    last: Option<Arc<Frame>>,
    rounding: bool,
    refdist: usize,
    small: [bool; 2],
    /// Macroblocks which had to be concealed.
    pub(crate) concealed: usize,
}
use picture::units;
impl Decoder {
    /// Set up from the private data of a container: the four byte header of
    /// Simple and Main profile, which do not store the size of the picture,
    /// or the sequence header and entry point of Advanced profile.
    pub(crate) fn new(private: &[u8], w: usize, h: usize) -> Option<Self> {
        let mut d = Self::default();
        if private.windows(4).any(|v| v == [0, 0, 1, 15]) {
            let start = private.windows(3).position(|v| v == [0, 0, 1])?;
            for (kind, data) in units(&private[start..]) {
                d.header(kind, &data)?
            }
        } else {
            d.s = Sequence::wmv3(private)?;
            [d.s.w, d.s.h] = [w, h];
            d.ready = true
        }
        d.usable().then_some(d)
    }
    fn usable(&self) -> bool {
        self.ready && (1..=8192).contains(&self.s.w) && (1..=8192).contains(&self.s.h)
    }
    pub(crate) fn size(&self) -> (usize, usize) {
        (self.s.w, self.s.h)
    }
    /// Zero where the stream does not say.
    pub(crate) fn fps(&self) -> f64 {
        self.s.fps
    }
    fn header(&mut self, kind: u8, data: &[u8]) -> Option<()> {
        match kind {
            15 => {
                let s = Sequence::header(data)?;
                self.ready &= s.largest == self.s.largest;
                self.s = Sequence {
                    w: self.s.w,
                    h: self.s.h,
                    ..s
                };
            }
            14 if self.s.advanced => {
                let old = [self.s.w, self.s.h];
                self.s.entry(data)?;
                self.ready = true;
                if old != [self.s.w, self.s.h] {
                    self.reset()
                }
            }
            _ => (),
        }
        Some(())
    }
    /// Forget all pictures but not the parameters.
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
        self.last = None;
        self.refdist = 0;
    }
    /// 1 for intra, 2 for predicted and 3 for other pictures, which are never
    /// used as references. None for a packet which repeats a picture.
    pub(crate) fn kind(&self, data: &[u8]) -> Option<usize> {
        if !self.s.advanced {
            let mut b = Bits::new(data);
            b.skip(2 + usize::from(self.s.interp) + usize::from(self.s.range))?;
            return Some(if b.flag()? {
                2
            } else if !self.s.bframes || b.flag()? {
                1
            } else {
                3
            });
        }
        let at = data.windows(4).position(|v| v == [0, 0, 1, 13]);
        let mut b = Bits::new(&data[at.map_or(0, |i| i + 4)..]);
        // The sequence header may still follow in the same packet.
        let interlace = if let Some(p) = data.windows(4).position(|v| v == [0, 0, 1, 15]) {
            data.get(p + 9)? & 64 != 0
        } else {
            self.s.interlace
        };
        if interlace && b.flag()? && b.flag()? {
            return Some([1, 1, 2, 2, 3, 3, 3, 3][b.get(3)?]);
        }
        Some([2, 3, 1, 3, 2][unary(&mut b, true, 4)?])
    }
    /// Decode the picture of one packet, with any headers in front, and
    /// queue exactly this picture. Packets arrive in decoding order.
    pub(crate) fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let before = self.concealed;
        self.decode(data)?;
        m.recovered += u64::from(self.concealed > before);
        if m.w == 0 {
            let fps = if self.s.fps > 0. { self.s.fps } else { 25. };
            m.dimensions(self.s.w, self.s.h, fps)?
        }
        self.present(m)
    }
}
/// Quantizer, coefficient mask and AC prediction shared by intra blocks.
#[derive(Clone, Copy)]
struct Intra {
    q: usize,
    mask: usize,
    ac: bool,
}

/// What later intra blocks take from this one, before dequantization.
#[derive(Clone, Copy, Default)]
struct Cell {
    /// The quantizer, zero for other blocks.
    q: usize,
    dc: i32,
    /// The first column and the first row.
    edges: [[i32; 7]; 2],
}
/// What decides about the filtering of the edges of a block.
#[derive(Clone, Copy, Default)]
struct Edge {
    vector: [i16; 2],
    same: bool,
    coded: u8,
    split: u8,
}
/// Prediction of one macroblock with sixteen samples per line.
type Block = [[u8; 256]; 3];
struct View<'a> {
    data: &'a [u8],
    stride: usize,
    w: i32,
    h: i32,
    /// Lines beyond the border repeat those of the same field.
    paired: bool,
}
/// Pixels of a block: its first line and column, and line distance.
#[derive(Clone, Copy)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    step: usize,
}
struct Work<'a> {
    s: &'a Sequence,
    p: &'a Params,
    quant: QuantMap,
    mw: usize,
    mh: usize,
    /// First row of the slice.
    top: usize,
    refs: [Option<&'a Frame>; 2],
    pair: Option<&'a Frame>,
    /// Intra samples before smoothing, less 128.
    wide: [Vec<i16>; 3],
    cells: [Vec<Cell>; 3],
    coded: Vec<bool>,
    // Four entries for each macroblock, by direction.
    mv: [Vec<Vector>; 2],
    same: [Vec<Option<bool>>; 2],
    /// Intra blocks as a mask.
    intra: Vec<u8>,
    /// Macroblocks with separate vectors for both fields.
    paired: Vec<bool>,
    /// Macroblocks with a field transform.
    fields: Vec<bool>,
    splits: Vec<[u8; 6]>,
    edges: [Vec<Edge>; 3],
    motion: Vec<[Vector; 2]>,
    /// Bits of escaped levels and runs.
    escape: [usize; 2],
    /// Transform of the first block, which may choose it for all.
    shape: Option<(usize, bool)>,
    whole: Option<usize>,
    offset: usize,
    step: usize,
    frame: &'a mut Frame,
}
fn dc_step(q: usize) -> i32 {
    (match q {
        1 | 2 => 2 * q,
        3 | 4 => 8,
        _ => q / 2 + 6,
    }) as i32
}
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.clamp(b.min(c), b.max(c))
}
fn halve(v: i32) -> i32 {
    (v + i32::from(v & 3 == 3)) >> 1
}
fn wrap(v: i32, limit: i32) -> i32 {
    (v + limit).rem_euclid(2 * limit) - limit
}
