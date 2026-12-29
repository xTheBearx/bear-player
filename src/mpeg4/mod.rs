//! The family of video formats around H.263: MPEG-4 Part 2 (Xvid, DivX),
//! H.263 with its later annexes, Sorenson Spark, and the MPEG-4 variants of
//! Microsoft up to Windows Media Video 8.
mod h263;
mod headers;
mod layer;
mod motion;
mod ms;
mod scan;
pub(crate) mod tables;
mod texture;
mod transform;
mod x8;

use crate::{Media, bits::Bits, color, simd::vectorized};
pub(crate) use headers::Stream;
use headers::{Bugs, Header, Vop};
use motion::{Block as Prediction, Motion, Plane, Vector, Warp};
pub(crate) use scan::{Scan, Shot};
use std::sync::Arc;
use tables::*;
use texture::{Block, Memory};
use transform::Transform;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Flavour {
    /// The FourCC tells about encoders that do not sign their streams.
    Mpeg4([u8; 4]),
    H263([u8; 4]),
    /// Intel's version, with another header.
    Intel,
    /// Sorenson Spark.
    Flash,
    /// MS-MPEG4 1 to 3, and 4 and 5 for Windows Media Video 7 and 8.
    Microsoft(u8),
}
impl Flavour {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mpeg4(_) => "MPEG-4 Part 2",
            Self::H263(_) => "H.263",
            Self::Intel => "Intel H.263",
            Self::Flash => "Sorenson Spark",
            Self::Microsoft(1) => "MS-MPEG4 version 1",
            Self::Microsoft(2) => "MS-MPEG4 version 2",
            Self::Microsoft(3) => "MS-MPEG4 version 3",
            Self::Microsoft(4) => "Windows Media Video 7",
            Self::Microsoft(_) => "Windows Media Video 8",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    I,
    P,
    B,
    /// Predicted, with global motion.
    S,
}

/// A number of given length whose first bit tells the sign.
fn value(b: &mut Bits, n: usize) -> Option<i32> {
    let v = b.get(n)? as i32;
    Some(if v >> (n - 1) == 0 {
        v - (1 << n) + 1
    } else {
        v
    })
}
fn median(a: i32, b: i32, c: i32) -> i32 {
    a.max(b).min(a.min(b).max(c))
}

// What later pictures want to know about a macroblock.
const INTRA: u8 = 1;
const SKIPPED: u8 = 2;
const FOUR: u8 = 4;
const FIELDS: u8 = 8;
/// How streams with short headers are read.
const SHORT: Flavour = Flavour::H263(*b"s263");
fn short_header(data: &[u8]) -> bool {
    let first = data.first_chunk().map(|b| u32::from_be_bytes(*b));
    first.is_some_and(|v| v >> 10 == 32)
}
/// Without content, though its prediction may move.
const EMPTY: u8 = 16;

