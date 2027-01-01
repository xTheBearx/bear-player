//! On2 VP6 of Flash and AVI files: 8 by 8 transforms with adaptive models,
//! coded by a boolean decoder or by Huffman codes made from the same models.
mod coefficients;
mod dsp;
mod models;
mod motion;
mod packet;
mod reconstruct;
mod tables;
use crate::{Media, bits::Bits, color, jpeg, range::Reader};
use coefficients::Codes;
#[cfg(test)]
use coefficients::{Code, count};
use std::sync::Arc;
use tables::*;

/// Where a stream comes from decides about its wrapping.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Form {
    /// Stored with the lowest line first.
    Upturned,
    Flash,
    /// A second picture for the opacity follows, which is not used.
    Alpha,
}
impl Form {
    /// The bytes of the picture itself.
    fn body(self, data: &[u8]) -> Option<&[u8]> {
        if self != Self::Alpha {
            return Some(data);
        }
        let &[a, b, c] = data.first_chunk::<3>()?;
        let n = u32::from_be_bytes([0, a, b, c]);
        // A packet cut short may still have much of its picture.
        let rest = &data[3..];
        Some(&rest[..rest.len().min(n as usize)])
    }
    /// Whether a packet can be decoded on its own.
    pub fn key(self, data: &[u8]) -> Option<bool> {
        self.body(data)?.first().map(|b| b & 128 == 0)
    }
}

type Vector = [i16; 2];
// Kinds of macroblocks, in the order of their statistics. The other kinds
// take the first or second candidate as their vector.
const STILL: u8 = 0;
const INTRA: u8 = 1;
const DELTA: u8 = 2;
const FIRST: u8 = 3;
const SECOND: u8 = 4;
const GOLDEN_STILL: u8 = 5;
const GOLDEN_DELTA: u8 = 6;
const FOUR: u8 = 7;
const GOLDEN_FIRST: u8 = 8;
/// What a macroblock is predicted from: nothing, the last or golden picture.
const SOURCE: [usize; 10] = [1, 0, 1, 1, 1, 2, 2, 1, 2, 2];
/// Smallest value of each token.
const BASE: [i32; 11] = [0, 1, 2, 3, 4, 5, 7, 11, 19, 35, 67];

// Trees of two entries for each node: a further node or a negated value.
const KIND_TREE: [i8; 18] = [
    2, 4, 6, 8, 10, 12, 0, -2, -3, -4, -1, -7, 14, 16, -5, -6, -8, -9,
];
const CHANGE_TREE: [i8; 12] = [2, 4, -8, -4, 6, 0, 8, -12, 10, -16, -24, -20];
const CHANGE: [u8; 6] = [171, 83, 199, 140, 125, 104];
const DELTA_TREE: [i8; 14] = [2, 8, 4, 6, 0, -1, -2, -3, 10, 12, -4, -5, -6, -7];
const SIZE_TREE: [i8; 10] = [2, 4, 0, -1, 6, 8, -2, -3, -4, -5];
const RUN_TREE: [i8; 16] = [2, 8, 4, 6, -1, -2, -3, -4, 10, 0, 12, 14, -5, -6, -7, -8];

/// Adaptive probabilities, set back by key pictures.
#[derive(Clone)]
struct Models {
    types: [[[u8; 2]; 10]; 3],
    kinds: [[[u8; 10]; 10]; 3],
    /// Whether a vector difference is long, and its sign.
    long: [[u8; 2]; 2],
    short: [[u8; 7]; 2],
    full: [[u8; 8]; 2],
    mean: [[u8; 11]; 2],
    /// Those of the mean adapted to the number of neighbours having one.
    near: [[[u8; 5]; 3]; 2],
    runs: [[u8; 14]; 2],
    levels: [[[[u8; 11]; 6]; 3]; 2],
    bands: [u8; 64],
}

/// Order of coefficients.
#[derive(Clone)]
struct Order {
    /// Where each coefficient of a block with exchanged rows and columns is.
    place: [u8; 64],
    /// Places in the zigzag order that come before the end of a block.
    reach: [u8; 65],
}

