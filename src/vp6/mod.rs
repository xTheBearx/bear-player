//! On2 VP6 of Flash and AVI files: 8 by 8 transforms with adaptive models,
//! coded by a boolean decoder or by Huffman codes made from the same models.
mod dsp;
mod tables;
use crate::{Media, bits::Bits, color, jpeg, range::Reader};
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
        let n = u32::from_be_bytes([0, *data.first()?, *data.get(1)?, *data.get(2)?]);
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
impl Default for Models {
    fn default() -> Self {
        Self {
            types: TYPES,
            kinds: [[[0; 10]; 10]; 3],
            long: [[0xa2, 0x80], [0xa4, 0x80]],
            short: SHORT_DELTA,
            full: FULL_DELTA,
            mean: [[128; 11]; 2],
            near: [[[128; 5]; 3]; 2],
            runs: RUNS,
            levels: [[[[128; 11]; 6]; 3]; 2],
            bands: BANDS,
        }
    }
}
/// A probability of seven bits.
fn seven(r: &mut Reader) -> u8 {
    (2 * r.take(7) as u8).max(1)
}
/// Replace a probability unless its own one says it stays.
fn renew(r: &mut Reader, v: &mut u8, keep: u8) {
    if r.bit(keep) {
        *v = seven(r)
    }
}
impl Models {
    /// Read changes to the kinds of macroblocks.
    fn read_kinds(&mut self, r: &mut Reader) {
        for (i, types) in self.types.iter_mut().enumerate() {
            if r.bit(174) {
                *types = TYPE_SETS[r.take(4)][i]
            }
            if !r.bit(254) {
                continue;
            }
            for v in types.as_flattened_mut() {
                if r.bit(205) {
                    let minus = r.flag();
                    let d = match r.tree(&CHANGE_TREE, &CHANGE) {
                        0 => 4 * r.take(7),
                        d => d,
                    } as u8;
                    *v = v.wrapping_add(if minus { d.wrapping_neg() } else { d })
                }
            }
        }
        for (types, kinds) in self.types.iter().zip(&mut self.kinds) {
            for (i, p) in kinds.iter_mut().enumerate() {
                let [other, same] = types[i].map(u32::from);
                p[0] = (255 - 255 * other / (1 + other + same)) as u8;
                let mut w = types.map(|t| 100 * t[1] as u32);
                w[i] = 0;
                let share = |a: u32, b: u32| (1 + 255 * a / (1 + a + b)) as u8;
                let (still, short) = (w[0] + w[2], w[3] + w[4]);
                let (own, golden) = (w[1] + w[7], w[5] + w[6]);
                let far = w[8] + w[9];
                p[1] = share(still + short, own + golden + far);
                p[2] = share(still, short);
                p[3] = share(own, golden + far);
                p[4] = share(w[0], w[2]);
                p[5] = share(w[3], w[4]);
                p[6] = share(w[1], w[7]);
                p[7] = share(golden, far);
                p[8] = share(w[5], w[6]);
                p[9] = share(w[8], w[9]);
            }
        }
    }
    fn read_vectors(&mut self, r: &mut Reader) {
        for (v, keep) in self.long.iter_mut().zip(&KEEP_KIND) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        for (v, keep) in self.short.iter_mut().zip(&KEEP_SHORT) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        for (v, keep) in self.full.iter_mut().zip(&KEEP_FULL) {
            for (v, &keep) in v.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
    }
    /// Read changes to the coefficients. Returns whether their order changed.
    fn read_levels(&mut self, r: &mut Reader, key: bool) -> bool {
        // A key picture sets what it does not mention to the last value read
        // at the same place of another model.
        let mut last = [128; 11];
        let mut read = |r: &mut Reader, model: &mut [u8; 11], keep: &[u8; 11]| {
            for ((v, last), &keep) in model.iter_mut().zip(&mut last).zip(keep) {
                if r.bit(keep) {
                    *last = seven(r);
                    *v = *last
                } else if key {
                    *v = *last
                }
            }
        };
        for (model, keep) in self.mean.iter_mut().zip(&KEEP_DC) {
            read(r, model, keep)
        }
        let moved = r.flag();
        if moved {
            for (v, &keep) in self.bands.iter_mut().zip(&KEEP_BAND).skip(1) {
                if r.bit(keep) {
                    *v = r.take(4) as u8
                }
            }
        }
        for (model, keep) in self.runs.iter_mut().zip(&KEEP_RUN) {
            for (v, &keep) in model.iter_mut().zip(keep) {
                renew(r, v, keep)
            }
        }
        for (after, keep) in KEEP_AC.iter().enumerate() {
            for (levels, keep) in self.levels.iter_mut().zip(keep) {
                for (model, keep) in levels[after].iter_mut().zip(keep) {
                    read(r, model, keep)
                }
            }
        }
        for (near, mean) in self.near.iter_mut().zip(&self.mean) {
            for (near, adapt) in near.iter_mut().zip(&ADAPT) {
                for ((v, &m), [slope, offset]) in near.iter_mut().zip(mean).zip(adapt) {
                    *v = ((m as i32 * slope + 128 >> 8) + offset).clamp(1, 255) as u8
                }
            }
        }
        moved
    }
}

/// Order of coefficients.
#[derive(Clone)]
struct Order {
    /// Where each coefficient of a block with exchanged rows and columns is.
    place: [u8; 64],
    /// Places in the zigzag order that come before the end of a block.
    reach: [u8; 65],
}
impl Order {
    fn new(bands: &[u8; 64], version: u8) -> Self {
        let mut scan = [0u8; 64];
        let sorted = (0..16).flat_map(|b| (1..64).filter(move |&i| bands[i] == b));
        for (s, i) in scan[1..].iter_mut().zip(sorted) {
            *s = i as u8
        }
        let mut reach = [0; 65];
        let mut most = 0;
        for (i, r) in reach[..64].iter_mut().enumerate() {
            most = most.max(scan[i]);
            *r = most + (version > 6) as u8
        }
        reach[64] = reach[63];
        let place = scan.map(|s| {
            let z = jpeg::Z[s as usize];
            (z >> 3 | (z & 7) << 3) as u8
        });
        Self { place, reach }
    }
}

/// A Huffman code as a tree.
#[derive(Clone, Copy, Default)]
struct Code {
    /// The two ways from each node: a further one, or 64 and a value.
    next: [[u8; 2]; 12],
    root: u8,
}
impl Code {
    /// Derive a code from the probabilities of a tree.
    fn new(model: &[u8], split: &[u8]) -> Self {
        let n = split.len() / 2 + 1;
        let mut weight = [0u32; 24];
        weight[n] = 256;
        for (i, (pair, &p)) in split.chunks_exact(2).zip(model).enumerate() {
            let w = weight[n + i];
            weight[pair[0] as usize] = (w * p as u32 >> 8).max(1);
            weight[pair[1] as usize] = (w * (255 - p as u32) >> 8).max(1);
        }
        // Join the two lightest again and again. Of equal ones the joined
        // come first, and then those of a higher value.
        let mut nodes: Vec<_> = (0..n).map(|i| (weight[i], 64 + i as u8)).collect();
        nodes.sort_by_key(|&(w, v)| (w, u8::MAX - v));
        let mut code = Self::default();
        for i in 0..n - 1 {
            let (a, b) = (nodes[2 * i], nodes[2 * i + 1]);
            code.next[i] = [a.1, b.1];
            let w = a.0 + b.0;
            let at = 2 * i + 2 + nodes[2 * i + 2..].partition_point(|v| v.0 < w);
            nodes.insert(at, (w, i as u8));
        }
        code.root = n as u8 - 2;
        code
    }
    fn read(&self, b: &mut Bits) -> Option<usize> {
        let mut at = self.root;
        while at < 64 {
            at = self.next[at as usize][b.flag()? as usize]
        }
        Some(at as usize - 64)
    }
}
struct Codes {
    mean: [Code; 2],
    runs: [Code; 2],
    levels: [[[Code; 4]; 3]; 2],
    /// Blocks still to come without a mean, or with nothing but a mean.
    none: [[u32; 2]; 2],
}
impl Codes {
    fn new(m: &Models) -> Self {
        let levels = |l: &[[[u8; 11]; 6]; 3]| {
            l.each_ref()
                .map(|l| [0, 1, 2, 3].map(|i| Code::new(&l[i], &SPLIT)))
        };
        Self {
            mean: m.mean.each_ref().map(|p| Code::new(p, &SPLIT)),
            runs: m.runs.each_ref().map(|p| Code::new(p, &SPLIT_RUN)),
            levels: m.levels.each_ref().map(levels),
            none: [[0; 2]; 2],
        }
    }
}
/// The number of further blocks that lack something.
fn count(b: &mut Bits) -> Option<u32> {
    Some(match b.get(2)? {
        2 => 2 + b.get(2)?,
        3 => {
            let long = 4 * b.get(1)?;
            6 + long + b.get(2 + long)?
        }
        n => n,
    } as u32)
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
    pub fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        if data.is_empty() {
            return Some(());
        }
        let data = self.form.body(data)?;
        let first = *data.first()?;
        let key = first & 128 == 0;
        let quality = (first >> 1 & 63) as usize;
        let mut b = &data[1..];
        if key {
            let v = *b.first()?;
            if v >> 3 > 8 || v & 1 != 0 {
                // Interlaced pictures are not known to exist.
                self.reset();
                return None;
            }
            self.version = v >> 3;
            self.choice = v & 6 != 0;
            b = &b[1..]
        } else if self.last.is_none() {
            return None;
        }
        // The coefficients may have a part of their own.
        let mut second = None;
        if first & 1 != 0 || !self.choice {
            let at = u16::from_be_bytes([*b.first()?, *b.get(1)?]) as usize;
            second = Some(at).filter(|&n| n != 2);
            b = &b[2..]
        }
        if key {
            let (rows, cols) = (*b.first()? as usize, *b.get(1)? as usize);
            if rows * cols == 0 {
                return None;
            }
            if [cols, rows] != [self.cols, self.rows] {
                [self.cols, self.rows] = [cols, rows];
                self.motion = vec![(INTRA, [0; 2]); cols * rows];
                self.above = vec![[NOTHING; 4]; cols];
                // Pictures of the old size must not be written again.
                self.spare = None;
                self.reset()
            }
            b = b.get(4..)?
        }
        if b.is_empty() {
            return None;
        }
        let mut r = Reader::new(b);
        let mut golden = key;
        let mut choose = key && self.choice;
        if key {
            r.take(2);
        } else {
            golden = r.flag();
            if self.choice {
                self.smooth = r.flag();
                if self.smooth {
                    r.flag();
                }
                choose = self.version > 7 && r.flag()
            }
        }
        if choose {
            self.choose(&mut r)
        }
        let huffman = r.flag();
        let source = match second {
            None => Source::Shared,
            Some(n) => {
                let part = data.get(n..).unwrap_or_default();
                if huffman {
                    Source::Huffman(Bits::new(part), Box::new(Codes::new(&self.models)))
                } else {
                    Source::Apart(Reader::new(part))
                }
            }
        };
        self.frame(r, source, key, quality);
        let done = self.last.clone()?;
        if golden {
            self.golden = Some(done.clone())
        }
        self.show(m, &done)
    }
    /// Read how to interpolate.
    fn choose(&mut self, r: &mut Reader) {
        let f = &mut self.filter;
        if r.flag() {
            f.mode = 2;
            f.flat = (r.take(5) as i32) << if self.version < 8 { 5 } else { 0 };
            f.longest = 2 << r.take(3)
        } else {
            f.mode = r.flag() as u8
        }
        f.set = if self.version > 7 { r.take(4) } else { 16 }
    }
    /// Decode the models and all macroblocks.
    fn frame(&mut self, r: Reader, mut source: Source, key: bool, quality: usize) {
        let mut r = r;
        if key {
            self.models = Models::default();
            self.order = Order::new(&self.models.bands, self.version);
            self.motion.fill((INTRA, [0; 2]))
        } else {
            self.models.read_kinds(&mut r);
            self.models.read_vectors(&mut r)
        }
        if self.models.read_levels(&mut r, key) {
            self.order = Order::new(&self.models.bands, self.version)
        }
        if let Source::Huffman(_, codes) = &mut source {
            **codes = Codes::new(&self.models)
        }
        let mut now = match self.spare.take() {
            Some(f) => f,
            None => Frame::new(self.cols, self.rows),
        };
        self.above.fill([NOTHING; 4]);
        let mut parts = Parts {
            r,
            source,
            kind: STILL,
            // Means of the last block of each plane by what it refers to.
            means: [[0; 3], [128, 0, 0], [128, 0, 0]],
            step: [DC_STEP, AC_STEP].map(|s| 4 * s[quality] as i16),
            limit: LIMIT[quality] as i32,
        };
        let mut intact = true;
        for row in 0..self.rows {
            let mut left = [NOTHING; 4];
            for col in 0..self.cols {
                let mut blocks = Blocks {
                    data: [[0; 64]; 6],
                    reach: [0; 6],
                };
                let mut vectors = [[0; 2]; 6];
                let at = row * self.cols + col;
                let mut kind = if key { INTRA } else { STILL };
                if intact {
                    if !key {
                        kind = self.motion(&mut parts, [col, row], &mut vectors)
                    }
                    intact = self
                        .blocks(&mut parts, &mut blocks, &mut left, col)
                        .is_some();
                    if !intact {
                        // Show the last picture in the rest of this one.
                        blocks.data = [[0; 64]; 6];
                        vectors = [[0; 2]; 6];
                        kind = if key { INTRA } else { STILL }
                    }
                }
                if !intact {
                    self.motion[at] = (kind, [0; 2])
                }
                let from = SOURCE[kind as usize];
                parts.predict(&mut blocks, from, &mut left, &mut self.above[col]);
                self.draw(&mut now, &parts, [col, row], from, &vectors, &blocks)
            }
        }
        let old = self.last.replace(Arc::new(now));
        self.spare = old.and_then(|f| Arc::try_unwrap(f).ok())
    }
    /// Find the two closest different vectors around a macroblock that refer
    /// to the same picture. Returns the context they give and whether the
    /// first one is next to it.
    fn candidates(&self, [col, row]: [usize; 2], from: usize) -> ([Vector; 2], usize, bool) {
        let mut found = [[0; 2]; 2];
        let (mut n, mut close) = (0, false);
        for (i, [dx, dy]) in NEAR.iter().enumerate() {
            let x = col.wrapping_add_signed(*dx as isize);
            let y = row.wrapping_add_signed(*dy as isize);
            if x >= self.cols || y >= self.rows {
                continue;
            }
            let (kind, v) = self.motion[y * self.cols + x];
            if SOURCE[kind as usize] != from || v == found[0] || v == [0; 2] {
                continue;
            }
            found[n] = v;
            n += 1;
            if n == 2 {
                break;
            }
            close = i < 2
        }
        (found, [1, 2, 0][n], close)
    }
    /// Read a vector as the difference to the first candidate.
    fn delta(&self, r: &mut Reader, first: Vector, close: bool) -> Vector {
        let mut v = if close { first } else { [0; 2] };
        for (i, v) in v.iter_mut().enumerate() {
            let [long, sign] = self.models.long[i];
            let d = if r.bit(long) {
                let p = &self.models.full[i];
                let mut d = [0, 1, 2, 7, 6, 5, 4]
                    .iter()
                    .fold(0, |d, &k| d | (r.bit(p[k]) as i16) << k);
                // Otherwise the number would have had a short code.
                if d & 0xf0 == 0 || r.bit(p[3]) {
                    d |= 8
                }
                d
            } else {
                r.tree(&DELTA_TREE, &self.models.short[i]) as i16
            };
            let minus = d != 0 && r.bit(sign);
            *v = v.wrapping_add(if minus { -d } else { d })
        }
        v
    }
    /// Read the kind of a macroblock and its vectors.
    fn motion(&mut self, p: &mut Parts, at: [usize; 2], vectors: &mut [Vector; 6]) -> u8 {
        let r = &mut p.r;
        let (mut found, context, mut close) = self.candidates(at, 1);
        let model = &self.models.kinds[context][p.kind as usize];
        if !r.bit(model[0]) {
            p.kind = r.tree(&KIND_TREE, &model[1..]) as u8
        }
        let kind = p.kind;
        let place = at[1] * self.cols + at[0];
        if SOURCE[kind as usize] == 2 && kind != GOLDEN_STILL {
            (found, _, close) = self.candidates(at, 2)
        }
        let mut whole = [0; 2];
        match kind {
            STILL | INTRA | GOLDEN_STILL => (),
            DELTA | GOLDEN_DELTA => whole = self.delta(r, found[0], close),
            FIRST | GOLDEN_FIRST => whole = found[0],
            FOUR => {
                let kinds = [(); 4].map(|_| match r.take(2) {
                    0 => STILL,
                    n => n as u8 + 1,
                });
                let mut sum = [0i32; 2];
                for (v, kind) in vectors.iter_mut().zip(kinds) {
                    *v = match kind {
                        STILL => [0; 2],
                        DELTA => self.delta(r, found[0], close),
                        SECOND => found[1],
                        _ => found[0],
                    };
                    for (s, v) in sum.iter_mut().zip(v) {
                        *s += *v as i32
                    }
                }
                // Halves are rounded away from zero.
                let mean = sum.map(|s| (s + 2 - (s <= 0) as i32 >> 2) as i16);
                (vectors[4], vectors[5]) = (mean, mean);
                self.motion[place] = (kind, vectors[3]);
                return kind;
            }
            _ => whole = found[1],
        }
        self.motion[place] = (kind, whole);
        *vectors = [whole; 6];
        kind
    }
    /// Read the coefficients of a macroblock.
    fn blocks(
        &mut self,
        p: &mut Parts,
        out: &mut Blocks,
        left: &mut [Edge; 4],
        col: usize,
    ) -> Option<()> {
        let step = p.step[1];
        let (models, order) = (&self.models, &self.order);
        let r = match &mut p.source {
            Source::Huffman(b, codes) => {
                for (i, block) in out.data.iter_mut().enumerate() {
                    let end = huffman(b, codes, order, i / 4, step, block)?;
                    out.reach[i] = order.reach[end]
                }
                return Some(());
            }
            Source::Apart(r) => r,
            Source::Shared => &mut p.r,
        };
        if !r.intact() {
            return None;
        }
        let above = &mut self.above[col];
        for (i, block) in out.data.iter_mut().enumerate() {
            let (a, l) = (&mut above[ABOVE[i]], &mut left[LEFT[i]]);
            let near = a.coded as usize + l.coded as usize;
            let end = arithmetic(r, models, order, [i / 4, near], step, block);
            out.reach[i] = order.reach[end];
            a.coded = block[0] != 0;
            l.coded = a.coded
        }
        Some(())
    }
    /// Predict a macroblock and add its differences.
    fn draw(
        &self,
        now: &mut Frame,
        p: &Parts,
        [col, row]: [usize; 2],
        from: usize,
        vectors: &[Vector; 6],
        blocks: &Blocks,
    ) {
        let old = [&None, &self.last, &self.golden][from].as_deref();
        for (i, block) in blocks.data.iter().enumerate() {
            let k = i.saturating_sub(3);
            let stride = now.stride >> (k > 0) as usize;
            let [x, y] = match k {
                0 => [16 * col + 8 * (i & 1), 16 * row + 8 * (i >> 1)],
                _ => [8 * col, 8 * row],
            };
            let out = &mut now.planes[k][y * stride + x..];
            let reach = blocks.reach[i];
            let Some(old) = old else {
                dsp::inverse(out, stride, block, reach, true);
                continue;
            };
            let size = [stride, old.planes[k].len() / stride].map(|v| v as i32);
            let v = vectors[i].map(i32::from);
            let mut b = self.fetch(
                &old.planes[k],
                size,
                [x as i32, y as i32],
                v,
                k > 0,
                p.limit,
            );
            if reach > 1 {
                dsp::inverse(&mut b, 8, block, reach, false)
            } else if block[0] != 0 {
                dsp::shift(&mut b, (block[0] as i32 + 15 >> 5) as i16)
            }
            for (out, b) in out.chunks_mut(stride).zip(b.as_chunks::<8>().0) {
                out[..8].copy_from_slice(b)
            }
        }
    }
    /// A block of the reference at a distance.
    fn fetch(
        &self,
        plane: &[u8],
        size: [i32; 2],
        at: [i32; 2],
        v: Vector32,
        chroma: bool,
        limit: i32,
    ) -> [u8; 64] {
        // Vectors count quarter samples, which are eighths in chroma.
        let unit = if chroma { 8 } else { 4 };
        let whole = v.map(|v| v / unit);
        let part = v.map(|v| (v & unit - 1) * (8 / unit));
        let mut near = [0; 12 * 16];
        dsp::window(plane, size, [0, 1].map(|i| at[i] + whole[i] - 2), &mut near);
        // The edges between blocks of the reference are smoothed.
        if self.smooth {
            dsp::deblock(&mut near, whole.map(|v| (v & 7) as usize), limit)
        }
        // Divisions above round towards zero, but fractions count up.
        let back = [0, 1].map(|i| (part[i] != 0 && v[i] < 0) as usize);
        let start = 2 - back[0] + 16 * (2 - back[1]);
        let [x, y] = part.map(|p| p as usize);
        let f = self.filter;
        let long = v.iter().any(|v| v.abs() > f.longest) && f.longest != 0;
        let four = match f.mode {
            _ if chroma || x + y == 0 => false,
            2 => !long && (f.flat == 0 || dsp::variance(&near[34..]) >= f.flat),
            n => n == 1,
        };
        let mut out = [0; 64];
        if four {
            dsp::sharp(
                &mut out,
                &near,
                start,
                &FILTERS[f.set][x],
                &FILTERS[f.set][y],
            )
        } else {
            dsp::linear(&mut out, &near[start..], x as u16, y as u16)
        }
        out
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
            let (w, h) = (w + half >> half, h + half >> half);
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
        m.picture_sized(out.into(), 8, color::Chroma::C420, m.signal, (w, h))
    }
}
type Vector32 = [i32; 2];
// Neighbours above and to the left of the six blocks.
const ABOVE: [usize; 6] = [0, 1, 0, 1, 2, 3];
const LEFT: [usize; 6] = [0, 0, 1, 1, 2, 3];

