//! VP8 decoder written from RFC 6386. The first partition of a frame carries
//! modes and probability updates. The others have the coefficients, taking
//! turns by macroblock row.
mod filter;
mod motion;
mod predict;
mod residual;
mod tables;
use crate::Media;
use crate::codec::Shot;
use crate::color::Chroma;
use crate::planar::{self, Plane};
use crate::pool::{Crew, Finish, Progress, Rows, Shelf, Ticket, Tools, Writer};
use crate::range::Reader;
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use tables::*;

// Modes of macroblocks. 5 to 8 predict the whole from another frame.
const DC_PRED: u8 = 0;
const TM_PRED: u8 = 1;
const V_PRED: u8 = 2;
const H_PRED: u8 = 3;
const B_PRED: u8 = 4;
const SPLIT: u8 = 9;

#[derive(Clone, Default)]
struct Mb {
    mv: [motion::Mv; 16],
    /// 0 for the frame itself.
    reference: u8,
    mode: u8,
    skip: bool,
    level: u8,
    /// Whether to filter edges inside the macroblock.
    inner: bool,
    segment: u8,
    /// Modes of 4x4 blocks and of chroma samples.
    small: [u8; 16],
    uv: u8,
}
impl Mb {
    /// Whether 4x4 blocks are predicted on their own.
    fn small(&self) -> bool {
        matches!(self.mode, B_PRED | SPLIT)
    }
}
/// Parameters of the loop filter.
struct Loop {
    on: bool,
    simple: bool,
    sharp: i16,
    key: bool,
}
struct Frame {
    planes: [Plane<Arc<Rows<u16>>>; 3],
    /// Finished lines of luma samples, also in the other planes.
    lines: Arc<Progress>,
}
/// The lines of a frame that are still being changed.
type Canvas<'a> = [Plane<&'a mut [u16]>; 3];
/// Buffers of all frames and working memory of all jobs.
#[derive(Default)]
struct Shop {
    samples: [Shelf<u16>; 2],
    tools: Tools,
}
#[derive(Default)]
struct Scratch {
    coeffs: residual::Coeffs,
    buffers: crate::mc::Buffers,
}
/// Macroblocks of a frame.
#[derive(Default)]
struct Modes(Vec<Mb>);
/// All that a job needs to decode a frame whose modes are known.
struct Task {
    version: u32,
    /// Macroblocks across and down.
    size: [usize; 2],
    /// Rows with modes, which end at damage.
    rows: usize,
    damaged: bool,
    blocks: Box<Modes>,
    refs: [Option<Arc<Frame>>; 3],
    planes: [Plane<Writer<u16>>; 3],
    parts: Vec<Range<usize>>,
    probs: [u8; 1056],
    steps: [residual::Steps; 4],
    filter: Loop,
    /// This must come last, so that it ends when all is written.
    lines: Finish,
}
/// What a frame changes in the decoder once it is complete.
struct Outcome {
    frame: Arc<Frame>,
    /// Probabilities to go back to.
    saved: Option<(motion::Context, [u8; 1056])>,
    /// Segments before the frame, if it has new ones.
    map: Vec<u8>,
    /// References that get this frame, or a copy of others before.
    refresh: [bool; 3],
    copy: [usize; 3],
    shown: bool,
}

