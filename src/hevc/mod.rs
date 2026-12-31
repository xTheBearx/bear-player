// H.265 / HEVC base layer: Main, Main 10, Main 12 and the range extensions.
// The base layer of multilayer streams plays; other layers are skipped.
mod cabac;
mod context;
mod decoding;
pub(crate) mod evidence;
mod filter;
mod hardware;
mod intra;
mod motion;
mod params;
mod predict;
pub(crate) mod probe;
mod residual;
mod slices;
mod transform;
mod unit;
use super::{
    Media,
    bits::Bits,
    codec::Shot,
    pool::{Crew, Finish, Progress, Rows, Shelf, Ticket, Tools, Writer},
};
use cabac::Cabac;
use motion::{Motion, Vector};
use params::*;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use unit::Worker;
/// Shape of the pixels in a sequence parameter set of the base layer.
pub(crate) fn shape(nal: &[u8]) -> Option<f64> {
    if nal.len() < 3 || nal[0] >> 1 & 63 != 33 || (nal[0] & 1, nal[1] >> 3) != (0, 0) {
        return None;
    }
    let mut data = vec![];
    unescape(&nal[2..], &mut data);
    Sequence::parse(&mut Bits::new(&data))?.1.shape
}
/// Samples of a colour, being written or being read.
struct Plane<D> {
    data: D,
    stride: usize,
    w: usize,
    h: usize,
}
/// What later pictures need of a picture. They may refer to it as soon as
/// decoding begins and wait for the rows they use.
struct Image {
    planes: Vec<Plane<Arc<Rows<u16>>>>,
    poc: i32,
    cols: usize,
    ctbs: usize,
    ctb: usize,
    motion: Arc<Rows<Motion>>,
    slice: Arc<Rows<u16>>,
    slices: OnceLock<Vec<SliceInfo>>,
    /// Rows of tree blocks whose vectors are known.
    rows: Arc<Progress>,
    /// Finished luma lines.
    lines: Arc<Progress>,
    /// The picture on a graphics card, if that decodes it.
    surface: OnceLock<crate::hardware::Surface>,
}
#[derive(Default, Clone, Copy)]
struct Sao {
    /// Zero off, one band, two edge.
    kind: u8,
    /// First band or edge direction.
    start: u8,
    offset: [i16; 4],
}
/// What later stages need to know about a slice.
#[derive(Clone)]
struct SliceInfo {
    first: usize,
    disabled: bool,
    across: bool,
    beta: i32,
    tc: i32,
    kind: usize,
    refs: [[(i32, bool); 16]; 2],
}
/// Side information that only the picture itself needs, kept for reuse.
#[derive(Default)]
struct Side {
    info: Vec<u8>,
    depth: Vec<u8>,
    modes: Vec<u8>,
    qp: Vec<i8>,
    tile: Vec<u16>,
    sao: Vec<[Sao; 3]>,
}
/// A picture in the making. Cells are 4x4 luma samples.
struct Canvas {
    image: Arc<Image>,
    planes: Vec<Plane<Writer<u16>>>,
    cols: usize,
    ctbs: usize,
    info: Vec<u8>,
    depth: Vec<u8>,
    modes: Vec<u8>,
    qp: Vec<i8>,
    motion: Writer<Motion>,
    slice: Writer<u16>,
    tile: Vec<u16>,
    sao: Vec<[Sao; 3]>,
    slices: Vec<SliceInfo>,
    // Dropped after the writers.
    _ends: [Finish; 2],
}
impl Canvas {
    const NONE: u16 = u16::MAX;
    /// Left edge of a coding or transform unit. The next bit is its top.
    const UNITS: u8 = 1;
    /// Left and top edges of prediction units.
    const PARTS: u8 = 4;
    const CODED: u8 = 16;
    const INTRA: u8 = 32;
    /// Samples no filter may change.
    const EXACT: u8 = 64;
    const SKIP: u8 = 128;
    fn new(s: &Sequence, poc: i32, shop: &Shop) -> Self {
        let cols = s.w.div_ceil(4);
        let cells = cols * s.h.div_ceil(4);
        let ctbs = s.w.div_ceil(1 << s.ctb);
        let blocks = ctbs * s.h.div_ceil(1 << s.ctb);
        let (dx, dy) = s.sub();
        let count = if s.format == 0 { 1 } else { 3 };
        let planes: Vec<_> = (0..count)
            .map(|i| {
                let (w, h) = if i == 0 {
                    (s.w, s.h)
                } else {
                    (s.w / dx, s.h / dy)
                };
                Plane {
                    data: shop.samples[i.min(1)].writer(w * h, 0),
                    stride: w,
                    w,
                    h,
                }
            })
            .collect();
        let motion = shop.motion.writer(cells, Motion::INTRA);
        let slice = shop.slice.writer(blocks, Self::NONE);
        let image = Arc::new(Image {
            planes: planes
                .iter()
                .map(|p| Plane {
                    data: p.data.rows().clone(),
                    stride: p.stride,
                    w: p.w,
                    h: p.h,
                })
                .collect(),
            poc,
            cols,
            ctbs,
            ctb: s.ctb,
            motion: motion.rows().clone(),
            slice: slice.rows().clone(),
            slices: OnceLock::new(),
            rows: Default::default(),
            lines: Default::default(),
            surface: Default::default(),
        });
        Self {
            planes,
            cols,
            ctbs,
            info: vec![],
            depth: vec![],
            modes: vec![],
            qp: vec![],
            motion,
            slice,
            tile: vec![],
            sao: vec![],
            slices: vec![],
            _ends: [&image.rows, &image.lines].map(|p| Finish(p.clone())),
            image,
        }
    }
    /// Get ready for the first block.
    fn equip(&mut self, side: Side) {
        let (cells, blocks) = (self.motion.rows().len(), self.slice.rows().len());
        // Every cell is written before it is read, except the block tables.
        (self.info, self.depth, self.modes) = (side.info, side.depth, side.modes);
        (self.qp, self.tile, self.sao) = (side.qp, side.tile, side.sao);
        self.info.resize(cells, 0);
        self.depth.resize(cells, 0);
        self.modes.resize(cells, 1);
        self.qp.resize(cells, 0);
        self.tile.resize(blocks, 0);
        self.sao.clear();
        self.sao.resize(blocks, Default::default());
        self.slice.from(0).fill(Self::NONE)
    }
    /// End decoding and return the memory of the side information.
    fn close(self) -> Side {
        if !self.slices.is_empty() {
            let _ = self.image.slices.set(self.slices);
        }
        Side {
            info: self.info,
            depth: self.depth,
            modes: self.modes,
            qp: self.qp,
            tile: self.tile,
            sao: self.sao,
        }
    }
    fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    fn fill(&mut self, x: usize, y: usize, n: usize, f: impl Fn(&mut Self, usize)) {
        let start = self.cell(x, y);
        for j in 0..n / 4 {
            for i in 0..n / 4 {
                f(self, start + j * self.cols + i)
            }
        }
    }
    /// Mark the left and top edges of a block.
    fn mark(&mut self, x: usize, y: usize, w: usize, h: usize, edge: u8) {
        let start = self.cell(x, y);
        for i in 0..h / 4 {
            self.info[start + i * self.cols] |= edge
        }
        for v in &mut self.info[start..start + w / 4] {
            *v |= edge << 1
        }
    }
}
impl Image {
    fn cell(&self, x: usize, y: usize) -> usize {
        y / 4 * self.cols + x / 4
    }
    fn slice_at(&self, x: usize, y: usize) -> Option<&SliceInfo> {
        let i = (y >> self.ctb) * self.ctbs + (x >> self.ctb);
        self.slices.get()?.get(*self.slice.get(i) as usize)
    }
}
#[derive(Clone)]
struct Reference {
    pic: Arc<Image>,
    long: bool,
}
/// Decoding order of the tree blocks of a picture.
struct Order {
    /// Raster address and tile of every block in decoding order.
    blocks: Vec<(u32, u16)>,
    position: Vec<u32>,
    tiles: Vec<[usize; 4]>,
}
impl Order {
    fn new(s: &Sequence, p: &Parameters) -> Option<Self> {
        let cols = s.w.div_ceil(1 << s.ctb);
        let rows = s.h.div_ceil(1 << s.ctb);
        let tiles = match &p.tiles {
            Some(t) => t.layout(cols, rows)?,
            None => vec![[0, cols, 0, rows]],
        };
        let mut blocks = Vec::with_capacity(cols * rows);
        let mut position = vec![0; cols * rows];
        for (i, &[left, right, top, bottom]) in tiles.iter().enumerate() {
            for y in top..bottom {
                for x in left..right {
                    position[y * cols + x] = blocks.len() as u32;
                    blocks.push(((y * cols + x) as u32, i as u16))
                }
            }
        }
        Some(Self {
            blocks,
            position,
            tiles,
        })
    }
}
/// Arithmetic decoder state carried from one segment or row to the next.
#[derive(Clone)]
struct Saved {
    contexts: [u8; context::COUNT],
    rice: [u8; 4],
    qp: i32,
}
/// A slice segment to be decoded by a job.
struct Task {
    h: Slice,
    refs: Option<[Vec<Reference>; 2]>,
    /// Index of its slice.
    slice: usize,
    data: Vec<u8>,
    /// The unit as it was stored, for a card.
    raw: Vec<u8>,
    /// Bytes before the data without those that only prevent start codes.
    start: usize,
}
struct Current {
    pic: Canvas,
    s: Arc<Sequence>,
    p: Arc<Parameters>,
    order: Order,
    h: Slice,
    refs: [Vec<Reference>; 2],
    saved: Option<Saved>,
    /// State after the second block of the row above.
    above: Option<Saved>,
    /// Some slice data was missing or damaged.
    broken: bool,
    shown: bool,
    ty: usize,
    tasks: Vec<Task>,
    /// The pictures that are kept, for a card.
    before: Vec<Reference>,
}
struct Buffers {
    predicted: predict::Room,
    block: transform::Block,
    luma: transform::Block,
    copies: Vec<Vec<u16>>,
    trail: filter::Trail,
}
impl Default for Buffers {
    fn default() -> Self {
        Self {
            predicted: Default::default(),
            block: [0; 1024],
            luma: [0; 1024],
            copies: vec![],
            trail: Default::default(),
        }
    }
}
/// Memory for pictures and jobs, shared with the jobs.
#[derive(Default)]
struct Shop {
    samples: [Shelf<u16>; 2],
    motion: Shelf<Motion>,
    slice: Shelf<u16>,
    tools: Tools,
}
/// How packets are decoded.
#[derive(Default)]
enum Mode {
    /// At once, passing over damage.
    #[default]
    Direct,
    /// By a job, as long as nothing is unusual.
    Collect(Option<Box<Current>>),
    /// Something is unusual.
    Refuse,
}
pub(crate) struct Decoder {
    sequences: [Option<(Vec<u8>, Arc<Sequence>)>; 16],
    parameters: [Option<(Vec<u8>, Arc<Parameters>)>; 64],
    current: Option<Current>,
    refs: Vec<Reference>,
    shop: Arc<Shop>,
    mode: Mode,
    /// Count of the previous picture that others may depend on.
    prev: i32,
    /// The next random access point starts a new sequence.
    fresh: bool,
    /// Leading pictures refer to pictures before the starting point.
    skip: bool,
    unescaped: Vec<u8>,
    pub poc: i32,
    /// The last packet had a picture that is not meant to be shown.
    pub hidden: bool,
    /// The last picture lacks slices or references.
    pub damaged: bool,
    /// Decodes in place of the processor.
    pub card: Option<crate::hardware::Session>,
    /// The unit being read, for the card.
    raw: Vec<u8>,
    /// Slice segments decoded at once, and those of them that ended exactly with their
    /// data. Wrong parameters or damage hardly ever do.
    pub slices: [usize; 2],
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            sequences: [const { None }; 16],
            parameters: [const { None }; 64],
            current: None,
            refs: vec![],
            shop: Default::default(),
            mode: Mode::Direct,
            prev: 0,
            fresh: true,
            skip: false,
            unescaped: vec![],
            poc: 0,
            hidden: false,
            damaged: false,
            card: None,
            raw: vec![],
            slices: [0; 2],
        }
    }
}
fn unescape(b: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut start = 0;
    let mut i = 2;
    while i < b.len() {
        // A three after two zeros only separates them from the next byte.
        if b[i] == 3 && b[i - 1] == 0 && b[i - 2] == 0 && i >= start + 2 {
            out.extend_from_slice(&b[start..i]);
            start = i + 1;
            i += 3
        } else {
            i += if b[i] > 3 { 3 } else { 1 };
        }
    }
    out.extend_from_slice(&b[start.min(b.len())..])
}
/// Position of a picture found without decoding it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Position {
    /// First slice segment of a picture.
    pub start: bool,
    /// Decoding can begin here.
    pub key: bool,
    /// Counts restart at this picture.
    pub fresh: bool,
    pub poc: i32,
    pub hidden: bool,
}
impl Decoder {
    /// The state between two packets, to go back to.
    pub fn save(&self) -> Self {
        Self {
            sequences: self.sequences.clone(),
            parameters: self.parameters.clone(),
            refs: self.refs.clone(),
            shop: self.shop.clone(),
            unescaped: vec![],
            current: None,
            mode: Mode::Direct,
            card: self.card.clone(),
            raw: vec![],
            ..*self
        }
    }
    /// Start a job that decodes an access unit. None if the unit needs
    /// `packet`, which the caller must then apply to the state before.
    pub fn start(
        &mut self,
        m: &mut Media,
        b: &[u8],
        size: usize,
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        self.mode = Mode::Collect(None);
        let done = self.packet(m, b, size);
        let mode = std::mem::take(&mut self.mode);
        done?;
        let Mode::Collect(work) = mode else {
            return None;
        };
        let Some(work) = work else {
            return self.hidden.then(|| Ticket::known(Shot::default()));
        };
        let (shop, m) = (self.shop.clone(), m.apart());
        if let Some(card) = &self.card {
            return work.send(card, m, crew, wanted);
        }
        Some(crew.run(move |stop| work.run(m, &shop, stop, wanted)))
    }
    /// Note something that a job cannot deal with.
    fn refuse(&mut self) {
        if !matches!(self.mode, Mode::Direct) {
            self.mode = Mode::Refuse
        }
    }
    /// Forget pictures but keep parameter sets, before a jump.
    pub fn reset(&mut self) {
        self.current = None;
        self.refs.clear();
        self.fresh = true;
        self.skip = false;
        self.prev = 0
    }
    /// Picture size and rate, once a sequence is known.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        let s = &self.sequences.iter().flatten().next()?.1;
        Some(([s.window[2], s.window[3]], s.fps))
    }
    fn sequence(&mut self, body: &[u8]) -> Option<()> {
        let (id, s) = Sequence::parse(&mut Bits::new(body))?;
        if !matches!(&self.sequences[id], Some((old, _)) if old == body) {
            self.sequences[id] = Some((body.to_vec(), Arc::new(s)));
            // Picture parameters are read in the light of their sequence.
            for i in 0..64 {
                if matches!(&self.parameters[i], Some((_, p)) if p.sequence == id)
                    && let Some((old, _)) = self.parameters[i].take()
                {
                    self.parameter(&old);
                }
            }
        }
        Some(())
    }
    fn parameter(&mut self, body: &[u8]) -> Option<()> {
        let (id, p) = Parameters::parse(&mut Bits::new(body), |id| {
            self.sequences[id]
                .as_ref()
                .map_or((1, true), |(_, s)| (s.format, s.extends()))
        })?;
        if !matches!(&self.parameters[id], Some((old, _)) if old == body) {
            self.parameters[id] = Some((body.to_vec(), Arc::new(p)))
        }
        Some(())
    }
    fn active(&self, id: usize) -> Option<(&Sequence, &Parameters)> {
        let p = &self.parameters.get(id)?.as_ref()?.1;
        Some((&self.sequences[p.sequence].as_ref()?.1, p))
    }
    /// Follow parameter sets and picture counts without decoding samples.
    pub fn scan(&mut self, b: &[u8]) -> Option<Position> {
        let ty = base_type(b)?;
        let mut body = vec![];
        match ty {
            33 => {
                unescape(&b[2..], &mut body);
                self.sequence(&body);
            }
            34 => {
                unescape(&b[2..], &mut body);
                self.parameter(&body);
            }
            36 | 37 => self.fresh = true,
            0..=9 | 16..=21 => {
                if b.get(2)? & 128 == 0 {
                    return Some(Position {
                        start: false,
                        key: false,
                        fresh: false,
                        poc: self.poc,
                        hidden: false,
                    });
                }
                unescape(&b[2..b.len().min(64)], &mut body);
                let key = ty >= 16;
                let fresh = key && (self.fresh || ty < 21);
                let prev = if fresh { 0 } else { self.prev };
                let h = Slice::parse(
                    &mut Bits::new(&body),
                    ty,
                    |id| self.active(id),
                    prev,
                    None,
                    true,
                )?;
                if key {
                    self.skip = fresh && ty >= 16 && !matches!(ty, 19 | 20)
                }
                self.fresh = false;
                self.poc = h.poc;
                if b[1] & 7 == 1 && (ty > 9 || ty % 2 == 1) && !(6..=9).contains(&ty) {
                    self.prev = h.poc
                }
                return Some(Position {
                    start: true,
                    key,
                    fresh,
                    poc: h.poc,
                    hidden: !h.shown || self.skip && matches!(ty, 8 | 9),
                });
            }
            _ => (),
        }
        None
    }
    /// Take one NAL unit without its start code. Pictures end with `finish`.
    pub fn nal(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        // Tolerate empty units and skip layers above the base layer.
        if b.len() < 2 || b[0] & 1 != 0 || b[1] & 248 != 0 {
            return Some(());
        }
        if b[0] & 128 != 0 {
            return None;
        }
        let ty = (b[0] >> 1) as usize & 63;
        let mut body = std::mem::take(&mut self.unescaped);
        let mut result = Some(());
        match ty {
            33 | 34 => {
                unescape(&b[2..], &mut body);
                if self.current.is_some() {
                    result = self.finish(m)
                }
                // Unused sets of enhancement layers may be unreadable.
                if ty == 33 {
                    self.sequence(&body);
                } else {
                    self.parameter(&body);
                }
            }
            36 | 37 => {
                result = self.finish(m);
                self.fresh = true
            }
            0..=9 | 16..=21 => {
                unescape(&b[2..], &mut body);
                if self.card.is_some() {
                    self.raw = crate::hardware::trimmed(b)
                }
                result = self.slice(m, ty, b[1] & 7, &body)
            }
            _ => (),
        }
        self.unescaped = body;
        result
    }
    /// Filter, show and store the picture being decoded, if any. In strict
    /// mode a picture with missing blocks is an error.
    pub fn finish(&mut self, m: &mut Media) -> Option<()> {
        let Some(mut c) = self.current.take() else {
            return Some(());
        };
        if c.tasks.is_empty() && !matches!(self.mode, Mode::Direct) {
            self.mode = Mode::Refuse
        }
        match &mut self.mode {
            Mode::Direct => (),
            // One packet has one picture.
            Mode::Collect(work @ None) if !c.broken => {
                let _ = c.pic.image.slices.set(c.pic.slices.clone());
                self.hidden |= !c.shown;
                self.refs.push(Reference {
                    pic: c.pic.image.clone(),
                    long: false,
                });
                *work = Some(Box::new(c));
                return Some(());
            }
            mode => {
                *mode = Mode::Refuse;
                return None;
            }
        }
        let missing = c.pic.slice.all().contains(&Canvas::NONE);
        let broken = c.broken || missing;
        self.damaged |= broken;
        if missing {
            c.conceal(&self.refs)
        }
        let mut buffers = self.shop.tools.take::<Buffers>();
        filter::apply(&c.s, &c.p, &mut c.pic, &mut buffers.copies);
        self.shop.tools.give(buffers);
        let mut result = Some(());
        if broken && !m.recovery {
            result = None
        } else if c.shown {
            if m.capture_info {
                m.info = Some(c.info())
            }
            result = output(&c.s, &c.pic.planes, |p| p.data.all(), m)
        } else {
            self.hidden = true
        }
        self.refs.push(Reference {
            pic: c.pic.image.clone(),
            long: false,
        });
        self.shop.tools.give(Box::new(c.pic.close()));
        result
    }
}
/// Queue the visible part of a picture for display.
fn output<D>(
    s: &Sequence,
    planes: &[Plane<D>],
    samples: impl Fn(&Plane<D>) -> &[u16],
    m: &mut Media,
) -> Option<()> {
    use crate::color::Chroma;
    let depth = s.depth[0].max(s.depth[1]);
    let depth = if s.format == 0 { s.depth[0] } else { depth };
    let [x, y, w, h] = s.window;
    let (dx, dy) = s.sub();
    let mut bytes = Vec::with_capacity(w * h * 3 * if depth > 8 { 2 } else { 1 });
    for (c, plane) in planes.iter().enumerate() {
        let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
        // Planes of unequal depth are shown at the greater one.
        let shift = depth - s.depth[c.min(1)];
        for row in samples(plane)
            .chunks_exact(plane.stride)
            .skip(y / dy)
            .take(h / dy)
        {
            let row = &row[x / dx..(x + w) / dx];
            if depth == 8 {
                bytes.extend(row.iter().map(|&v| v as u8))
            } else {
                bytes.extend(row.iter().flat_map(|&v| (v << shift).to_le_bytes()))
            }
        }
    }
    let mut signal = s.signal.unwrap_or(m.signal);
    let chroma = match s.format {
        0 => Chroma::Mono,
        1 => Chroma::C420,
        2 => Chroma::C422,
        _ if signal.matrix == usize::MAX => Chroma::Rgb,
        _ => Chroma::C444,
    };
    if signal.matrix == usize::MAX {
        signal.matrix = 0
    }
    m.picture_sized(bytes.into(), depth, chroma, signal, (w, h))
}
/// Split a byte stream at its start codes.
pub(crate) fn units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = b;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut i = 0;
        while i + 2 < rest.len() {
            if rest[i + 2] > 1 {
                i += 3
            } else if rest[i] == 0 && rest[i + 1] == 0 && rest[i + 2] == 1 {
                let unit = &rest[..i];
                rest = &rest[i + 3..];
                return Some(unit);
            } else {
                i += 1
            }
        }
        let unit = rest;
        rest = &[];
        Some(unit)
    })
}