/// What changes while a picture is decoded.
struct Parts<'a> {
    r: Reader<'a>,
    source: Source<'a>,
    kind: u8,
    means: [[i16; 3]; 3],
    /// Quantiser steps of the mean and the rest.
    step: [i16; 2],
    limit: i32,
}
impl Parts<'_> {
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
/// Read a block and return where it ends.
fn arithmetic(
    r: &mut Reader,
    models: &Models,
    order: &Order,
    [chroma, near]: [usize; 2],
    step: i16,
    out: &mut [i16; 64],
) -> usize {
    let mut p = &models.mean[chroma];
    let mut head: &[u8] = &models.near[chroma][near];
    let mut i = 0;
    let mut after = 1;
    while i < 64 {
        let mut run = 1;
        if i > 1 && after == 0 || r.bit(head[0]) {
            let v = if !r.bit(head[2]) {
                after = 1;
                1
            } else {
                after = 2;
                if r.bit(head[3]) {
                    let n = r.tree(&SIZE_TREE, &p[6..]);
                    let bits = EXTRA[n].iter().enumerate().rev();
                    bits.fold(BASE[n + 5], |v, (k, &p)| v + ((r.bit(p) as i32) << k))
                } else if r.bit(head[4]) {
                    3 + r.bit(p[5]) as i32
                } else {
                    2
                }
            };
            let v = if r.flag() { -v } else { v } as i16;
            out[order.place[i] as usize] = if i > 0 { v.wrapping_mul(step) } else { v }
        } else {
            after = 0;
            if i > 0 {
                if !r.bit(head[1]) {
                    break;
                }
                let p = &models.runs[(i >= 6) as usize];
                run = r.tree(&RUN_TREE, p);
                if run == 0 {
                    run = (0..6).fold(9, |v, k| v + ((r.bit(p[8 + k]) as usize) << k))
                }
            }
        }
        i += run;
        if i < 64 {
            p = &models.levels[chroma][after][GROUP[i] as usize];
            head = p
        }
    }
    i.min(64)
}
/// The same for blocks in Huffman codes.
fn huffman(
    b: &mut Bits,
    codes: &mut Codes,
    order: &Order,
    chroma: usize,
    step: i16,
    out: &mut [i16; 64],
) -> Option<usize> {
    let mut code = &codes.mean[chroma];
    let mut i = 0;
    while i < 64 {
        let mut run = 1;
        let mut after = 0;
        if i < 2 && codes.none[i][chroma] > 0 {
            codes.none[i][chroma] -= 1;
            if i == 1 {
                break;
            }
        } else {
            match code.read(b)? {
                0 if i == 0 => codes.none[0][chroma] = count(b)?,
                0 => {
                    run += codes.runs[(i >= 6) as usize].read(b)?;
                    if run >= 9 {
                        run += b.get(6)?
                    }
                }
                11 => {
                    if i == 1 {
                        codes.none[1][chroma] = count(b)?
                    }
                    break;
                }
                token => {
                    let more = match token {
                        ..=4 => 0,
                        5..=9 => b.get(token - 4)?,
                        _ => b.get(11)?,
                    };
                    let v = (BASE[token] + more as i32) as i16;
                    after = 1 + (v > 1) as usize;
                    let v = if b.flag()? { -v } else { v };
                    out[order.place[i] as usize] = if i > 0 { v.wrapping_mul(step) } else { v }
                }
            }
        }
        i += run;
        if i < 64 {
            code = &codes.levels[chroma][after][GROUP[i].min(3) as usize]
        }
    }
    Some(i.min(64))
}
#[cfg(test)]
mod tests {
    use super::*;

