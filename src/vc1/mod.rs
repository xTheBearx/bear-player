// VC-1: Simple, Main and Advanced profiles of SMPTE ST 421, with progressive
// pictures, interlaced frames and field pairs. Books 91..=122 hold the
// numeric assignments shared with WMV1 and WMV2.
use super::{Bits, FROM_LEFT, FROM_TOP, INTER, SCAN};
use crate::{Media, bits::Lookup, color::Chroma};
use std::sync::{Arc, LazyLock};

mod field;
mod filter;
mod inter;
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
// The six-bit tile VLC was checked against all 64 equivalent RAW masks
// on a 3x2 macroblock picture. Two-set-bit masks occur in numeric order.
fn tile(b: &mut Bits) -> Option<u8> {
    const PAIRS: [u8; 15] = [3, 5, 6, 9, 10, 12, 17, 18, 20, 24, 33, 34, 36, 40, 48];
    if b.flag()? {
        return Some(0);
    }
    match b.get(3)? {
        0 => PAIRS.get(b.get(4)?).copied(),
        1 => match b.get(2)? {
            3 => Some(63),
            2 => {
                let i = b.get(3)?;
                if i >= 2 {
                    Some(63 ^ (1 << (i - 2)))
                } else if i == 0 {
                    Some(63 ^ PAIRS.get(b.get(4)?)?)
                } else {
                    None
                }
            }
            v => {
                let x = ((v << 4) | b.get(4)?) as u8;
                match x.count_ones() {
                    2 => Some(x | 32),
                    3 => Some(x),
                    _ => None,
                }
            }
        },
        code => Some(1 << (code - 2)),
    }
}

fn group(b: &mut Bits, flags: &mut [bool], start: usize, step: usize, count: usize) -> Option<()> {
    if b.flag()? {
        for i in 0..count {
            flags[start + i * step] ^= b.flag()?
        }
    }
    Some(())
}