// ISO/IEC 14496-15 HEVCDecoderConfigurationRecord and length-prefixed NAL units.
impl Decoder {
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if b.len() < 23 {
            return None;
        }
        let size = (b[21] & 3) as usize + 1;
        let mut bytes = &b[23..];
        for _ in 0..b[22] {
            let count = u16::from_be_bytes(bytes.get(1..3)?.try_into().ok()?);
            bytes = &bytes[3..];
            for _ in 0..count {
                let len = u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?) as usize;
                let unit = bytes.get(2..2 + len)?;
                self.nal(m, unit)?;
                bytes = &bytes[2 + len..];
            }
        }
        Some(size)
    }
    /// Decode one access unit. `size` is the width of length prefixes, or
    /// zero for start codes. At most one picture is added to the frames.
    pub fn packet(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        self.hidden = false;
        let mut result = Some(());
        if size == 0 {
            for unit in units(b) {
                result = result.and(self.nal(m, unit))
            }
        } else {
            while b.len() > size {
                let len = b[..size].iter().fold(0usize, |a, &v| 256 * a + v as usize);
                let Some(unit) = b.get(size..size + len) else {
                    self.refuse();
                    // Decode what there is of a truncated unit.
                    if m.recovery {
                        self.nal(m, &b[size..]);
                    }
                    self.damaged = true;
                    result = result.filter(|_| m.recovery);
                    break;
                };
                result = result.and(self.nal(m, unit));
                b = &b[size + len..];
            }
        }
        result = self.finish(m).and(result);
        if m.recovery && m.frames.len() > before {
            result = Some(())
        }
        // Two fields or a repeated picture in one packet: keep the first.
        m.frames.truncate(before + 1);
        result.filter(|_| {
            let collected = matches!(self.mode, Mode::Collect(Some(_)));
            m.frames.len() == before + 1 || self.hidden || collected
        })
    }
}
#[test]
fn byte_streams() {
    let mut out = vec![];
    unescape(&[0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 3], &mut out);
    assert_eq!(out, [0, 0, 1, 0, 0, 0, 0, 3]);
    unescape(&[0, 0, 0, 3, 5, 3], &mut out);
    assert_eq!(out, [0, 0, 0, 5, 3]);
    let parts: Vec<_> = units(&[0, 0, 1, 7, 8, 0, 0, 1, 9]).collect();
    assert_eq!(parts, [&[][..], &[7, 8], &[9]]);
}

fn base_type(b: &[u8]) -> Option<usize> {
    if b.len() < 2 || b[0] & 129 != 0 || b[1] & 248 != 0 {
        return None;
    }
    Some((b[0] >> 1) as usize & 63)
}
#[test]
fn scanning_requires_a_base_layer_header() {
    assert_eq!(base_type(&[66]), None);
    assert_eq!(base_type(&[66, 1]), Some(33));
    for header in [[194, 1], [67, 1], [66, 9]] {
        assert_eq!(base_type(&header), None);
    }
}