    /// Key pictures and others of random data, which mostly decode.
    #[test]
    fn random_data_gives_pictures() {
        let mut seed = 3u32;
        let mut byte = move || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u8
        };
        for version in [6, 7, 8] {
            for apart in [0, 1] {
                let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
                let mut m = Media::default();
                // Nothing can start with a picture that refers to another.
                assert!(d.packet(&mut m, &[128, 1, 2, 3, 4]).is_none());
                for i in 0..40u8 {
                    let key = i % 8 == 0;
                    let mut data = vec![apart | (i % 64) << 1 | if key { 0 } else { 128 }];
                    if key {
                        data.push(version << 3 | 2)
                    }
                    if apart == 1 {
                        data.extend([0, 60])
                    }
                    if key {
                        data.extend([2, 3, 2, 3])
                    }
                    data.extend((0..400).map(|_| byte()));
                    d.packet(&mut m, &data).unwrap();
                    assert_eq!(m.frames.len(), i as usize + 1);
                }
                assert_eq!((m.w, m.h), (40, 30));
                d.reset();
                assert!(d.packet(&mut m, &[128; 90]).is_none());
            }
        }
    }
    #[test]
    fn size_changes_between_key_pictures() {
        let mut d = Decoder::new(Form::Flash, [40, 30], &[]);
        let mut m = Media::default();
        for (rows, cols) in [(2, 3), (5, 7), (5, 7), (1, 1), (9, 2), (9, 2)] {
            let mut data = vec![20, 8 << 3 | 2, rows, cols, rows, cols];
            data.extend((0..400).map(|i| (i * 37 % 251) as u8));
            let _ = d.packet(&mut m, &data);
            data[0] |= 128;
            let _ = d.packet(&mut m, &data);
        }
    }
    #[test]
    fn codes_follow_the_models() {
        // Even odds split the eleven tokens as their tree does.
        let code = Code::new(&[128; 11], &SPLIT);
        let mut lengths = [0; 12];
        for v in 0..1u32 << 12 {
            let bits = (v << 20).to_be_bytes();
            let mut b = Bits::new(&bits);
            let token = code.read(&mut b).unwrap();
            lengths[token] = b.pos
        }
        let total: f64 = lengths.iter().map(|&n| 0.5f64.powi(n as i32)).sum();
        assert_eq!(total, 1.);
    }
}