#[derive(Clone)]
struct Frame {
    planes: [Vec<u8>; 3],
    stride: usize,
    /// One vector for each luma block, with room around them.
    vectors: Vec<[i16; 2]>,
    kinds: Vec<u8>,
    fields: Vec<([[i16; 2]; 2], [bool; 2])>,
    intra: bool,
}
impl Frame {
    fn new(mw: usize, mh: usize) -> Self {
        let n = mw * mh;
        Self {
            planes: [vec![0; n * 256], vec![128; n * 64], vec![128; n * 64]],
            stride: mw * 16,
            vectors: vec![[0; 2]; (2 * mw + 2) * (2 * mh + 2)],
            kinds: vec![0; n],
            fields: vec![Default::default(); n],
            intra: false,
        }
    }
    fn stride(&self, plane: usize) -> usize {
        self.stride >> u32::from(plane > 0)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Whole,
    Four,
    Fields,
}
/// The macroblock at hand.
#[derive(Clone)]
struct Macroblock {
    kind: u8,
    intra: bool,
    global: bool,
    shape: Shape,
    forward: bool,
    backward: bool,
    vectors: [[Vector; 4]; 2],
    select: [[bool; 2]; 2],
    /// Lines of each field have their own transform.
    interlaced: bool,
    coded: [bool; 6],
    /// Predict more than the first coefficient.
    ac: bool,
    from_left: bool,
}
impl Default for Macroblock {
    fn default() -> Self {
        Self {
            kind: 0,
            intra: false,
            global: false,
            shape: Shape::Whole,
            forward: true,
            backward: false,
            vectors: [[[0; 2]; 4]; 2],
            select: [[false; 2]; 2],
            interlaced: false,
            coded: [false; 6],
            ac: false,
            from_left: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Decoder {
    flavour: Flavour,
    stream: Stream,
    modes: h263::Modes,
    ms: ms::State,
    size: [usize; 2],
    /// Macroblocks in each direction.
    count: [usize; 2],
    now: Frame,
    last: Option<Arc<Frame>>,
    next: Option<Arc<Frame>>,
    spare: Vec<Frame>,
    head: Vop,
    transform: Transform,
    quarter: bool,
    quant: i32,
    /// Quantiser of each macroblock.
    quants: Vec<u8>,
    done: Vec<bool>,
    memory: [Memory; 3],
    /// Backward vectors, which H.263 predicts from neighbours.
    behind: Vec<[i16; 2]>,
    at: [usize; 2],
    /// Where the current part of the picture began.
    start: [usize; 2],
    first: bool,
    predicted: [[Vector; 2]; 2],
    mb: Macroblock,
    blocks: Box<[Block; 6]>,
    /// Predictions from up to two pictures.
    ahead: Box<[Prediction; 2]>,
    parts: Vec<layer::Part>,
    left: usize,
    /// A B picture that shared the packet of the picture before it.
    queue: Vec<u8>,
    /// Pictures decoded, and those of them that were complete and used about
    /// all of their data. Wrong settings or damage hardly ever do.
    pub pictures: [usize; 2],
}

/// Bits that may be read beyond the end before decoding stops.
const SLACK: usize = 64;

impl Decoder {
    pub fn new(flavour: Flavour) -> Self {
        let mut stream = Stream::default();
        if let Flavour::Mpeg4(tag) = flavour {
            stream.tag = tag.map(|c| c.to_ascii_uppercase())
        }
        Self {
            flavour,
            stream,
            modes: Default::default(),
            ms: Default::default(),
            size: [0; 2],
            count: [0; 2],
            now: Frame::new(0, 0),
            last: None,
            next: None,
            spare: vec![],
            head: Vop {
                kind: Kind::I,
                low: false,
                dc_limit: 0,
                top_first: false,
                alternate: false,
                quant: 1,
                codes: [1; 2],
                warp: Warp::default(),
                times: [0; 2],
                field_times: [0; 2],
                time: 0,
            },
            transform: Transform::Common,
            quarter: false,
            quant: 1,
            quants: vec![],
            done: vec![],
            memory: [0; 3].map(|_| Memory::new(0, 0)),
            behind: vec![],
            at: [0; 2],
            start: [0; 2],
            first: true,
            predicted: [[[0; 2]; 2]; 2],
            mb: Macroblock::default(),
            blocks: Box::new([[0; 64]; 6]),
            ahead: Box::new([Prediction::EMPTY; 2]),
            parts: vec![],
            left: 0,
            queue: vec![],
            pictures: [0; 2],
        }
    }
    /// Some formats leave the size of pictures to the container.
    pub fn sized(mut self, size: [usize; 2]) -> Self {
        self.stream.size = size;
        self
    }
    pub fn reset(&mut self) {
        self.last = None;
        self.next = None;
        self.queue.clear();
        self.stream.reset()
    }
    /// Headers from the container.
    pub fn configure(&mut self, data: &[u8]) {
        self.ms_configure(data);
        if let Flavour::Mpeg4(_) = self.flavour {
            let mut b = Bits::new(data);
            // One header may be cut off or unknown, and yet the others count.
            let _ = self.stream.read(&mut b);
        }
    }
    /// Decode one packet. Returns whether there is a picture to show.
    pub fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<bool> {
        if let Flavour::Mpeg4(_) = self.flavour {
            // Old phones put plain H.263 where MPEG-4 is expected.
            if !self.stream.ready && short_header(data) {
                self.flavour = SHORT;
                return self.packet(m, data);
            }
            return self.part_2(m, data);
        }
        if let Flavour::Microsoft(version) = self.flavour {
            return self.ms_packet(m, data, version);
        }
        let mut b = Bits::new(data);
        b.end += SLACK;
        let mut stream = self.stream.clone();
        let mut modes = self.modes;
        if !stream.h263(self.flavour, &mut modes, &mut self.head, &mut b)? {
            return Some(false);
        }
        self.stream = stream;
        self.modes = modes;
        self.size = self.stream.size;
        self.decode(m, &mut b)
    }
    /// A packet of an MPEG-4 stream, in which a B picture may come along with
    /// the reference that it needs. It then takes the place of the empty
    /// picture that follows.
    fn part_2(&mut self, m: &mut Media, data: &[u8]) -> Option<bool> {
        let stored = std::mem::take(&mut self.queue);
        let packed = self.stream.encoder.packed;
        let fresh = |d: &[u8]| {
            let code = d.windows(4).find(|w| w[..3] == [0, 0, 1]);
            code.is_some_and(|w| w[3] == 0xb0)
        };
        let use_stored = !stored.is_empty() && (packed && !fresh(data) || data.len() <= 19);
        let source = if use_stored { &stored } else { data };
        let mut b = Bits::new(source);
        b.end += SLACK;
        let shown = match self.stream.read(&mut b)? {
            Header::Picture(v) => {
                self.head = *v;
                self.size = self.stream.size;
                self.quarter = self.stream.quarter;
                self.transform = if self.stream.encoder.xvid.is_some() {
                    Transform::Xvid
                } else {
                    Transform::Common
                };
                self.decode(m, &mut b)
            }
            Header::Empty | Header::None => return Some(false),
        };
        if self.stream.encoder.packed {
            let from = if use_stored { 0 } else { b.pos / 8 };
            if let Some(rest) = data.get(from..)
                && let Some(i) = rest.windows(4).position(|w| w == [0, 0, 1, 0xb6])
                && rest.len() > 7
                && rest.get(i + 4).is_some_and(|c| c & 0x40 == 0)
            {
                self.queue = rest.to_vec()
            }
        }
        shown
    }
    /// Make room for pictures of the current size.
    fn resize(&mut self, m: &mut Media) -> Option<()> {
        let [w, h] = self.size;
        if w == 0 || h == 0 || w * h > 1 << 26 {
            return None;
        }
        if m.w == 0 {
            let [n, d] = self.stream.rate;
            let fps = if n > 0 && d > 0 && n / d <= 240 {
                n as f64 / d as f64
            } else {
                25.
            };
            m.dimensions(w, h, fps)?
        }
        let [mw, mh] = self.size.map(|v| v.div_ceil(16));
        if self.count != [mw, mh] || self.quants.is_empty() {
            self.count = [mw, mh];
            self.last = None;
            self.next = None;
            self.spare.clear();
            self.now = Frame::new(mw, mh);
            self.quants = vec![0; mw * mh];
            self.done = vec![false; mw * mh];
            self.parts = vec![layer::Part::default(); mw * mh];
            self.behind = vec![[0; 2]; self.now.vectors.len()];
            self.memory = [
                Memory::new(2 * mw, 2 * mh),
                Memory::new(mw, mh),
                Memory::new(mw, mh),
            ];
        }
        Some(())
    }
    /// Decode the picture that follows its header.
    fn decode(&mut self, m: &mut Media, b: &mut Bits) -> Option<bool> {
        let blocks = self.size[0].div_ceil(16) * self.size[1].div_ceil(16);
        // Even a picture of skipped macroblocks has a bit for each.
        if self.head.kind != Kind::B && blocks / 2 > (b.data.len() * 8).saturating_sub(b.pos) {
            return None;
        }
        self.decode_with(m, b, |d, b| {
            d.slices(b);
            Some(())
        })
    }
    fn decode_with(
        &mut self,
        m: &mut Media,
        b: &mut Bits,
        content: impl FnOnce(&mut Self, &mut Bits) -> Option<()>,
    ) -> Option<bool> {
        self.resize(m)?;
        let kind = self.head.kind;
        if kind != Kind::B {
            if kind != Kind::I && self.next.is_none() {
                return None;
            }
            let old = std::mem::replace(&mut self.last, self.next.clone());
            if !self.modes.disposable {
                self.next = None
            }
            self.recycle(old)
        } else if self.last.is_none() || self.next.is_none() {
            return Some(false);
        }
        self.now.intra = kind == Kind::I;
        self.done.fill(false);
        self.quant = self.head.quant;
        self.mb.interlaced = false;
        self.at = [0; 2];
        let _ = content(self, b);
        self.pictures[0] += 1;
        self.pictures[1] += self.whole(b) as usize;
        self.conceal(m);
        self.show(m, &self.now)?;
        if kind != Kind::B && !self.modes.disposable {
            let [mw, mh] = self.count;
            let fresh = self.spare.pop().unwrap_or_else(|| Frame::new(mw, mh));
            self.next = Some(Arc::new(std::mem::replace(&mut self.now, fresh)));
        }
        Some(true)
    }
    /// Whether there was data for every macroblock and little is left. Streams
    /// of MPEG-4 tell the size themselves, and other units can follow.
    fn whole(&self, b: &Bits) -> bool {
        let all = b.data.len() * 8;
        let left = all as i64 - b.pos as i64;
        let told = matches!(self.flavour, Flavour::Mpeg4(_));
        self.done.iter().all(|&d| d) && left >= 0 && (told || left <= (all as i64 / 8).max(137))
    }
    /// Show the last reference once more.
    pub fn show_last(&mut self, m: &mut Media) -> Option<()> {
        let f = self.next.clone()?;
        self.show(m, &f)
    }
    fn recycle(&mut self, old: Option<Arc<Frame>>) {
        if let Some(f) = old.and_then(|f| Arc::try_unwrap(f).ok())
            && self.spare.len() < 2
        {
            self.spare.push(f)
        }
    }
    fn slices(&mut self, b: &mut Bits) {
        let mut origin = b.pos;
        let _ = self.slice(b);
        while self.at[1] < self.count[1] {
            if self.resynchronise(b, &mut origin).is_none() {
                break;
            }
            if let Flavour::Mpeg4(_) = self.flavour {
                self.forget()
            }
            let _ = self.slice(b);
        }
    }
    /// Find the header of the next part of the picture, right here or in the
    /// data since the last one.
    fn resynchronise(&mut self, b: &mut Bits, origin: &mut usize) -> Option<()> {
        if let Flavour::Mpeg4(_) = self.flavour {
            b.pos = (b.pos + 1).next_multiple_of(8)
        }
        let mut try_here = |b: &mut Bits| {
            let start = b.clone();
            let ok = b.peek(16) == 0 && self.part(b).is_some();
            if !ok {
                *b = start
            }
            ok
        };
        if !try_here(b) {
            b.pos = origin.next_multiple_of(8);
            loop {
                if b.pos + 27 > b.data.len() * 8 {
                    return None;
                }
                if try_here(b) {
                    break;
                }
                b.pos += 8
            }
        }
        *origin = b.pos;
        Some(())
    }
    fn part(&mut self, b: &mut Bits) -> Option<()> {
        if let Flavour::Mpeg4(_) = self.flavour {
            let [mw, mh] = self.count;
            let (at, quant) = self.stream.part(b, &mut self.head, mw * mh)?;
            self.at = [at % mw, at / mw];
            if quant > 0 {
                self.quant = quant as i32
            }
            return Some(());
        }
        self.group(b)
    }
    /// What came before does not serve for prediction any more.
    fn forget(&mut self) {
        let [x, y] = self.at;
        for (k, m) in self.memory.iter_mut().enumerate() {
            let n = if k == 0 { 2 } else { 1 };
            let from = m.at(n * x, n * y) - m.stride - 1;
            let to = (from + n * m.stride + 1).min(m.ac.len());
            m.ac[from..to].fill([0; 16])
        }
        self.predicted = Default::default()
    }
    /// Macroblocks up to the end of this part of the picture.
    fn slice(&mut self, b: &mut Bits) -> Option<()> {
        self.start = self.at;
        self.first = true;
        self.set_quant(self.quant);
        let split = matches!(self.flavour, Flavour::Mpeg4(_))
            && self.stream.partitioned
            && self.head.kind != Kind::B;
        if split {
            let quant = self.quant;
            self.partitions(b)?;
            self.at = self.start;
            self.first = true;
            self.set_quant(quant)
        }
        let [mw, mh] = self.count;
        while self.at[1] < mh {
            while self.at[0] < mw {
                if self.at == [self.start[0], self.start[1] + 1] {
                    self.first = false
                }
                self.mb = Macroblock {
                    interlaced: self.mb.interlaced,
                    from_left: self.mb.from_left,
                    ..Macroblock::default()
                };
                let end = if split {
                    self.split(b)
                } else if let Flavour::Mpeg4(_) = self.flavour {
                    self.macroblock(b)
                } else {
                    self.h263_macroblock(b)
                };
                let Some(end) = end else {
                    self.blocks.fill([0; 64]);
                    return None;
                };
                self.remember();
                self.reconstruct();
                if self.modes.filter {
                    self.smooth()
                }
                self.at[0] += 1;
                if end {
                    self.stream.padding_score -= 1;
                    if self.at[0] == mw {
                        self.at = [0, self.at[1] + 1]
                    }
                    return Some(());
                }
            }
            self.at = [0, self.at[1] + 1]
        }
        self.judge_padding(b);
        Some(())
    }
    /// The picture ended without the end of its data. Learn whether the
    /// encoder leaves out the bits that mark it.
    fn judge_padding(&mut self, b: &Bits) {
        let left = (b.data.len() * 8) as i64 - b.pos as i64;
        let score = &mut self.stream.padding_score;
        let split = self.stream.partitioned;
        if let Flavour::Mpeg4(_) = self.flavour {
            if split {
                self.stream.bugs.padding = false;
                return;
            }
            if left >= 48 && b.peek(24) == 0x4010 {
                *score += 32
            }
            if (0..137).contains(&left) {
                if left == 0 {
                    *score += 16
                } else if left != 1 {
                    let full = b.peek(8) | 0x7f >> (7 - (b.pos & 7)) == 0x7f;
                    *score += if full && left <= 8 {
                        -1
                    } else if full && (b.pos + 8) & 8 != 0 && left <= 16 {
                        4
                    } else {
                        1
                    }
                }
            }
            self.stream.bugs.padding = *score > -2
        }
    }
    fn index(&self) -> usize {
        self.at[1] * self.count[0] + self.at[0]
    }
    /// Position of a luma block among the vectors and predictors.
    fn corner(&self, n: usize) -> usize {
        self.memory[0].at(2 * self.at[0] + (n & 1), 2 * self.at[1] + (n >> 1))
    }
    /// Plane and position of any block among the predictors.
    fn place(&self, n: usize) -> (usize, usize) {
        if n < 4 {
            (0, self.corner(n))
        } else {
            (n - 3, self.memory[1].at(self.at[0], self.at[1]))
        }
    }
    fn set_quant(&mut self, q: i32) {
        self.quant = q.clamp(1, 31)
    }
    fn chroma_quant(&self) -> i32 {
        if self.modes.modified_quant {
            CHROMA_QUANT[self.quant as usize] as i32
        } else {
            self.quant
        }
    }
    /// The vector to expect for a block from those around it.
    fn expect(&mut self, n: usize, back: bool) -> Vector {
        let i = self.corner(n);
        let stride = self.memory[0].stride;
        let v = if back {
            &mut self.behind
        } else {
            &mut self.now.vectors
        };
        let read = |v: &[[i16; 2]], i: usize| v[i].map(i32::from);
        let a = read(v, i - 1);
        let c = i - stride + [2, 1, 1, 0][n] - usize::from(n == 3);
        let middle = |a: Vector, b: Vector, c: Vector| [0, 1].map(|k| median(a[k], b[k], c[k]));
        if self.first && n < 3 {
            let begins = self.at[0] == self.start[0];
            if n == 2 {
                let a = if begins {
                    v[i - 1] = [0; 2];
                    [0; 2]
                } else {
                    a
                };
                return middle(a, read(v, i - stride), read(v, c));
            }
            if n == 0 && begins {
                return [0; 2];
            }
            if self.at[0] + 1 == self.start[0] && matches!(self.flavour, Flavour::Mpeg4(_)) {
                let c = read(v, c);
                return if n == 0 && self.at[0] == 0 {
                    c
                } else {
                    middle(a, [0; 2], c)
                };
            }
            return a;
        }
        middle(a, read(v, i - stride), read(v, c))
    }
    /// One component of a vector as a difference.
    fn component(&mut self, b: &mut Bits, near: i32, code: usize) -> Option<i32> {
        let v = VECTOR.read(b)? as i32;
        if v == 0 {
            return Some(near);
        }
        let minus = b.flag()?;
        let shift = code - 1;
        let mut v = v;
        if shift > 0 {
            v = ((v - 1) << shift | b.get(shift)? as i32) + 1
        }
        let v = near + if minus { -v } else { v };
        if self.modes.long {
            return Some(if near < -31 && v < -63 {
                v + 64
            } else if near > 32 && v > 63 {
                v - 64
            } else {
                v
            });
        }
        let n = 27 - code as u32;
        Some(v << n >> n)
    }
    /// Keep the vectors for prediction and for B pictures.
    fn remember(&mut self) {
        let i = self.index();
        self.now.kinds[i] = self.mb.kind;
        self.quants[i] = self.quant as u8;
        if self.head.kind == Kind::B {
            return;
        }
        let v = self.mb.vectors[0];
        let mv = match self.mb.shape {
            Shape::Four => return,
            _ if self.mb.intra => [0; 2],
            Shape::Whole => v[0],
            Shape::Fields => {
                let small = [v[0], v[1]].map(|v| v.map(|v| v as i16));
                self.now.fields[i] = (small, self.mb.select[0]);
                let x = v[0][0] + v[1][0];
                [x >> 1 | x & 1, v[0][1] + v[1][1]]
            }
        };
        self.fill(mv, false)
    }
    fn fill(&mut self, mv: Vector, back: bool) {
        let mv = mv.map(|v| v as i16);
        let i = self.corner(0);
        let stride = self.memory[0].stride;
        let v = if back {
            &mut self.behind
        } else {
            &mut self.now.vectors
        };
        v[i..i + 2].fill(mv);
        v[i + stride..i + stride + 2].fill(mv)
    }
    /// No later block takes predictions from this macroblock.
    fn clean(&mut self) {
        for n in 0..6 {
            let (k, i) = self.place(n);
            self.memory[k].clear(i)
        }
    }
    /// Predict, transform and store the macroblock.
    fn reconstruct(&mut self) {
        let i = self.index();
        self.done[i] = true;
        let [x, y] = self.at;
        if !self.mb.intra {
            self.predict();
            for (k, plane) in self.now.planes.iter_mut().enumerate() {
                let side = if k == 0 { 16 } else { 8 };
                let stride = self.now.stride >> u32::from(k > 0);
                let from = if k == 0 {
                    &self.ahead[0].y[..]
                } else {
                    &self.ahead[0].c[k - 1][..]
                };
                let out = &mut plane[y * side * stride + x * side..];
                for (o, p) in out.chunks_mut(stride).zip(from.chunks_exact(side)) {
                    o[..side].copy_from_slice(p)
                }
            }
        }
        for n in 0..6 {
            if !self.mb.intra && !self.mb.coded[n] {
                continue;
            }
            let k = if n < 4 { 0 } else { n - 3 };
            let mut stride = self.now.stride(k);
            let mut at = if n < 4 {
                (16 * y + 8 * (n / 2)) * stride + 16 * x + 8 * (n % 2)
            } else {
                8 * y * stride + 8 * x
            };
            if n < 4 && self.mb.interlaced {
                at = (16 * y + n / 2) * stride + 16 * x + 8 * (n % 2);
                stride *= 2
            }
            if self.mb.intra || self.transform != Transform::Windows || !self.windows_split(n) {
                transform::inverse(self.transform, &mut self.blocks[n])
            }
            let c = &mut self.blocks[n];
            let out = &mut self.now.planes[k][at..];
            if self.mb.intra {
                put(out, stride, c)
            } else {
                add(out, stride, c)
            }
            c.fill(0)
        }
    }
    /// Predict the macroblock from one or two pictures.
    fn predict(&mut self) {
        let edge = if self.stream.bugs.edge && matches!(self.flavour, Flavour::Mpeg4(_)) {
            self.size
        } else {
            self.count.map(|v| 16 * v)
        }
        .map(|v| v as i32);
        let overlapped = self.modes.overlapped && self.head.kind != Kind::B;
        let around = overlapped.then(|| self.around());
        let mb = &self.mb;
        let mut second = false;
        for (list, used) in [mb.forward, mb.backward].into_iter().enumerate() {
            let Some(f) = (if list == 0 { &self.last } else { &self.next }) else {
                continue;
            };
            if !used {
                continue;
            }
            let plane = |k: usize| Plane {
                data: &f.planes[k],
                stride: f.stride(k),
                size: edge.map(|v| v >> u32::from(k > 0)),
            };
            let motion = Motion {
                planes: [plane(0), plane(1), plane(2)],
                size: self.size.map(|v| v as i32),
                at: self.at.map(|v| v as i32),
                quarter: self.quarter,
                low: self.head.low && self.head.kind != Kind::B,
                bugs: self.stream.bugs,
            };
            let out = &mut self.ahead[second as usize];
            let v = &mb.vectors[list];
            if let Some(around) = &around {
                motion.overlapped(out, around)
            } else if let Some(shift) = self.ms.cubic() {
                motion.cubic(out, v[0], shift)
            } else {
                match mb.shape {
                    Shape::Whole if mb.global => motion.global(out, &self.head.warp),
                    Shape::Whole => motion.whole(out, v[0]),
                    Shape::Four => motion.four(out, *v),
                    Shape::Fields => motion.fields(out, [v[0], v[1]], mb.select[list]),
                }
            }
            if second {
                let [a, b] = &mut *self.ahead;
                a.mix(b)
            }
            second = true
        }
    }
    /// Vectors of the macroblock and those next to it.
    fn around(&self) -> [[Vector; 4]; 4] {
        let [x, y] = self.at;
        let [mw, _] = self.count;
        let i = self.corner(0);
        let stride = self.memory[0].stride;
        let v = |i: usize| self.now.vectors[i].map(i32::from);
        let m = self.index();
        let intra = |m: usize| self.now.kinds[m] & INTRA != 0;
        let mut out = [[[0; 2]; 4]; 4];
        for r in 0..2 {
            for c in 0..2 {
                out[r + 1][c + 1] = v(i + r * stride + c)
            }
        }
        out[3] = out[2];
        out[0] = out[1];
        if y > 0 && !intra(m - mw) {
            out[0][1] = v(i - stride);
            out[0][2] = v(i - stride + 1)
        }
        for r in 0..2 {
            let row = &mut out[r + 1];
            row[0] = row[1];
            row[3] = row[2];
            if x > 0 && !intra(m - 1) {
                row[0] = v(i + r * stride - 1)
            }
            if x + 1 < mw && !intra(m + 1) {
                row[3] = v(i + r * stride + 2)
            }
        }
        out
    }
    /// The filter between blocks, over the edges that are complete now.
    fn smooth(&mut self) {
        let [x, y] = self.at;
        let i = self.index();
        let mw = self.count[0];
        let quant = |i: usize| {
            if self.now.kinds[i] & EMPTY != 0 {
                0
            } else {
                self.quants[i] as usize
            }
        };
        let bottom = y + 1 == self.count[1];
        let own = quant(i);
        let above = if y > 0 { quant(i - mw) } else { 0 };
        let corner = match above {
            0 if y > 0 && x > 0 => quant(i - mw - 1),
            q => q,
        };
        let beside = match own {
            0 if x > 0 => quant(i - 1),
            q => q,
        };
        let modified = self.modes.modified_quant;
        let chroma = |q: usize| {
            if modified {
                CHROMA_QUANT[q] as usize
            } else {
                q
            }
        };
        let planes = &mut self.now.planes;
        let stride = self.now.stride;
        let luma = (16 * y * stride + 16 * x) as isize;
        let colour = (8 * y * (stride / 2) + 8 * x) as isize;
        let s = stride as isize;
        let mut edge = |k: usize, at: isize, down: bool, q: usize| {
            if q > 0 {
                let stride = if k == 0 { stride } else { stride / 2 };
                deblock(&mut planes[k], at as usize, stride, down, STRENGTH[q])
            }
        };
        edge(0, luma + 8 * s, true, own);
        edge(0, luma + 8 * s + 8, true, own);
        if y > 0 {
            let q = if own > 0 { own } else { above };
            edge(0, luma, true, q);
            edge(0, luma + 8, true, q);
            edge(1, colour, true, chroma(q));
            edge(2, colour, true, chroma(q));
            edge(0, luma - 8 * s + 8, false, above);
            if x > 0 {
                edge(0, luma - 8 * s, false, corner);
                edge(1, colour - 4 * s, false, chroma(corner));
                edge(2, colour - 4 * s, false, chroma(corner));
            }
        }
        edge(0, luma + 8, false, own);
        if bottom {
            edge(0, luma + 8 * s + 8, false, own)
        }
        if x > 0 {
            edge(0, luma, false, beside);
            if bottom {
                edge(0, luma + 8 * s, false, beside);
                edge(1, colour, false, chroma(beside));
                edge(2, colour, false, chroma(beside));
            }
        }
    }
    /// Take what is missing from the last picture.
    fn conceal(&mut self, m: &mut Media) {
        if self.done.iter().all(|&d| d) {
            return;
        }
        m.recovered += 1;
        let [mw, _] = self.count;
        let stride = self.memory[0].stride;
        for i in 0..self.done.len() {
            if self.done[i] {
                continue;
            }
            let (x, y) = (i % mw, i / mw);
            self.now.kinds[i] = 0;
            let v = self.memory[0].at(2 * x, 2 * y);
            for r in [v, v + stride] {
                self.now.vectors[r..r + 2].fill([0; 2])
            }
            for k in 0..3 {
                let side = if k == 0 { 16 } else { 8 };
                let stride = self.now.stride(k);
                for r in 0..side {
                    let at = (y * side + r) * stride + x * side;
                    let out = &mut self.now.planes[k][at..at + side];
                    match &self.last {
                        Some(f) => out.copy_from_slice(&f.planes[k][at..at + side]),
                        None => out.fill(128),
                    }
                }
            }
        }
    }
    fn show(&self, m: &mut Media, f: &Frame) -> Option<()> {
        let [w, h] = self.size;
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let mut out = Vec::with_capacity(w * h + 2 * cw * ch);
        for (k, p) in f.planes.iter().enumerate() {
            let (w, h) = if k == 0 { (w, h) } else { (cw, ch) };
            for row in p.chunks_exact(f.stride(k)).take(h) {
                out.extend_from_slice(&row[..w])
            }
        }
        let mut signal = m.signal;
        if let Flavour::Mpeg4(_) = self.flavour {
            signal.full |= self.stream.full;
            if let Some([p, t, c]) = self.stream.colour {
                (signal.primaries, signal.transfer, signal.matrix) = (p, t, c)
            }
        }
        m.picture_sized(out.into(), 8, color::Chroma::C420, signal, (w, h))
    }
}
vectorized! {
fn put(out: &mut [u8], stride: usize, c: &Block) {
    for (out, row) in out.chunks_mut(stride).zip(c.as_chunks::<8>().0) {
        for (o, v) in out[..8].iter_mut().zip(row) {
            *o = (*v).clamp(0, 255) as u8
        }
    }
}
fn add(out: &mut [u8], stride: usize, c: &Block) {
    for (out, row) in out.chunks_mut(stride).zip(c.as_chunks::<8>().0) {
        for (o, v) in out[..8].iter_mut().zip(row) {
            *o = (*o as i32 + *v).clamp(0, 255) as u8
        }
    }
}
}
/// Smooth eight samples along an edge.
fn deblock(p: &mut [u8], at: usize, stride: usize, down: bool, strength: i32) {
    let (step, along) = if down { (stride, 1) } else { (1, stride) };
    for i in 0..8 {
        let at = at + i * along;
        let v = [0, 1, 2, 3].map(|k| p[at + k * step - 2 * step] as i32);
        let d = (v[0] - v[3] + 4 * (v[2] - v[1])) / 8;
        let n = (2 * strength - d.abs()).min(d.abs()).max(0) * d.signum();
        let most = n.abs() >> 1;
        let e = ((v[0] - v[3]) / 4).clamp(-most, most);
        let new = [v[0] - e, v[1] + n, v[2] - n, v[3] + e];
        for (k, v) in new.into_iter().enumerate() {
            p[at + k * step - 2 * step] = v.clamp(0, 255) as u8
        }
    }
}
