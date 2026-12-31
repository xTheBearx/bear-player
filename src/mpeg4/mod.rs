//! The family of video formats around H.263: MPEG-4 Part 2 (Xvid, DivX),
//! H.263 with its later annexes, Sorenson Spark, and the MPEG-4 variants of
//! Microsoft up to Windows Media Video 8.
mod h263;
mod headers;
mod layer;
mod motion;
mod ms;
mod predictors;
mod reconstruct;
mod scan;
mod slices;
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