// None denotes RAW coding, which stores the flags inside macroblocks.
fn bitplane(b: &mut Bits, mw: usize, mh: usize) -> Option<Option<Vec<bool>>> {
    let invert = b.flag()?;
    let (mode, diff) = match b.get(2)? {
        0 if b.flag()? => (2, true),
        0 if b.flag()? => (3, true),
        0 => return Some(None),
        1 => (b.get(1)?, false),
        n => (n, false),
    };
    let mut flags = vec![invert && !diff; mw * mh];
    match mode {
        0 => {
            for y in 0..mh {
                group(b, &mut flags, y * mw, 1, mw)?
            }
        }
        1 => {
            for x in 0..mw {
                group(b, &mut flags, x, mw, mh)?
            }
        }
        2 => {
            let first = flags.len() % 2;
            if first == 1 {
                flags[0] ^= b.flag()?
            }
            for pair in flags[first..].as_chunks_mut::<2>().0.iter_mut() {
                if b.flag()? {
                    if b.flag()? {
                        pair[0] ^= true;
                        pair[1] ^= true
                    } else {
                        pair[b.get(1)?] ^= true
                    }
                }
            }
        }
        _ => {
            let (tw, th) = if mh % 3 == 0 && mw % 3 != 0 {
                (2, 3)
            } else {
                (3, 2)
            };
            let (rx, ry) = (mw % tw, mh % th);
            for y in (ry..mh).step_by(th) {
                for x in (rx..mw).step_by(tw) {
                    let mask = tile(b)?;
                    for k in 0..6 {
                        flags[(y + k / tw) * mw + x + k % tw] ^= mask & (1 << k) != 0
                    }
                }
            }
            for x in 0..rx {
                group(b, &mut flags, x, mw, mh)?
            }
            if ry != 0 && mw > rx {
                group(b, &mut flags, rx, 1, mw - rx)?
            }
        }
    }
    if diff {
        for i in 0..flags.len() {
            let pred = if i == 0 {
                invert
            } else if i < mw {
                flags[i - 1]
            } else if i % mw == 0 {
                flags[i - mw]
            } else if flags[i - 1] == flags[i - mw] {
                flags[i - 1]
            } else {
                invert
            };
            flags[i] ^= pred;
        }
    }
    Some(Some(flags))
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
        x: usize,
        y: usize,
        w: usize,
        h: usize,
    ) -> Option<usize> {
        match self {
            Self::Fixed => Some(q),
            Self::Binary(alt) => Some(if b.flag()? { alt } else { q }),
            Self::Explicit => Self::delta(b, q),
            Self::Implicit(alt) => Some(if x == 0 || x + 1 == w || y == 0 || y + 1 == h {
                alt
            } else {
                q
            }),
            Self::Boundary(mask, alt) => {
                let edges = (x == 0) as usize
                    | ((y == 0) as usize) << 1
                    | ((x + 1 == w) as usize) << 2
                    | ((y + 1 == h) as usize) << 3;
                Some(if edges & mask != 0 { alt } else { q })
            }
        }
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

// ST 421, section 8.6. Test the third pair first. A successful
// gradient test enables its neighbours even if the correction rounds to zero.
fn smooth(p: &mut [u8], i: usize, d: usize, q: i32) -> bool {
    let gradient = |k: usize| {
        let at = |n: usize| p[k + n * d] as i32;
        (2 * (at(0) - at(3)) - 5 * (at(1) - at(2)) + 4) >> 3
    };
    let center = gradient(i - 2 * d);
    let side = gradient(i - 4 * d).abs().min(gradient(i).abs());
    let a = p[i - d] as i32;
    let b = p[i] as i32;
    let limit = (a - b) / 2;
    if center.abs() >= q || side >= center.abs() || limit == 0 {
        return false;
    }
    let correction = (5 * (side * center.signum() - center) / 8).clamp(limit.min(0), limit.max(0));
    p[i - d] = (a - correction) as u8;
    p[i] = (b + correction) as u8;
    true
}
// The edges of blocks of 8 by 8 in progressive pictures and fields come
// before those between transforms, section 8.6.2, first across lines.
fn filter_edges(
    p: &mut [u8],
    line: usize,
    (cols, rows): (usize, std::ops::Range<usize>),
    q: usize,
    blocks: &[Edge],
    all: bool,
) {
    for vertical in [false, true] {
        let (dx, dy, across, along) = if vertical {
            (1, 0, 1, line)
        } else {
            (0, 1, line, 1)
        };
        for inner in [false, true] {
            if inner && blocks.is_empty() {
                continue;
            }
            for y in rows.start + if inner { 0 } else { dy }..rows.end {
                for x in (if inner { 0 } else { dx })..cols {
                    for part in 0..2 {
                        if !blocks.is_empty() {
                            let i = y * cols + x;
                            let a = blocks[i];
                            if inner && a.split & (if vertical { 2 } else { 1 }) == 0 {
                                continue;
                            }
                            let b = if inner { a } else { blocks[i - dy * cols - dx] };
                            let low = part * (1 + dx);
                            let high = low + 1 + dy;
                            let (u, v) = if inner { (high, low) } else { (low, high) };
                            if (inner || !all)
                                && (a.vector, a.same) == (b.vector, b.same)
                                && a.coded & (1 << u) == 0
                                && b.coded & (1 << v) == 0
                            {
                                continue;
                            }
                        }
                        let base =
                            8 * (y * line + x) + 4 * (part * along + usize::from(inner) * across);
                        smooth_group(p, base, across, along, q)
                    }
                }
            }
        }
    }
}
fn smooth_group(p: &mut [u8], base: usize, across: usize, along: usize, q: usize) {
    if smooth(p, base + 2 * along, across, q as i32) {
        for i in [0, 1, 3] {
            smooth(p, base + i * along, across, q as i32);
        }
    }
}
// Figures 153 to 156 for interlaced frames. Horizontal edges join samples two
// lines apart. A field transform has no such edge inside a macroblock.
fn filter_fields(
    p: &mut [u8],
    w: usize,
    q: usize,
    fields: &[bool],
    splits: &[[u8; 6]],
    plane: usize,
    rows: std::ops::Range<usize>,
) {
    let mb = if plane == 0 { 16 } else { 8 };
    let shape = |x: usize, y: usize, parity: usize| {
        let k = y / mb * (w / mb) + x / mb;
        let field = plane == 0 && fields[k];
        let block = if plane > 0 {
            3 + plane
        } else {
            x / 8 % 2 + 2 * if field { parity } else { y / 8 % 2 }
        };
        (field, splits[k][block])
    };
    for y in (rows.start + 8..=rows.end.saturating_sub(8)).step_by(4) {
        for x in (0..w).step_by(4) {
            for parity in 0..2 {
                let (field, shape) = shape(x, y, parity);
                let step = if field { 16 } else { 8 };
                if y % step == 0 || (y % step == step / 2 && shape & 1 != 0) {
                    smooth_group(p, (y + parity) * w + x, 2 * w, 1, q)
                }
            }
        }
    }
    for x in (4..w).step_by(4) {
        for y in rows.clone().step_by(8) {
            for parity in 0..2 {
                if x % 8 == 0 || shape(x, y, parity).1 & 2 != 0 {
                    smooth_group(p, (y + parity) * w + x, 1, 2 * w, q)
                }
            }
        }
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
impl Frame {
    fn new(w: usize, h: usize, interlace: bool) -> Self {
        let cols = w.div_ceil(16);
        let rows = if interlace {
            2 * h.div_ceil(32)
        } else {
            h.div_ceil(16)
        };
        Self {
            w,
            h,
            planes: [256, 64, 64].map(|n| vec![128; cols * rows * n]),
            strides: [16 * cols, 8 * cols, 8 * cols],
            motion: vec![Default::default(); cols * rows],
            ..Default::default()
        }
    }
    // Change the light of all lines or of one field.
    fn relight(&mut self, parity: Option<usize>, (scale, shift): (i32, i32)) {
        if self.shown.is_none() {
            self.shown = Some(self.planes.clone())
        }
        let (gain, bias) = if scale == 0 {
            (-64, 255 - 2 * shift)
        } else {
            (scale + 32, shift)
        };
        let mut maps = [[0u8; 256]; 2];
        for v in 0..256 {
            let i = v as i32;
            maps[0][v] = (((gain * i + 32) >> 6) + bias).clamp(0, 255) as u8;
            maps[1][v] = (((gain * (i - 128) + 32) >> 6) + 128).clamp(0, 255) as u8;
        }
        for (i, plane) in self.planes.iter_mut().enumerate() {
            let map = &maps[i.min(1)];
            let step = if parity.is_some() { 2 } else { 1 };
            for line in plane
                .chunks_exact_mut(self.strides[i])
                .skip(parity.unwrap_or(0))
                .step_by(step)
            {
                for v in line {
                    *v = map[*v as usize]
                }
            }
        }
    }
    // Match the sample range of a picture that refers to this one.
    fn rescale(&mut self, reduced: bool) {
        if self.reduced == reduced {
            return;
        }
        if self.shown.is_none() {
            self.shown = Some(self.visible())
        }
        self.reduced = reduced;
        for v in self.planes.iter_mut().flatten() {
            *v = if reduced {
                (((*v as i32 - 128) >> 1) + 128) as u8
            } else {
                expand(*v)
            }
        }
    }
    fn visible(&self) -> [Vec<u8>; 3] {
        let mut planes = self.planes.clone();
        if self.reduced {
            planes.iter_mut().flatten().for_each(|v| *v = expand(*v))
        }
        planes
    }
}
fn expand(v: u8) -> u8 {
    (2 * v as i32 - 128).clamp(0, 255) as u8
}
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
/// Units of a packet with their type. A packet may lack the start code
/// of the frame in front.
fn units(data: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let next =
        |from: usize| (from..data.len().saturating_sub(3)).find(|&i| data[i..i + 3] == [0, 0, 1]);
    let mut out = vec![];
    let mut add = |kind, data: &[u8]| {
        let mut unit = Vec::with_capacity(data.len());
        let mut zeros = 0;
        for (i, &v) in data.iter().enumerate() {
            if zeros >= 2 && v == 3 && data.get(i + 1).is_none_or(|&n| n <= 3) {
                zeros = 0;
                continue;
            }
            zeros = if v == 0 { zeros + 1 } else { 0 };
            unit.push(v)
        }
        out.push((kind, unit))
    };
    let mut at = next(0);
    let lead = &data[..at.unwrap_or(data.len())];
    if lead.iter().any(|&v| v != 0) {
        add(13, lead)
    }
    while let Some(p) = at {
        at = next(p + 3);
        add(
            data[p + 3],
            &data[p + 4..at.unwrap_or(data.len()).max(p + 4)],
        )
    }
    out
}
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
    fn simple_header(&mut self, b: &mut Bits) -> Option<(Params, [Option<(i32, i32)>; 2])> {
        let s = self.s;
        b.skip(2 + usize::from(s.interp))?;
        let mut p = Params {
            reduced: s.range && b.flag()?,
            ..Default::default()
        };
        p.kind = if b.flag()? {
            P
        } else if !s.bframes || b.flag()? {
            I
        } else if p.fraction(b)? {
            BI
        } else {
            B
        };
        if matches!(p.kind, I | BI) {
            b.skip(7)?
        }
        // Rounding alternates between predicted pictures.
        match p.kind {
            I | BI => self.rounding = true,
            P => self.rounding = !self.rounding,
            _ => (),
        }
        p.rounding = self.rounding;
        p.quantizer(&s, b)?;
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.multires && p.kind != B {
            let v = b.get(2)?;
            p.small = [v & 1 != 0, v & 2 != 0]
        } else {
            p.small = self.small
        }
        if s.x8 && matches!(p.kind, I | BI) && b.flag()? {
            return None;
        }
        let mut light = [None; 2];
        let size = self.blocks(&p);
        if matches!(p.kind, P | B) {
            light = self.progressive(&mut p, b, size)?
        }
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some((p, light))
    }
    // The size of a picture or field in macroblocks.
    fn blocks(&self, p: &Params) -> (usize, usize) {
        let w = self.s.w.div_ceil(if p.small[0] { 32 } else { 16 });
        let h = self
            .s
            .h
            .div_ceil(if p.small[1] || p.field() { 32 } else { 16 });
        (w, h)
    }
    fn progressive(
        &self,
        p: &mut Params,
        b: &mut Bits,
        (mw, mh): (usize, usize),
    ) -> Option<[Option<(i32, i32)>; 2]> {
        let mut light = [None; 2];
        if p.kind == B {
            p.cubic = b.flag()?;
            p.halfpel = !p.cubic;
            p.kinds = bitplane(b, mw, mh)?;
        } else {
            light = p.mode(b)?;
            if p.mixed {
                p.kinds = bitplane(b, mw, mh)?
            }
        }
        p.skips = bitplane(b, mw, mh)?;
        p.vectors = b.get(2)?;
        p.pattern = b.get(2)?;
        p.transform(&self.s, b)?;
        Some(light)
    }
    fn advanced_header(&mut self, b: &mut Bits) -> Option<Params> {
        let s = self.s;
        let coding = if s.interlace { table(b)? } else { 0 };
        let mut p = Params {
            interlaced: coding == 1,
            ..Default::default()
        };
        if coding == 2 {
            let v = b.get(3)?;
            let kinds = if v < 4 { [I, P] } else { [B, BI] };
            let pair = [kinds[v >> 1 & 1], kinds[v & 1]];
            p.pair = Some(pair);
            p.kind = pair[0]
        } else {
            p.kind = [P, B, I, BI, P][unary(b, true, 4).inspect(|&n| p.skipped = n == 4)?]
        }
        if s.counter {
            b.skip(8)?
        }
        p.top_first = true;
        let mut windows = 1;
        if s.pulldown {
            if !s.interlace || s.segmented {
                windows += b.get(2)?
            } else {
                p.top_first = b.flag()?;
                windows += 1 + b.get(1)?
            }
        } else if s.interlace && !s.segmented {
            windows = 2
        }
        if s.pan && b.flag()? {
            b.skip(64 * windows)?
        }
        if p.skipped {
            return Some(p);
        }
        p.rounding = b.flag()?;
        b.skip(usize::from(s.interlace))?;
        if p.field() {
            p.bottom = !p.top_first;
            if matches!(p.kind, B | BI) {
                p.fraction(b)?;
                let near = (self.refdist * p.fraction as usize) >> 8;
                p.distances = [near, self.refdist.saturating_sub(near + 1)]
            } else {
                self.refdist = 0;
                if s.refdist {
                    self.refdist = b.get(2)?;
                    if self.refdist == 3 {
                        self.refdist += unary(b, true, 14)?
                    }
                }
                p.distances = [self.refdist; 2]
            }
        } else if !p.interlaced {
            b.skip(usize::from(s.interp))?;
            if p.kind == B && p.fraction(b)? {
                p.kind = BI
            }
        }
        Some(p)
    }
    // The part of the header that every field has.
    fn common(&self, p: &mut Params, b: &mut Bits) -> Option<[Option<(i32, i32)>; 2]> {
        let s = &self.s;
        let (mw, mh) = self.blocks(p);
        let mut light = [None; 2];
        p.quantizer(s, b)?;
        if s.post {
            b.skip(2)?
        }
        if matches!(p.kind, I | BI) {
            if p.interlaced {
                p.kinds = bitplane(b, mw, mh)?
            }
            // Raw flags for the macroblocks are None.
            p.ac = bitplane(b, mw, mh)?;
            p.overlap = s.overlap && p.q >= 9 && p.kind != B;
            if s.overlap && p.q <= 8 {
                let n = table(b)?;
                p.overlap = n > 0;
                if n == 2 {
                    p.selective = true;
                    p.smooth = bitplane(b, mw, mh)?
                }
            }
            p.books(b)?;
            p.quant = Some(QuantMap::read(b, s.dquant, p.q)?);
            return Some(light);
        }
        if p.interlaced && p.kind == B && p.fraction(b)? {
            return None;
        }
        if p.field() && p.kind == P {
            p.two = b.flag()?;
            p.same = !p.two && b.flag()?
        }
        if s.extended {
            p.range = unary(b, true, 3)?
        }
        if s.extended_dmv && (p.interlaced || p.field()) {
            p.extend = unary(b, true, 3)?
        }
        if p.interlaced {
            p.cubic = true;
            p.mixed = p.kind == P && b.flag()?;
            if b.flag()? {
                light = [Some(intensity(b)?), None]
            }
            if p.kind == B {
                p.kinds = bitplane(b, mw, mh)?
            }
            p.skips = bitplane(b, mw, mh)?;
            p.modes = b.get(2)?;
            p.vectors = b.get(2)?;
            p.pattern = b.get(3)?;
            p.twos = b.get(2)?;
            if p.mixed || p.kind == B {
                p.fours = b.get(2)?
            }
            p.transform(s, b)?
        } else if p.field() {
            light = p.mode(b)?;
            if p.kind == B {
                p.two = true;
                p.kinds = bitplane(b, mw, mh)?
            }
            p.modes = b.get(3)?;
            p.vectors = b.get(2 + usize::from(p.two))?;
            p.pattern = b.get(3)?;
            if p.mixed {
                p.fours = b.get(2)?
            }
            p.transform(s, b)?
        } else {
            light = self.progressive(p, b, (mw, mh))?
        }
        p.books(b)?;
        p.overlap = s.overlap && p.q >= 9 && p.kind != B;
        Some(light)
    }
    /// Decode one picture without showing it.
    fn decode(&mut self, data: &[u8]) -> Option<()> {
        if !self.s.advanced {
            if data.is_empty() {
                return self.last.as_ref().map(|_| ());
            }
            let mut b = Bits::new(data);
            let (p, light) = self.simple_header(&mut b)?;
            if self.small != p.small && p.kind == P {
                return None;
            }
            self.small = p.small;
            let w = self.s.w.div_ceil(1 + usize::from(p.small[0]));
            let h = self.s.h.div_ceil(1 + usize::from(p.small[1]));
            let mut frame = Frame::new(w, h, false);
            frame.reduced = p.reduced;
            self.picture(&p, light, &mut frame, None, vec![(0, b)])?;
            self.store(p.kind, frame);
            return Some(());
        }
        let mut units = units(data).into_iter().peekable();
        while let Some((kind, unit)) = units.next_if(|u| u.0 != 13) {
            self.header(kind, &unit)?
        }
        if !self.usable() {
            return None;
        }
        let unit = units.next()?.1;
        let mut b = Bits::new(&unit);
        let mut p = self.advanced_header(&mut b)?;
        if p.skipped {
            let last = self.refs[1].clone()?;
            let mut copy = Frame::clone(&last);
            copy.planes = last.shown.clone().unwrap_or_else(|| last.planes.clone());
            copy.shown = None;
            copy.motion.fill(Default::default());
            copy.fields = Default::default();
            self.store(P, copy);
            return Some(());
        }
        let mut light = self.common(&mut p, &mut b)?;
        let rest: Vec<_> = units.collect();
        let mut frame = Frame::new(self.s.w, self.s.h, self.s.interlace);
        frame.interlaced = p.interlaced || p.field();
        let split = rest.iter().position(|u| u.0 == 12).unwrap_or(rest.len());
        let reference = p.kind;
        let mh = self.blocks(&p).1;
        let mut first = None;
        for (i, part) in [&rest[..split], &rest[split..]].into_iter().enumerate() {
            if i == 1 {
                let Some(pair) = p.pair else { break };
                p = Params {
                    kind: pair[1],
                    pair: p.pair,
                    second: true,
                    bottom: !p.bottom,
                    top_first: p.top_first,
                    rounding: p.rounding,
                    fraction: p.fraction,
                    distances: p.distances,
                    ..Default::default()
                };
                let Some((_, unit)) = part.first() else {
                    // Show the other field twice.
                    let own = usize::from(p.bottom);
                    for (plane, &n) in frame.planes.iter_mut().zip(&frame.strides) {
                        for pair in plane.chunks_exact_mut(2 * n) {
                            let (a, b) = pair.split_at_mut(n);
                            if own == 0 {
                                a.copy_from_slice(b)
                            } else {
                                b.copy_from_slice(a)
                            }
                        }
                    }
                    self.concealed += 1;
                    break;
                };
                b = Bits::new(unit);
                light = self.common(&mut p, &mut b)?;
                first = Some(frame.clone());
            }
            let mut slices = vec![(0, b.clone())];
            for (_, unit) in part.iter().filter(|u| u.0 == 11) {
                let mut b = Bits::new(unit);
                let row = b.get(9)? % mh;
                if b.flag()? {
                    // The headers of slices repeat that of the picture.
                    let mut copy = self.clone();
                    if !p.second {
                        copy.advanced_header(&mut b)?;
                    }
                    let mut q = Params {
                        kind: p.kind,
                        interlaced: p.interlaced,
                        pair: p.pair,
                        ..Default::default()
                    };
                    self.common(&mut q, &mut b)?;
                }
                if row > slices.last()?.0 {
                    slices.push((row, b))
                }
            }
            self.picture(&p, light, &mut frame, first.as_mut(), slices)?;
        }
        if let Some(first) = first
            && first.shown.is_some()
        {
            // The changed light of the first field stays for prediction.
            let own = usize::from(!p.bottom);
            frame.shown = Some(frame.planes.clone());
            for (i, plane) in frame.planes.iter_mut().enumerate() {
                let n = frame.strides[i];
                for (a, b) in plane
                    .chunks_exact_mut(n)
                    .zip(first.planes[i].chunks_exact(n))
                    .skip(own)
                    .step_by(2)
                {
                    a.copy_from_slice(b)
                }
            }
        }
        self.store(reference, frame);
        Some(())
    }
    fn store(&mut self, kind: usize, frame: Frame) {
        let frame = Arc::new(frame);
        if matches!(kind, I | P) {
            self.refs.swap(0, 1);
            self.refs[1] = Some(frame.clone())
        }
        self.last = Some(frame)
    }
    // Decode a frame or one field. `first` is the field decoded before.
    fn picture(
        &mut self,
        p: &Params,
        light: [Option<(i32, i32)>; 2],
        frame: &mut Frame,
        mut first: Option<&mut Frame>,
        slices: Vec<(usize, Bits)>,
    ) -> Option<()> {
        if matches!(p.kind, P | B) {
            for (i, old) in self.refs.iter_mut().enumerate() {
                if p.kind == P && (i == 0 || old.is_none() && p.second) {
                    continue;
                }
                let old = old.as_mut()?;
                if (old.w, old.h) != (frame.w, frame.h) {
                    return None;
                }
                if old.reduced != p.reduced {
                    Arc::make_mut(old).rescale(p.reduced)
                }
            }
        }
        for (parity, change) in light.into_iter().enumerate() {
            let Some(change) = change else { continue };
            if p.second
                && parity != usize::from(p.bottom)
                && let Some(first) = first.as_deref_mut()
            {
                first.relight(Some(parity), change)
            } else if let Some(old) = &mut self.refs[1] {
                Arc::make_mut(old).relight(p.field().then_some(parity), change)
            }
        }
        let refs = if p.kind == B {
            [self.refs[0].as_deref(), self.refs[1].as_deref()]
        } else {
            [self.refs[1].as_deref(), None]
        };
        let (mw, mh) = self.blocks(p);
        let own = usize::from(p.bottom);
        let mut w = Work {
            s: &self.s,
            p,
            quant: p.quant.unwrap_or(QuantMap::Fixed),
            mw,
            mh,
            top: 0,
            refs,
            pair: first.as_deref(),
            wide: Default::default(),
            cells: [4, 1, 1].map(|n| vec![Cell::default(); n * mw * mh]),
            coded: vec![false; 4 * mw * mh],
            mv: std::array::from_fn(|_| vec![[0; 2]; 4 * mw * mh]),
            same: std::array::from_fn(|_| vec![None; 4 * mw * mh]),
            intra: vec![0; mw * mh],
            paired: vec![false; mw * mh],
            fields: vec![false; mw * mh],
            splits: vec![[0; 6]; if p.interlaced { mw * mh } else { 0 }],
            edges: [4, 1, 1].map(|n| vec![Edge::default(); n * mw * mh]),
            motion: vec![Default::default(); mw * mh],
            escape: [0; 2],
            shape: None,
            whole: None,
            offset: if p.field() { own } else { 0 },
            step: if p.field() { 2 } else { 1 },
            frame,
        };
        if p.overlap {
            w.wide = w.frame.planes.each_ref().map(|v| vec![i16::MIN; v.len()])
        }
        let starts: Vec<_> = slices.iter().map(|s| s.0).collect();
        let ends = starts.iter().skip(1).copied().chain([mh]);
        let mut lost = 0;
        for ((start, mut b), end) in slices.into_iter().zip(ends) {
            w.top = start;
            w.escape = [0; 2];
            for k in start * mw..end * mw {
                if w.macroblock(&mut b, k).is_none() {
                    for k in k..end * mw {
                        w.conceal(k)
                    }
                    lost += end * mw - k;
                    break;
                }
            }
        }
        w.smooth(&starts);
        if self.s.filter {
            w.deblock(&starts)
        }
        let motion = std::mem::take(&mut w.motion);
        if p.field() {
            frame.fields[own] = (0..mw * mh)
                .map(|k| (motion[k][0], motion[k][1] == [0; 2]))
                .collect();
        } else {
            for (a, b) in frame.motion.iter_mut().zip(motion) {
                *a = b
            }
        }
        self.concealed += lost;
        Some(())
    }
    /// Show the result of the last packet once more.
    pub(crate) fn present(&self, m: &mut Media) -> Option<()> {
        let f = self.last.as_ref()?;
        self.show(m, f)
    }
    /// Show the newest reference.
    pub(crate) fn present_reference(&self, m: &mut Media) -> Option<()> {
        self.show(m, self.refs[1].as_ref()?)
    }
    fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let s = &self.s;
        // Containers may give a smaller visible size.
        if m.w > s.w || m.h > s.h {
            return None;
        }
        let full;
        let planes = if let Some(p) = &f.shown {
            p
        } else if f.reduced {
            full = f.visible();
            &full
        } else {
            &f.planes
        };
        let mut data = Vec::with_capacity(m.w * m.h * 3 / 2);
        for (i, plane) in planes.iter().enumerate() {
            let n = f.strides[i];
            let half = usize::from(i > 0);
            let (w, h) = ((m.w + half) >> half, (m.h + half) >> half);
            let start = data.len();
            if (f.w, f.h) == (s.w, s.h) {
                for row in plane.chunks_exact(n).take(h) {
                    data.extend_from_slice(&row[..w])
                }
            } else {
                // A picture coded at a reduced size.
                let rows = plane.len() / n;
                for y in 0..h {
                    let row = &plane[(y * f.h / s.h).min(rows - 1) * n..][..n];
                    data.extend((0..w).map(|x| row[(x * f.w / s.w).min(n - 1)]))
                }
            }
            if let Some(scale) = s.maps[half] {
                for v in &mut data[start..] {
                    *v = ((((*v as i32 - 128) * scale + 4) >> 3) + 128).clamp(0, 255) as u8
                }
            }
        }
        m.picture(&data, 8, Chroma::C420, m.signal)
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
impl Params {
    fn books(&mut self, b: &mut Bits) -> Option<()> {
        let pick = |n| {
            if self.index <= 8 && n == 0 {
                113
            } else {
                96 + 2 * n
            }
        };
        let chroma = table(b)?;
        self.chroma = pick(chroma) + 1;
        self.luma = pick(chroma);
        if matches!(self.kind, I | BI) {
            self.luma = pick(table(b)?)
        }
        self.dc = 92 + 2 * b.get(1)?;
        Some(())
    }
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
impl View<'_> {
    // Quarter sample interpolation, section 8.3.6.5. Half of the bits of
    // a result in both directions are dropped after the vertical filter.
    fn fetch(
        &self,
        (x, y): (i32, i32),
        v: Vector,
        area: Area,
        (cubic, round): (bool, bool),
        out: &mut [u8],
        average: bool,
    ) {
        let (fx, fy) = ((v[0] & 3) as usize, (v[1] & 3) as usize);
        let (x, y) = (x + (v[0] >> 2), y + (v[1] >> 2));
        let (w, h) = (area.w, area.h);
        // One sample before and two after.
        let mut copy = [0u8; 19 * 19];
        let inside = x >= 1 && y >= 1 && x + w as i32 + 2 <= self.w && y + h as i32 + 2 <= self.h;
        let (data, stride) = if inside {
            (
                &self.data[(y - 1) as usize * self.stride + x as usize - 1..],
                self.stride,
            )
        } else {
            for (j, row) in copy
                .as_chunks_mut::<19>()
                .0
                .iter_mut()
                .take(h + 3)
                .enumerate()
            {
                let line = y + j as i32 - 1;
                let line = if self.paired && self.h >= 2 {
                    let parity = line & 1;
                    line.clamp(parity, self.h - 1 - ((self.h - 1 - parity) & 1))
                } else {
                    line.clamp(0, self.h - 1)
                };
                let line = &self.data[line as usize * self.stride..];
                for (i, v) in row.iter_mut().take(w + 3).enumerate() {
                    *v = line[(x + i as i32 - 1).clamp(0, self.w - 1) as usize]
                }
            }
            (&copy[..], 19)
        };
        let r = i32::from(round);
        let at = |j: usize| &data[j * stride..][..w + 3];
        const TAPS: [[i32; 4]; 4] = [[0; 4], [-4, 53, 18, -3], [-1, 9, 9, -1], [-3, 18, 53, -4]];
        let mut line = [0u8; 16];
        for j in 0..h {
            let line = &mut line[..w];
            if fx == 0 && fy == 0 {
                line.copy_from_slice(&at(j + 1)[1..=w])
            } else if !cubic {
                let (a, b) = (at(j + 1), at(j + 2));
                let (fx, fy) = (fx as i32, fy as i32);
                for (i, v) in line.iter_mut().enumerate() {
                    let f = |p: &[u8]| p[i + 1] as i32 * (4 - fx) + p[i + 2] as i32 * fx;
                    *v = ((f(a) * (4 - fy) + f(b) * fy + 8 - r) >> 4) as u8
                }
            } else {
                let bits = |f| if f == 2 { 4 } else { 6 };
                let rows = [at(j), at(j + 1), at(j + 2), at(j + 3)];
                let t = TAPS[fy];
                let down = |i: usize| {
                    t[0] * rows[0][i] as i32
                        + t[1] * rows[1][i] as i32
                        + t[2] * rows[2][i] as i32
                        + t[3] * rows[3][i] as i32
                };
                if fx == 0 {
                    let n = bits(fy);
                    for (i, v) in line.iter_mut().enumerate() {
                        *v = ((down(i + 1) + (1 << (n - 1)) - 1 + r) >> n).clamp(0, 255) as u8
                    }
                } else {
                    let mut wide = [0i32; 19];
                    let mut n = bits(fx);
                    if fy == 0 {
                        for (a, &b) in wide.iter_mut().zip(rows[1]) {
                            *a = b as i32
                        }
                    } else {
                        let first = bits(fx) + bits(fy) - 7;
                        n = 7;
                        for (i, a) in wide[..w + 3].iter_mut().enumerate() {
                            *a = (down(i) + (1 << (first - 1)) - 1 + r) >> first
                        }
                    }
                    let t = TAPS[fx];
                    for (v, a) in line.iter_mut().zip(wide.windows(4)) {
                        let sum = t[0] * a[0] + t[1] * a[1] + t[2] * a[2] + t[3] * a[3];
                        *v = ((sum + (1 << (n - 1)) - r) >> n).clamp(0, 255) as u8
                    }
                }
            }
            let out = &mut out[(area.y + j * area.step) * 16 + area.x..][..w];
            if average {
                for (o, &v) in out.iter_mut().zip(&*line) {
                    *o = ((*o as u16 + v as u16 + 1) >> 1) as u8
                }
            } else {
                out.copy_from_slice(line)
            }
        }
    }
}
// One line of the inverse transform, tables 71 and 72 of section 8.1.3.11.
fn eight(x: [i32; 8], round: i32, shift: u32, lower: i32) -> [i32; 8] {
    let (a, b) = (12 * (x[0] + x[4]) + round, 12 * (x[0] - x[4]) + round);
    let (c, d) = (16 * x[2] + 6 * x[6], 6 * x[2] - 16 * x[6]);
    let even = [a + c, b + d, b - d, a - c];
    let odd = [
        16 * x[1] + 15 * x[3] + 9 * x[5] + 4 * x[7],
        15 * x[1] - 4 * x[3] - 16 * x[5] - 9 * x[7],
        9 * x[1] - 16 * x[3] + 4 * x[5] + 15 * x[7],
        4 * x[1] - 9 * x[3] + 15 * x[5] - 16 * x[7],
    ];
    let mut y = [0; 8];
    for i in 0..4 {
        y[i] = (even[i] + odd[i]) >> shift;
        y[7 - i] = (even[i] - odd[i] + lower) >> shift
    }
    y
}
fn four(x: [i32; 4], round: i32, shift: u32) -> [i32; 4] {
    let (a, b) = (17 * (x[0] + x[2]) + round, 17 * (x[0] - x[2]) + round);
    let (c, d) = (22 * x[1] + 10 * x[3], 10 * x[1] - 22 * x[3]);
    [a + c, b + d, b - d, a - c].map(|v| v >> shift)
}
// The coefficients of a `w` by `h` block are packed.
fn inverse(a: &mut [i32; 64], w: usize, h: usize) {
    for row in a.chunks_exact_mut(w).take(h) {
        if w == 8 {
            let y = eight(std::array::from_fn(|i| row[i]), 4, 3, 0);
            row.copy_from_slice(&y)
        } else {
            let y = four(std::array::from_fn(|i| row[i]), 4, 3);
            row.copy_from_slice(&y)
        }
    }
    for x in 0..w {
        if h == 8 {
            let y = eight(std::array::from_fn(|i| a[i * w + x]), 64, 7, 1);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        } else {
            let y = four(std::array::from_fn(|i| a[i * w + x]), 64, 7);
            for (i, v) in y.into_iter().enumerate() {
                a[i * w + x] = v
            }
        }
    }
}
impl Work<'_> {
    fn flag(plane: &Option<Vec<bool>>, b: &mut Bits, k: usize) -> Option<bool> {
        match plane {
            Some(v) => v.get(k).copied(),
            None => b.flag(),
        }
    }
    fn quantizer(&self, b: &mut Bits, k: usize) -> Option<usize> {
        let (x, y) = (k % self.mw, k / self.mw);
        self.quant.block(b, self.p.q, x, y, self.mw, self.mh)
    }
    fn half(&self, q: usize) -> i32 {
        i32::from(self.p.half && q == self.p.q && !matches!(self.quant, QuantMap::Explicit))
    }
    // Run, level and whether a coefficient is the last, section 8.1.3.4.
    fn put(&mut self, k: usize, out: &Block) {
        let (x, y) = (k % self.mw, k / self.mw);
        for (plane, block) in out.iter().enumerate() {
            let n = if plane == 0 { 16 } else { 8 };
            let stride = self.frame.strides[plane];
            let line = stride * self.step;
            let start = self.offset * stride + n * (y * line + x);
            for (i, row) in block.as_chunks::<16>().0.iter().take(n).enumerate() {
                self.frame.planes[plane][start + i * line..][..n].copy_from_slice(&row[..n])
            }
        }
    }
    fn conceal(&mut self, k: usize) {
        self.intra[k] = 0;
        self.fields[k] = false;
        self.paired[k] = false;
        for dir in 0..2 {
            self.mv[dir][4 * k..4 * k + 4].fill([0; 2]);
            self.same[dir][4 * k..4 * k + 4].fill(Some(true))
        }
        let mut out = [[128; 256]; 3];
        let dir = usize::from(self.refs[0].is_none());
        let _ = self.compensate(k, dir, false, &mut out, false);
        self.put(k, &out);
        // Nothing is left to smooth.
        for j in 0..6 {
            let (plane, start, line) = self.place(k, j);
            if !self.wide[plane].is_empty() {
                for i in 0..8 {
                    self.wide[plane][start + i * line..][..8].fill(i16::MIN)
                }
            }
        }
    }
    fn macroblock(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if matches!(p.kind, I | BI) {
            return self.independent(b, k);
        }
        match (p.kind, p.interlaced, p.field()) {
            (_, true, _) => self.frame_block(b, k),
            (_, _, true) => self.field_block(b, k),
            (P, ..) => self.predicted(b, k),
            _ => self.bidirectional(b, k),
        }
    }
    fn independent(&mut self, b: &mut Bits, k: usize) -> Option<()> {
        let p = self.p;
        if p.interlaced {
            self.fields[k] = Self::flag(&p.kinds, b, k)?
        }
        let mut mask = book(b, 91)?;
        let ac = Self::flag(&p.ac, b, k)?;
        // The intra mask doubles as the choice of blocks to smooth.
        self.intra[k] = 63;
        if p.selective && !Self::flag(&p.smooth, b, k)? {
            self.intra[k] = 0
        }
        let q = self.quantizer(b, k)?;
        // Coded flags of luma are predicted.
        let cols = 2 * self.mw;
        for j in 0..4 {
            let (x, y) = self.cell(k, j);
            let at = y * cols + x;
            let left = x > 0 && self.coded[at - 1];
            let up = y > 2 * self.top && self.coded[at - cols];
            let diagonal = x > 0 && y > 2 * self.top && self.coded[at - cols - 1];
            let guess = if diagonal == up { left } else { up };
            mask ^= usize::from(guess) << (5 - j);
            self.coded[at] = mask & (32 >> j) != 0
        }
        for j in 0..6 {
            self.intra_block(b, k, j, q, mask & (32 >> j) != 0, ac)?
        }
        Some(())
    }
    // A differential vector of a progressive picture, section 8.3.5.2.
}
impl Cell {
    // Predictors from blocks with another quantizer are scaled with rounded
    // reciprocals, section 8.1.3.9.
    fn scaled(mut self, q: usize, half: &dyn Fn(usize) -> i32) -> Self {
        if self.q == q {
            return self;
        }
        let scale = |v: i32, old: i32, new: i32| {
            let recip = ((1 << 18) + new / 2) / new;
            ((v as i64 * old as i64 * recip as i64 + 0x20000) >> 18) as i32
        };
        self.dc = scale(self.dc, dc_step(self.q), dc_step(q));
        let step = |q: usize| 2 * q as i32 + half(q) - 1;
        let (old, new) = (step(self.q), step(q));
        if old != new {
            for v in self.edges.iter_mut().flatten() {
                *v = scale(*v, old, new)
            }
        }
        self
    }
}