/// How coefficients are coded.
enum Source<'a> {
    /// In between the vectors.
    Shared,
    Apart(Reader<'a>),
    Huffman(Bits<'a>, Box<Codes>),
}

#[derive(Clone)]
struct Frame {
    planes: [Vec<u8>; 3],
    stride: usize,
}
impl Frame {
    fn new(cols: usize, rows: usize) -> Self {
        let n = cols * rows * 64;
        Self {
            planes: [vec![0; 4 * n], vec![128; n], vec![128; n]],
            stride: cols * 16,
        }
    }
}
/// The mean of a block and what it was predicted from, for its neighbours.
#[derive(Clone, Copy)]
struct Edge {
    source: usize,
    mean: i16,
    coded: bool,
}
const NOTHING: Edge = Edge {
    source: 3,
    mean: 0,
    coded: false,
};
/// Interpolation of luma.
#[derive(Clone, Copy, Default)]
struct Filter {
    /// Always with two taps, always with four, or depending on the block.
    mode: u8,
    set: usize,
    /// Blocks flatter than this and longer vectors take two taps.
    flat: i32,
    longest: i32,
}
/// Coefficients of a macroblock and where they end.
struct Blocks {
    data: [[i16; 64]; 6],
    reach: [u8; 6],
}

/// Six transform blocks sharing one reference frame and position.
struct Macroblock {
    at: [usize; 2],
    from: usize,
    vectors: [Vector; 6],
    blocks: Blocks,
}

impl Macroblock {
    fn new(at: [usize; 2]) -> Self {
        Self {
            at,
            from: 0,
            vectors: [[0; 2]; 6],
            blocks: Blocks {
                data: [[0; 64]; 6],
                reach: [0; 6],
            },
        }
    }
}

pub(crate) struct Decoder {
    form: Form,
    /// Size told by the container.
    told: [usize; 2],
    /// Columns and lines to leave out, as in Flash files.
    trim: Option<u8>,
    cols: usize,
    rows: usize,
    version: u8,
    /// Whether pictures choose filters.
    choice: bool,
    smooth: bool,
    filter: Filter,
    models: Models,
    order: Order,
    /// Kind and vector of each macroblock.
    motion: Vec<(u8, Vector)>,
    above: Vec<[Edge; 4]>,
    last: Option<Arc<Frame>>,
    golden: Option<Arc<Frame>>,
    spare: Option<Frame>,
}
impl Decoder {
    pub fn new(form: Form, told: [usize; 2], private: &[u8]) -> Self {
        Self {
            form,
            told,
            trim: (form != Form::Upturned && private.len() == 1).then(|| private[0]),
            cols: 0,
            rows: 0,
            version: 0,
            choice: false,
            smooth: false,
            filter: Filter::default(),
            models: Models::default(),
            order: Order::new(&BANDS, 0),
            motion: vec![],
            above: vec![],
            last: None,
            golden: None,
            spare: None,
        }
    }
    /// Forget all pictures. The next one has to be a key picture.
    pub fn reset(&mut self) {
        (self.last, self.golden) = (None, None)
    }

    fn read_models(&mut self, r: &mut Reader, source: &mut Source, key: bool) {
        if key {
            self.models = Models::default();
            self.order = Order::new(&self.models.bands, self.version);
            self.motion.fill((INTRA, [0; 2]))
        } else {
            self.models.read_kinds(r);
            self.models.read_vectors(r)
        }
        if self.models.read_levels(r, key) {
            self.order = Order::new(&self.models.bands, self.version)
        }
        if let Source::Huffman(_, codes) = source {
            **codes = Codes::new(&self.models)
        }
    }

    /// A damaged picture reuses the last reference from the first failed
    /// macroblock. Keep any partial reach data, but discard its residuals.
    fn decode(&mut self, p: &mut Parts, tile: &mut Macroblock, left: &mut [Edge; 4]) {
        let [col, row] = tile.at;
        let at = row * self.cols + col;
        let fallback = if p.key { INTRA } else { STILL };
        let mut kind = fallback;
        if p.intact {
            if !p.key {
                kind = self.motion(p, tile.at, &mut tile.vectors)
            }
            p.intact = self.blocks(p, &mut tile.blocks, left, col).is_some();
            if !p.intact {
                tile.blocks.data = [[0; 64]; 6];
                tile.vectors = [[0; 2]; 6];
                kind = fallback
            }
        }
        if !p.intact {
            self.motion[at] = (kind, [0; 2])
        }
        tile.from = SOURCE[kind as usize];
        p.predict(&mut tile.blocks, tile.from, left, &mut self.above[col]);
    }

    /// Decode the models and all macroblocks.
    fn frame(&mut self, mut r: Reader, mut source: Source, key: bool, quality: usize) {
        self.read_models(&mut r, &mut source, key);
        let mut now = match self.spare.take() {
            Some(f) => f,
            None => Frame::new(self.cols, self.rows),
        };
        self.above.fill([NOTHING; 4]);
        let mut parts = Parts::new(r, source, key, quality);
        for row in 0..self.rows {
            let mut left = [NOTHING; 4];
            for col in 0..self.cols {
                let mut tile = Macroblock::new([col, row]);
                self.decode(&mut parts, &mut tile, &mut left);
                self.draw(&mut now, parts.limit, &tile)
            }
        }
        let old = self.last.replace(Arc::new(now));
        self.spare = old.and_then(|f| Arc::try_unwrap(f).ok())
    }
    /// The part of a picture that is meant to be seen.
    fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let coded = [16 * self.cols, 16 * self.rows];
        let [w, h] = match self.trim {
            Some(t) => [coded[0] - (t >> 4) as usize, coded[1] - (t & 15) as usize],
            None if self.told.map(|v| v.next_multiple_of(16)) == coded => self.told,
            None => coded,
        };
        if m.w == 0 || m.h == 0 {
            (m.w, m.h) = (w, h)
        }
        let mut out = Vec::with_capacity(w * h * 2);
        for (k, p) in f.planes.iter().enumerate() {
            let half = (k > 0) as usize;
            let stride = f.stride >> half;
            let (w, h) = ((w + half) >> half, (h + half) >> half);
            if self.form == Form::Upturned {
                for row in p.chunks_exact(stride).rev().take(h) {
                    out.extend_from_slice(&row[..w])
                }
            } else {
                for row in p.chunks_exact(stride).take(h) {
                    out.extend_from_slice(&row[..w])
                }
            }
        }
        m.picture_sized(out.into(), (8, color::Chroma::C420), m.signal, (w, h))
    }
}
// Neighbours above and to the left of the six blocks.
const ABOVE: [usize; 6] = [0, 1, 0, 1, 2, 3];
const LEFT: [usize; 6] = [0, 0, 1, 1, 2, 3];

