// H.265 / HEVC base layer: Main, Main 10, Main 12 and the range extensions.
// The base layer of multilayer streams plays; other layers are skipped.
mod cabac;
mod context;
mod filter;
mod intra;
mod motion;
mod params;
mod predict;
pub(crate) mod probe;
mod residual;
mod transform;
mod unit;
use super::{Media, bits::Bits};
use cabac::Cabac;
use motion::{Motion, Vector};
use params::*;
use std::sync::Arc;
use unit::Worker;
#[derive(Clone)]
struct Plane {
    data: Vec<u16>,
    stride: usize,
    w: usize,
    h: usize,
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
/// A picture with the side information that filters and later pictures use.
/// Cells are 4x4 luma samples.
#[derive(Clone)]
struct Canvas {
    planes: Vec<Plane>,
    poc: i32,
    cols: usize,
    ctbs: usize,
    ctb: usize,
    info: Vec<u8>,
    depth: Vec<u8>,
    modes: Vec<u8>,
    qp: Vec<i8>,
    motion: Vec<Motion>,
    slice: Vec<u16>,
    tile: Vec<u16>,
    sao: Vec<[Sao; 3]>,
    slices: Vec<SliceInfo>,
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
    fn new(s: &Sequence, old: Option<Self>) -> Self {
        let cols = s.w.div_ceil(4);
        let cells = cols * s.h.div_ceil(4);
        let ctbs = s.w.div_ceil(1 << s.ctb);
        let blocks = ctbs * s.h.div_ceil(1 << s.ctb);
        let (dx, dy) = s.sub();
        let count = if s.format == 0 { 1 } else { 3 };
        // Every cell is written before it is read, except the block tables.
        let mut c = match old {
            Some(c)
                if c.planes.len() == count
                    && c.info.len() == cells
                    && c.slice.len() == blocks
                    && c.planes[0].stride == s.w
                    && c.planes[count - 1].stride == if count == 1 { s.w } else { s.w / dx }
                    && c.planes[count - 1].h == if count == 1 { s.h } else { s.h / dy } =>
            {
                c
            }
            _ => Self {
                planes: (0..count)
                    .map(|i| {
                        let (w, h) = if i == 0 {
                            (s.w, s.h)
                        } else {
                            (s.w / dx, s.h / dy)
                        };
                        Plane {
                            data: vec![0; w * h],
                            stride: w,
                            w,
                            h,
                        }
                    })
                    .collect(),
                poc: 0,
                cols,
                ctbs,
                ctb: s.ctb,
                info: vec![0; cells],
                depth: vec![0; cells],
                modes: vec![1; cells],
                qp: vec![0; cells],
                motion: vec![Motion::INTRA; cells],
                slice: vec![],
                tile: vec![0; blocks],
                sao: vec![],
                slices: vec![],
            },
        };
        c.ctb = s.ctb;
        c.slice.clear();
        c.slice.resize(blocks, Self::NONE);
        c.sao.clear();
        c.sao.resize(blocks, Default::default());
        c.slices.clear();
        c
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
    fn slice_at(&self, x: usize, y: usize) -> Option<&SliceInfo> {
        self.slices
            .get(self.slice[(y >> self.ctb) * self.ctbs + (x >> self.ctb)] as usize)
    }
}
#[derive(Clone)]
struct Reference {
    pic: Arc<Canvas>,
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
}
struct Buffers {
    predicted: [predict::Samples; 2],
    block: transform::Block,
    luma: transform::Block,
    copies: Vec<Vec<u16>>,
}
pub(crate) struct Decoder {
    sequences: [Option<(Vec<u8>, Arc<Sequence>)>; 16],
    parameters: [Option<(Vec<u8>, Arc<Parameters>)>; 64],
    current: Option<Current>,
    refs: Vec<Reference>,
    spare: Vec<Canvas>,
    buffers: Option<Box<Buffers>>,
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
    /// Slice segments decoded, and those of them that ended exactly with
    /// their data. Wrong parameters or damage hardly ever do.
    pub slices: [usize; 2],
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            sequences: [const { None }; 16],
            parameters: [const { None }; 64],
            current: None,
            refs: vec![],
            spare: vec![],
            buffers: None,
            prev: 0,
            fresh: true,
            skip: false,
            unescaped: vec![],
            poc: 0,
            hidden: false,
            damaged: false,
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
        if b.len() < 2 || b[0] & 129 != 0 || b[1] & 248 != 0 {
            return None;
        }
        let ty = (b[0] >> 1) as usize & 63;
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
                result = self.slice(m, ty, b[1] & 7, &body)
            }
            _ => (),
        }
        self.unescaped = body;
        result
    }
    fn slice(&mut self, m: &mut Media, ty: usize, layer: u8, body: &[u8]) -> Option<()> {
        let leading = body.first()? & 128 != 0;
        if leading {
            self.finish(m)?;
        } else if self.current.is_none() && (self.hidden || !m.recovery) {
            // The rest of a skipped picture.
            return self.hidden.then_some(());
        }
        let key = ty >= 16;
        let fresh = key && (self.fresh || ty < 21);
        let prev = if self.current.is_some() || !fresh {
            self.prev
        } else {
            0
        };
        let mut bits = Bits::new(body);
        let h = Slice::parse(
            &mut bits,
            ty,
            |id| self.active(id),
            prev,
            self.current.as_ref().map(|c| &c.h),
            false,
        );
        let Some(h) = h else {
            if let Some(c) = &mut self.current {
                c.broken = true
            }
            return None;
        };
        if self.current.is_none() {
            let id = {
                let mut r = Bits::new(body);
                r.skip(1 + key as usize)?;
                r.ue()?
            };
            let p = self.parameters[id].as_ref()?.1.clone();
            let s = self.sequences[p.sequence].as_ref()?.1.clone();
            self.poc = h.poc;
            self.damaged = false;
            if key {
                self.skip = fresh && !matches!(ty, 19 | 20)
            }
            self.hidden = self.skip && matches!(ty, 8 | 9);
            if self.hidden {
                return Some(());
            }
            if fresh {
                self.fresh = false;
                self.recycle(|_| false)
            } else if self.fresh {
                // Playback begins between random access points.
                self.fresh = false;
                self.damaged = true
            }
            if layer == 1 && !(6..=9).contains(&ty) && (key || ty % 2 == 1) {
                self.prev = h.poc
            }
            self.begin(m, ty, s, p, h.clone())?
        }
        let c = self.current.as_mut()?;
        if h.poc != c.h.poc && !h.dependent {
            c.broken = true;
            return None;
        }
        if !h.dependent {
            c.refs = [vec![], vec![]];
            if h.kind < 2 && !select(&self.refs, &h, &mut c.refs) {
                c.broken = true;
                return None;
            }
            let mut info = SliceInfo {
                first: h.first,
                disabled: h.disabled,
                across: h.across,
                beta: h.beta,
                tc: h.tc,
                kind: h.kind,
                refs: [[(0, false); 16]; 2],
            };
            for (list, table) in c.refs.iter().zip(&mut info.refs) {
                for (r, t) in list.iter().zip(table) {
                    *t = (r.pic.poc, r.long)
                }
            }
            if c.pic.slices.len() >= Canvas::NONE as usize {
                return None;
            }
            c.pic.slices.push(info)
        } else if c.pic.slices.is_empty() {
            c.broken = true;
            return None;
        }
        c.h = h;
        let buffers = self.buffers.get_or_insert_with(|| {
            Box::new(Buffers {
                predicted: [[0; predict::ROW * predict::ROW]; 2],
                block: [0; 1024],
                luma: [0; 1024],
                copies: vec![],
            })
        });
        let data = body.get(bits.pos / 8..)?;
        let result = c.decode(data, buffers);
        self.slices[0] += 1;
        let end = data.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        self.slices[1] += result.is_some_and(|n| n == end) as usize;
        let result = result.map(drop);
        if result.is_none() {
            buffers.block.fill(0);
            c.broken = true
        }
        result
    }
    fn begin(
        &mut self,
        m: &mut Media,
        ty: usize,
        s: Arc<Sequence>,
        p: Arc<Parameters>,
        h: Slice,
    ) -> Option<()> {
        let [_, _, w, height] = s.window;
        if m.w == 0 {
            m.dimensions(
                w,
                height,
                if m.fps == 1. {
                    s.fps.unwrap_or(25.)
                } else {
                    m.fps
                },
            )?;
        }
        if (self.refs.len() + 2) * s.w * s.h * 12 > 2 * crate::LIMIT {
            return None;
        }
        // Keep what the reference picture set names and stand in for the rest.
        let size = (s.w, s.h, if s.format == 0 { 1 } else { 3 });
        let fits = |c: &Canvas| (c.planes[0].w, c.planes[0].h, c.planes.len()) == size;
        let matches = |r: &Reference, n: &Named| {
            fits(&r.pic) && n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc
        };
        self.recycle(|r| h.named.iter().any(|n| matches(r, n)));
        for n in &h.named {
            if let Some(r) = self.refs.iter_mut().find(|r| matches(r, n)) {
                r.long = n.long;
                continue;
            }
            if !n.used {
                continue;
            }
            self.damaged = true;
            let mut pic = Canvas::new(&s, None);
            // The nearest known picture hides a gap better than plain grey.
            let near = self
                .refs
                .iter()
                .filter(|r| fits(&r.pic))
                .min_by_key(|r| r.pic.poc.abs_diff(n.poc));
            for (i, plane) in pic.planes.iter_mut().enumerate() {
                match near {
                    Some(r) if m.recovery => plane.data.copy_from_slice(&r.pic.planes[i].data),
                    _ => plane.data.fill(1 << (s.depth[i.min(1)] - 1)),
                }
            }
            pic.poc = n.poc;
            self.refs.push(Reference {
                pic: Arc::new(pic),
                long: n.long,
            })
        }
        let mut pic = Canvas::new(&s, self.spare.pop());
        pic.poc = h.poc;
        let order = Order::new(&s, &p)?;
        self.current = Some(Current {
            pic,
            order,
            shown: h.shown,
            h,
            s,
            p,
            refs: [vec![], vec![]],
            saved: None,
            above: None,
            broken: false,
            ty,
        });
        Some(())
    }
    fn recycle(&mut self, keep: impl Fn(&Reference) -> bool) {
        for r in std::mem::take(&mut self.refs) {
            if keep(&r) {
                self.refs.push(r)
            } else if let Ok(c) = Arc::try_unwrap(r.pic)
                && self.spare.len() < 4
            {
                self.spare.push(c)
            }
        }
    }
    /// Filter, show and store the picture being decoded, if any. In strict
    /// mode a picture with missing blocks is an error.
    pub fn finish(&mut self, m: &mut Media) -> Option<()> {
        let Some(mut c) = self.current.take() else {
            return Some(());
        };
        let missing = c.pic.slice.contains(&Canvas::NONE);
        let broken = c.broken || missing;
        self.damaged |= broken;
        if missing {
            c.conceal(&self.refs)
        }
        let copies = &mut self.buffers.as_mut()?.copies;
        filter::apply(&c.s, &c.p, &mut c.pic, copies);
        let mut result = Some(());
        if broken && !m.recovery {
            result = None
        } else if c.shown {
            if m.capture_info {
                m.info = Some(c.info())
            }
            result = c.output(m)
        } else {
            self.hidden = true
        }
        self.refs.push(Reference {
            pic: Arc::new(c.pic),
            long: false,
        });
        result
    }
}
/// Build the reference lists of a slice, H.265 8.3.4.
fn select(refs: &[Reference], h: &Slice, out: &mut [Vec<Reference>; 2]) -> bool {
    let find = |n: &Named| {
        refs.iter()
            .find(|r| n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc)
            .cloned()
    };
    let part = |f: &dyn Fn(&Named) -> bool| {
        h.named
            .iter()
            .filter(|n| n.used && f(n))
            .filter_map(find)
            .collect::<Vec<_>>()
    };
    let before = part(&|n| !n.long && n.poc < h.poc);
    let after = part(&|n| !n.long && n.poc > h.poc);
    let long = part(&|n| n.long);
    for i in 0..2 - h.kind {
        let (a, b) = if i == 0 {
            (&before, &after)
        } else {
            (&after, &before)
        };
        let all: Vec<_> = a.iter().chain(b).chain(&long).collect();
        if all.is_empty() {
            return false;
        }
        for k in 0..h.count[i] {
            let at = match &h.order[i] {
                Some(order) => order[k],
                None => k % all.len(),
            };
            let Some(&r) = all.get(at) else {
                return false;
            };
            out[i].push(r.clone())
        }
    }
    true
}
impl Current {
    /// Decode a slice segment. Returns the number of bytes used.
    fn decode(&mut self, data: &[u8], buffers: &mut Buffers) -> Option<usize> {
        let (s, p, h) = (&*self.s, &*self.p, &self.h);
        let slice = self.pic.slices.len() - 1;
        let table = self.pic.slices[slice].refs;
        let l = s.ctb;
        let cols = self.pic.ctbs;
        let start = self.order.position[h.segment] as usize;
        let clean = context::initial(h.init, h.qp);
        let mut w = Worker {
            r: Cabac::new(data, clean, [0; 4]),
            s,
            p,
            h,
            refs: &self.refs,
            table,
            forward: self.refs.iter().flatten().all(|r| r.pic.poc <= h.poc),
            pic: &mut self.pic,
            slice: slice as u16,
            tile: 0,
            qp: h.qp,
            predicted: &mut buffers.predicted,
            block: &mut buffers.block,
            luma: &mut buffers.luma,
            state: Default::default(),
        };
        if h.dependent {
            let last = self.saved.as_ref()?;
            w.r.contexts = last.contexts;
            w.r.rice = last.rice;
            w.qp = last.qp
        }
        // The row above may belong to an earlier segment of this slice.
        let mut above = self.above.take();
        for at in start..self.order.blocks.len() {
            let (address, tile) = self.order.blocks[at];
            let address = address as usize;
            let (col, row) = (address % cols, address / cols);
            let [left, right, _, _] = self.order.tiles[tile as usize];
            w.tile = tile;
            let enters = at == 0 || self.order.blocks[at - 1].1 != tile;
            let wraps = p.sync && col == left;
            if enters || wraps {
                if at != start {
                    w.r.restart(w.r.position())
                }
                w.qp = h.qp;
                w.r.contexts = clean;
                w.r.rice = [0; 4];
                if !enters
                    && row > 0
                    && col + 1 < right
                    && w.reaches(address - cols + 1)
                    && let Some(v) = &above
                {
                    w.r.contexts = v.contexts;
                    w.r.rice = v.rice
                }
            }
            w.pic.slice[address] = w.slice;
            w.pic.tile[address] = tile;
            w.offsets(col, row);
            w.tree(col << l, row << l, l)?;
            if p.sync && col == left + 1 {
                above = Some(Saved {
                    contexts: w.r.contexts,
                    rice: w.r.rice,
                    qp: 0,
                })
            }
            let done = w.r.terminate();
            if w.r.exhausted() {
                w.pic.slice[address] = Canvas::NONE;
                return None;
            }
            if done {
                let used = w.r.position();
                self.saved = Some(Saved {
                    contexts: w.r.contexts,
                    rice: w.r.rice,
                    qp: w.qp,
                });
                self.above = above;
                return Some(used);
            }
            let &(next, other) = self.order.blocks.get(at + 1)?;
            let edge = other != tile
                || p.sync && next as usize % cols == self.order.tiles[other as usize][0];
            if edge && !w.r.terminate() {
                return None;
            }
        }
        None
    }
    /// Fill blocks no slice covered from the nearest reference picture.
    fn conceal(&mut self, refs: &[Reference]) {
        let pic = &mut self.pic;
        let poc = pic.poc;
        let near = refs
            .iter()
            .filter(|r| {
                r.pic.planes.len() == pic.planes.len()
                    && r.pic.planes[0].data.len() == pic.planes[0].data.len()
            })
            .min_by_key(|r| r.pic.poc.abs_diff(poc));
        pic.slices.push(SliceInfo {
            first: usize::MAX,
            disabled: true,
            across: false,
            beta: 0,
            tc: 0,
            kind: 2,
            refs: [[(0, false); 16]; 2],
        });
        let index = pic.slices.len() - 1;
        let n = 1 << self.s.ctb;
        for k in 0..pic.slice.len() {
            if pic.slice[k] != Canvas::NONE {
                continue;
            }
            pic.slice[k] = index as u16;
            let (x, y) = (k % pic.ctbs * n, k / pic.ctbs * n);
            for j in y / 4..((y + n) / 4).min(pic.info.len() / pic.cols) {
                let range = j * pic.cols + x / 4..j * pic.cols + ((x + n) / 4).min(pic.cols);
                pic.info[range.clone()].fill(Canvas::INTRA);
                pic.qp[range.clone()].fill(0);
                pic.motion[range].fill(Motion::INTRA)
            }
            let (dx, dy) = self.s.sub();
            for (c, plane) in pic.planes.iter_mut().enumerate() {
                let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
                let (x0, x1) = (x / dx, ((x + n) / dx).min(plane.w));
                for j in y / dy..((y + n) / dy).min(plane.h) {
                    let range = j * plane.stride + x0..j * plane.stride + x1;
                    match near {
                        Some(r) => {
                            plane.data[range.clone()].copy_from_slice(&r.pic.planes[c].data[range])
                        }
                        None => plane.data[range].fill(1 << (self.s.depth[c.min(1)] - 1)),
                    }
                }
            }
        }
    }
    fn output(&self, m: &mut Media) -> Option<()> {
        use crate::color::Chroma;
        let s = &self.s;
        let depth = s.depth[0].max(s.depth[1]);
        let depth = if s.format == 0 { s.depth[0] } else { depth };
        let [x, y, w, h] = s.window;
        let (dx, dy) = s.sub();
        let mut bytes = Vec::with_capacity(w * h * 3 * if depth > 8 { 2 } else { 1 });
        for (c, plane) in self.pic.planes.iter().enumerate() {
            let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
            // Planes of unequal depth are shown at the greater one.
            let shift = depth - s.depth[c.min(1)];
            for row in plane
                .data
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
        m.picture_sized(&bytes, depth, chroma, signal, (w, h))
    }
    /// Describe the picture for the frame inspector, by 16x16 blocks.
    fn info(&self) -> Arc<crate::FrameInfo> {
        let pic = &self.pic;
        let cols = self.s.w.div_ceil(16);
        let rows = self.s.h.div_ceil(16);
        let blocks = (0..cols * rows)
            .map(|i| {
                let (x, y) = (i % cols * 16, i / cols * 16);
                let at = pic.cell((x + 8).min(self.s.w - 1), (y + 8).min(self.s.h - 1));
                let m = pic.motion[at];
                crate::BlockInfo {
                    qp: pic.qp[at] as i16,
                    motion: std::array::from_fn(|k| {
                        (m.refs[k] >= 0).then(|| [m.v[k].x as i32, m.v[k].y as i32])
                    }),
                    large: pic.depth[at] == 0,
                }
            })
            .collect();
        let kind = pic.slices.iter().map(|s| s.kind).min().unwrap_or(2);
        Arc::new(crate::FrameInfo {
            kind: match kind {
                0 => "B",
                1 => "P",
                _ if matches!(self.ty, 19 | 20) => "IDR",
                _ => "I",
            },
            bytes: 0,
            depth: self.s.depth[0],
            cols,
            crop: [self.s.window[0], self.s.window[1]],
            blocks,
        })
    }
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
        result.filter(|_| m.frames.len() == before + 1 || self.hidden)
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