#[derive(Clone)]
pub(crate) struct Decoder {
    context: motion::Context,
    refs: [Option<Arc<Frame>>; 3],
    size: [usize; 2],
    probs: [u8; 1056],
    /// Quantizers and filter levels of segments.
    seg: [[i32; 4]; 2],
    absolute: bool,
    /// Changes of the filter level by reference and mode.
    adjust: [i32; 8],
    map: Vec<u8>,
    shop: Arc<Shop>,
    /// Set when the last packet was decoded but shows no picture.
    pub hidden: bool,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            context: Default::default(),
            refs: Default::default(),
            size: [0; 2],
            probs: COEFF,
            seg: [[0; 4]; 2],
            absolute: false,
            adjust: [0; 8],
            map: vec![],
            shop: Default::default(),
            hidden: false,
        }
    }
}
/// Whether a packet is a key frame.
#[allow(dead_code)]
pub(crate) fn key(data: &[u8]) -> Option<bool> {
    let key = data.first()? & 1 == 0;
    if key && data.get(3..6)? != [157, 1, 42] {
        return None;
    }
    Some(key)
}
fn output(m: &mut Media, f: &Frame) -> Option<()> {
    f.lines.wait(usize::MAX);
    let planes = f.planes.each_ref().map(Plane::view);
    planar::show(m, &planes, 8, Chroma::C420, m.signal)
}
impl Decoder {
    /// Forget all references. Decoding continues at the next key frame.
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
        self.hidden = false;
    }
    /// Decode a packet and queue its picture if it is shown.
    pub(crate) fn frame(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        self.hidden = false;
        if b.is_empty() {
            // Encoders drop frames this way. The last one stays.
            return output(m, self.refs[0].as_ref()?);
        }
        let (task, mut outcome) = self.prepare(m, b)?;
        let cols = task.size[0];
        if let Err(row) = task.run(b, &self.shop, None) {
            // Segments behind the damage stay as they were.
            let known = (row + 1) * cols;
            if let Some(rest) = outcome.map.get(known..) {
                self.map[known..].copy_from_slice(rest)
            }
            return None;
        }
        let frame = outcome.frame.clone();
        self.accept(&mut outcome);
        if self.hidden {
            return Some(());
        }
        output(m, &frame)
    }
    /// The state between two packets, to go back to.
    pub(crate) fn save(&self) -> Self {
        self.clone()
    }
    /// Start a job that decodes a packet. None if the packet needs `frame`,
    /// which the caller must then apply to the state before.
    pub(crate) fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        self.hidden = false;
        if data.is_empty() {
            return None;
        }
        let (task, mut outcome) = self.prepare(m, data)?;
        if task.damaged {
            return None;
        }
        let frame = outcome.frame.clone();
        self.accept(&mut outcome);
        let (mut m, shop, shown) = (m.apart(), self.shop.clone(), !self.hidden);
        let data = data.to_vec();
        Some(crew.run(move |stop| {
            task.run(&data, &shop, Some(stop)).ok()?;
            let mut shot = Shot::default();
            if shown {
                shot.show(wanted, move || output(&mut m, &frame).map(|_| m))?
            }
            Some(shot)
        }))
    }
    /// Update the references and the probabilities after a frame.
    fn accept(&mut self, o: &mut Outcome) {
        if let Some((context, probs)) = o.saved.take() {
            (self.context, self.probs) = (context, probs);
        }
        for k in [2, 1] {
            match o.copy[k] {
                1 => self.refs[k] = self.refs[0].clone(),
                2 => self.refs[k] = self.refs[3 - k].clone(),
                _ => (),
            }
        }
        for (slot, update) in self.refs.iter_mut().zip(o.refresh) {
            if update {
                *slot = Some(o.frame.clone())
            }
        }
        self.hidden = !o.shown
    }
    /// Read everything about a frame but its coefficients.
    fn prepare(&mut self, m: &mut Media, b: &[u8]) -> Option<(Task, Outcome)> {
        let first = b.first_chunk::<3>()?;
        let tag = u32::from_le_bytes([first[0], first[1], first[2], 0]);
        let key = tag & 1 == 0;
        let version = tag >> 1 & 7;
        if version > 3 {
            return None;
        }
        if key {
            if b.get(3..6)? != [157, 1, 42] {
                return None;
            }
            // The upper bits ask for scaling, which players ignore.
            let read = |at: usize| Some(u16::from_le_bytes([*b.get(at)?, *b.get(at + 1)?]) & 16383);
            let size = [read(6)? as usize, read(8)? as usize];
            if size.contains(&0) || size.iter().any(|&v| v > 8192) {
                return None;
            }
            if size != self.size {
                self.map.clear();
            }
            self.refs = Default::default();
            self.size = size;
            self.context = Default::default();
            self.probs = COEFF;
            self.seg = Default::default();
            self.absolute = false;
            self.adjust = [0; 8];
            if m.w == 0 {
                m.dimensions(size[0], size[1], m.fps)?;
            }
        } else if self.refs.iter().any(Option::is_none) {
            return None;
        }
        let [cols, rows] = self.size.map(|v| v.div_ceil(16));
        let size = (tag >> 5) as usize;
        let start = if key { 10 } else { 3 };
        let data = b.get(start..)?;
        let mut r = Reader::new(data.get(..size)?);
        if key {
            r.take(2);
        }
        let segmented = r.flag();
        let mut update = false;
        let mut segprob = [255; 3];
        self.map.resize(cols * rows, 0);
        if segmented {
            update = r.flag();
            if r.flag() {
                self.absolute = r.flag();
                for (i, values) in self.seg.iter_mut().enumerate() {
                    for v in values {
                        *v = if r.flag() { r.signed(7 - i) } else { 0 };
                    }
                }
            }
            if update {
                for p in &mut segprob {
                    if r.flag() {
                        *p = r.take(8) as u8;
                    }
                }
            }
        }
        let filter = Loop {
            on: false,
            simple: r.flag(),
            key,
            sharp: 0,
        };
        let level = r.take(6) as i32;
        let filter = Loop {
            on: level != 0,
            sharp: r.take(3) as i16,
            ..filter
        };
        let adjust = r.flag();
        if adjust && r.flag() {
            for v in &mut self.adjust {
                if r.flag() {
                    *v = r.signed(6);
                }
            }
        }
        let count = 1 << r.take(2);
        let mut at = size + 3 * (count - 1);
        let mut left = data.len().checked_sub(at)?;
        let mut parts = Vec::with_capacity(count);
        for i in 0..count {
            let mut n = left;
            if i + 1 < count {
                let b = &data[size + 3 * i..][..3];
                n = u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize;
            }
            left = left.checked_sub(n)?;
            parts.push(start + at..start + at + n);
            at += n;
        }
        let quant = r.take(7) as i32;
        let mut delta = [0; 5];
        for v in &mut delta {
            if r.flag() {
                *v = r.signed(4);
            }
        }
        let mut refresh = [true; 3];
        let mut copy = [0; 3];
        if !key {
            refresh[1] = r.flag();
            refresh[2] = r.flag();
            for k in 1..3 {
                if !refresh[k] {
                    copy[k] = r.take(2);
                }
            }
            self.context.bias[2] = r.flag();
            self.context.bias[3] = r.flag();
        }
        let keep = r.flag();
        if !key {
            refresh[0] = r.flag();
        }
        let saved = (!keep).then(|| (self.context.clone(), self.probs));
        for (p, u) in self.probs.iter_mut().zip(UPDATE) {
            if r.bit(u) {
                *p = r.take(8) as u8;
            }
        }
        let skip = r.flag().then(|| r.take(8) as u8);
        if !key {
            self.context.header(&mut r);
        }
        if !r.intact() {
            return None;
        }
        // Quantizers and filter levels of each segment.
        let param = |base: i32, j: usize, i: usize| match (segmented, self.absolute) {
            (false, _) => base,
            (_, true) => self.seg[j][i],
            _ => self.seg[j][i] + base,
        };
        let steps: [_; 4] =
            std::array::from_fn(|i| residual::Steps::new(param(quant, 0, i).clamp(0, 127), delta));
        let levels: [_; 4] = std::array::from_fn(|i| param(level, 1, i).clamp(0, 63));
        let map = if update { self.map.clone() } else { vec![] };
        let mut above = vec![0; cols * 4];
        let mut modes: Box<Modes> = self.shop.tools.take();
        let blocks = &mut modes.0;
        blocks.clear();
        blocks.resize(cols * rows, Mb::default());
        let mut complete = 0;
        while complete < rows && r.intact() {
            let y = complete;
            let mut left = [0; 4];
            for x in 0..cols {
                let index = y * cols + x;
                let (before, rest) = blocks.split_at_mut(index);
                let mb = &mut rest[0];
                if update {
                    self.map[index] = r.tree(&[2, 4, 0, -1, -2, -3], &segprob) as u8;
                }
                mb.segment = self.map[index] & 3;
                if let Some(p) = skip {
                    mb.skip = r.bit(p);
                }
                if !key && r.bit(self.context.choice[0]) {
                    self.context.modes(&mut r, mb, before, cols, rows);
                } else {
                    self.context
                        .intra(&mut r, mb, key, &mut above[x * 4..][..4], &mut left);
                }
                let mut level = levels[mb.segment as usize];
                if adjust {
                    level += self.adjust[mb.reference as usize]
                        + match mb.mode {
                            B_PRED => self.adjust[4],
                            5 => self.adjust[5],
                            6..=8 => self.adjust[6],
                            SPLIT => self.adjust[7],
                            _ => 0,
                        };
                }
                mb.level = level.clamp(0, 63) as u8;
            }
            complete += 1
        }
        let planes: [_; 3] = std::array::from_fn(|i| {
            let [w, h] = self.size.map(|v| if i == 0 { v } else { v.div_ceil(2) });
            Plane::new(w, h, &self.shop.samples[usize::from(i > 0)])
        });
        let lines = Finish(Default::default());
        let frame = Arc::new(Frame {
            planes: planes.each_ref().map(Plane::share),
            lines: lines.0.clone(),
        });
        let task = Task {
            version,
            size: [cols, rows],
            rows: complete,
            damaged: !r.intact(),
            blocks: modes,
            refs: self.refs.clone(),
            planes,
            parts,
            probs: self.probs,
            steps,
            filter,
            lines,
        };
        let outcome = Outcome {
            frame,
            saved,
            map,
            refresh,
            copy,
            shown: tag & 16 != 0,
        };
        Some((task, outcome))
    }
}
impl Task {
    /// Decode the frame. An error is the row of macroblocks with damage.
    fn run(mut self, data: &[u8], shop: &Shop, stop: Option<&AtomicBool>) -> Result<(), usize> {
        let mut parts: Vec<_> = self
            .parts
            .iter()
            .map(|p| Reader::new(&data[p.clone()]))
            .collect();
        let count = parts.len();
        let mut top = vec![residual::Edge::default(); self.size[0]];
        let mut tool: Box<Scratch> = shop.tools.take();
        for y in 0..self.rows {
            let part = &mut parts[y % count];
            self.row(y, part, &mut top, &mut tool);
            if !part.intact() || stop.is_some_and(|s| s.load(Relaxed)) {
                return Err(y);
            }
            // Prediction in the next row needs samples of this one as they
            // were before the filter.
            if y > 0 {
                self.smooth(y - 1);
                for (i, p) in self.planes.iter_mut().enumerate() {
                    p.open((y - 1) * if i == 0 { 16 } else { 8 })
                }
                self.lines.0.set((y - 1) * 16)
            }
        }
        if self.damaged {
            return Err(self.rows.saturating_sub(1));
        }
        self.smooth(self.rows - 1);
        shop.tools.give(tool);
        shop.tools.give(self.blocks);
        Ok(())
    }
    /// The unfinished lines and the row of macroblocks where they start.
    fn canvas<'a>(planes: &'a mut [Plane<Writer<u16>>; 3], y: usize) -> (Canvas<'a>, usize) {
        (planes.each_mut().map(Plane::rest), y.saturating_sub(2))
    }
    fn smooth(&mut self, y: usize) {
        if !self.filter.on {
            return;
        }
        let (mut pic, first) = Self::canvas(&mut self.planes, y + 1);
        let cols = self.size[0];
        for (x, mb) in self.blocks.0[y * cols..][..cols].iter().enumerate() {
            filter::apply(&mut pic, x, y - first, mb, &self.filter)
        }
    }
    fn row(&mut self, y: usize, part: &mut Reader, top: &mut [residual::Edge], t: &mut Scratch) {
        let [cols, rows] = self.size;
        let area = [cols * 16, rows * 16];
        let (mut pic, first) = Self::canvas(&mut self.planes, y);
        let line = y - first;
        let mut edge = residual::Edge::default();
        for (x, mb) in self.blocks.0[y * cols..][..cols].iter_mut().enumerate() {
            let steps = &self.steps[mb.segment as usize];
            let any = t
                .coeffs
                .read(part, &self.probs, mb, &mut top[x], &mut edge, steps);
            mb.inner = any || mb.small();
            let from = match mb.reference {
                0 => None,
                i => self.refs[i as usize - 1].as_ref(),
            };
            if let Some(from) = from {
                let out = (&mut pic, first);
                motion::inter(out, from, area, (x, y), mb, self.version, &mut t.buffers);
            } else {
                if mb.mode != B_PRED {
                    predict::whole(&mut pic[0], 16 * x, 16 * line, 16, mb.mode);
                }
                for p in &mut pic[1..] {
                    predict::whole(p, 8 * x, 8 * line, 8, mb.uv);
                }
            }
            for i in 0..24 {
                let (plane, x, y) = if i < 16 {
                    (0, 16 * x + 4 * (i % 4), 16 * line + 4 * (i / 4))
                } else {
                    (i / 4 - 3, 8 * x + 4 * (i % 2), 8 * line + 4 * (i % 4 / 2))
                };
                let p = &mut pic[plane];
                if i < 16 && mb.mode == B_PRED {
                    predict::small(p, x, y, area[0], mb.small[i]);
                }
                let stride = p.stride;
                t.coeffs.add(i, p.from(x, y), stride);
            }
        }
    }
}
/// Tree of the modes of 4x4 blocks.
const SMALL: [i8; 18] = [
    0, 2, -1, 4, -2, 6, 8, 12, -3, 10, -5, -6, -4, 14, -7, 16, -8, -9,
];
#[cfg(test)]
pub(crate) fn taps() -> impl Iterator<Item = &'static [i16; 8]> {
    motion::SIX.iter().chain(&motion::LINEAR)
}