/// What changes while a picture is decoded.
struct Parts<'a> {
    r: Reader<'a>,
    source: Source<'a>,
    kind: u8,
    key: bool,
    intact: bool,
    means: [[i16; 3]; 3],
    /// Quantiser steps of the mean and the rest.
    step: [i16; 2],
    limit: i32,
}

impl<'a> Parts<'a> {
    fn new(r: Reader<'a>, source: Source<'a>, key: bool, quality: usize) -> Self {
        Self {
            key,
            intact: true,
            r,
            source,
            kind: STILL,
            // Means of the last block of each plane by what it refers to.
            means: [[0; 3], [128, 0, 0], [128, 0, 0]],
            step: [DC_STEP, AC_STEP].map(|s| 4 * s[quality] as i16),
            limit: LIMIT[quality] as i32,
        }
    }

    /// Predict the means from blocks with the same kind of reference.
    fn predict(
        &mut self,
        blocks: &mut Blocks,
        from: usize,
        left: &mut [Edge; 4],
        above: &mut [Edge; 4],
    ) {
        for (i, block) in blocks.data.iter_mut().enumerate() {
            let (a, l) = (&mut above[ABOVE[i]], &mut left[LEFT[i]]);
            let last = &mut self.means[i.saturating_sub(3)][from];
            let mean = match (a.source == from, l.source == from) {
                (true, true) => ((a.mean as i32 + l.mean as i32) / 2) as i16,
                (true, false) => a.mean,
                (false, true) => l.mean,
                _ => *last,
            };
            let mean = block[0].wrapping_add(mean);
            *last = mean;
            (a.mean, a.source) = (mean, from);
            (l.mean, l.source) = (mean, from);
            block[0] = mean.wrapping_mul(self.step[0])
        }
    }
}
#[cfg(test)]
mod tests;
