//! VP8 decoder written from RFC 6386. The first partition of a frame carries
//! modes and probability updates. The others have the coefficients, taking
//! turns by macroblock row.
mod filter;
mod header;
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
    planar::show(m, &planes, (8, Chroma::C420), m.signal)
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
                self.complete(y - 1);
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

    fn complete(&mut self, y: usize) {
        self.smooth(y);
        for (i, p) in self.planes.iter_mut().enumerate() {
            p.open(y * if i == 0 { 16 } else { 8 })
        }
        self.lines.0.set(y * 16)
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
            filter::apply(&mut pic, (x, y - first), mb, &self.filter)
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
                .read((part, &self.probs), mb, (&mut top[x], &mut edge), steps);
            mb.inner = any || mb.small();
            let from = match mb.reference {
                0 => None,
                i => self.refs[i as usize - 1].as_ref(),
            };
            if let Some(from) = from {
                let mut prediction = motion::Prediction {
                    from,
                    size: area,
                    version: self.version,
                    buffers: &mut t.buffers,
                };
                prediction.inter((&mut pic, first), (x, y), mb);
            } else {
                Scratch::intra(&mut pic, mb, (x, line));
            }
            t.finish(&mut pic, mb, (x, line), area[0]);
        }
    }
}
impl Scratch {
    fn intra(pic: &mut Canvas, mb: &Mb, (x, line): (usize, usize)) {
        if mb.mode != B_PRED {
            predict::whole(&mut pic[0], (16 * x, 16 * line), 16, mb.mode);
        }
        for p in &mut pic[1..] {
            predict::whole(p, (8 * x, 8 * line), 8, mb.uv);
        }
    }

    fn finish(&mut self, pic: &mut Canvas, mb: &Mb, (x, line): (usize, usize), width: usize) {
        for i in 0..24 {
            let (plane, x, y) = if i < 16 {
                (0, 16 * x + 4 * (i % 4), 16 * line + 4 * (i / 4))
            } else {
                (i / 4 - 3, 8 * x + 4 * (i % 2), 8 * line + 4 * (i % 4 / 2))
            };
            let p = &mut pic[plane];
            if i < 16 && mb.mode == B_PRED {
                predict::small(p, (x, y), width, mb.small[i]);
            }
            let stride = p.stride;
            self.coeffs.add(i, p.from(x, y), stride);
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
