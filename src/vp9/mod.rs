//! VP9 decoder written from the VP9 bitstream specification.
//!
//! Probabilities adapt to all of a frame, so the next one can be parsed only
//! after this one was. Jobs that run side by side therefore parse a frame as
//! a whole before they reconstruct it, while other jobs parse the next.
mod block;
mod decode;
use decode::Schedule;
mod deblock;
mod hardware;
mod header;
mod inter;
mod intra;
mod probs;
mod residual;
mod tables;
mod transform;
use crate::Media;
use crate::codec::Shot;
use crate::color::Chroma;
use crate::planar::{self, Plane};
use crate::pool::{
    Crew, Field, FieldWriter, Finish, Later, Progress, Promise, Rows, Shelf, Ticket, Tools, Writer,
    promise,
};
use crate::range::Reader;
use block::{Left, Mi, Tile, Work};
use header::{Header, Segments};
use probs::Probs;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

/// Layout of samples, kept from the last key frame.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Format {
    pub depth: usize,
    /// Logarithms of the chroma subsampling.
    pub sx: usize,
    pub sy: usize,
    pub space: u8,
    pub full: bool,
}
impl Format {
    fn sub(&self, plane: usize) -> (usize, usize) {
        if plane > 0 {
            (self.sx, self.sy)
        } else {
            (0, 0)
        }
    }
    fn compatible(&self, b: &Self) -> bool {
        (self.depth, self.sx, self.sy) == (b.depth, b.sx, b.sy)
    }
}
pub struct Frame {
    format: Format,
    planes: [Plane<Arc<Rows<u16>>>; 3],
    /// Finished lines of luma samples, also in the other planes.
    lines: Arc<Progress>,
    /// The picture on a graphics card, if that decodes it.
    surface: OnceLock<crate::hardware::Surface>,
}
/// Buffers of all frames and working memory of all jobs.
#[derive(Default)]
struct Shop {
    samples: [Shelf<u16>; 2],
    mi: Shelf<Mi>,
    segments: Shelf<u8>,
    tools: Tools,
}
/// The order of work on a frame.
#[derive(Clone, Copy, PartialEq)]
enum Order {
    /// One tile after the other, and the loop filter at the end.
    Tiles,
    /// Rows of superblocks, with everything done to each at once.
    Rows,
    /// Parse everything first, so that the next frame can be parsed.
    Split,
}
/// All that a job needs to decode a frame.
struct Task {
    h: Header,
    refs: [Option<Arc<Frame>>; 3],
    scales: [Option<inter::Scale>; 3],
    planes: [Plane<Writer<u16>>; 3],
    mi: FieldWriter<Mi>,
    old_mi: Option<Field<Mi>>,
    /// Segments of earlier frames and of this one, if they are stored.
    segments: Option<Field<u8>>,
    map: Option<FieldWriter<u8>>,
    probs: Later<Probs>,
    /// The frame before was a key frame.
    after_key: bool,
    /// This must come last, so that it ends when all is written.
    lines: Finish,
}
/// What following frames need from a task, once it succeeded.
struct Outcome {
    frame: Arc<Frame>,
    probs: Later<Probs>,
    segments: Option<Field<u8>>,
}
#[derive(Default, Clone)]
pub(crate) struct Decoder {
    refs: [Option<Arc<Frame>>; 8],
    contexts: [Option<Later<Probs>>; 4],
    format: Format,
    seg: Segments,
    /// Changes of the filter level by reference and mode.
    lf_ref: [i32; 4],
    lf_mode: [i32; 2],
    shop: Arc<Shop>,
    /// Modes of the last frame.
    mi: Option<Field<Mi>>,
    /// Segments of earlier frames, or None when all are zero.
    segments: Option<Field<u8>>,
    /// Size of the last frame and whether it was shown.
    last: Option<([usize; 2], bool)>,
    after_key: bool,
    /// Set when the last packet was decoded but shows no picture.
    pub hidden: bool,
    /// Decodes in place of the processor.
    pub card: Option<crate::hardware::Session>,
}
// Profile 3 inserts a reserved bit immediately before show_existing_frame.
pub(crate) fn flags(v: u8) -> u8 {
    if v >> 4 == 11 { v << 1 } else { v }
}
/// Sizes of the frames in a packet of `len` bytes, given its end.
pub(crate) fn sizes(tail: &[u8], len: usize) -> Option<Vec<usize>> {
    let marker = *tail.last()?;
    let width = (1 + ((marker >> 3) & 3)) as usize;
    let count = (1 + (marker & 7)) as usize;
    let span = 2 + width * count;
    if marker & 224 != 192 || tail.len() < span || tail[tail.len() - span] != marker {
        return Some(vec![len]);
    }
    let values = tail[tail.len() - span + 1..tail.len() - 1]
        .chunks_exact(width)
        .map(|b| b.iter().rev().fold(0usize, |x, &c| x * 256 + c as usize))
        .collect::<Vec<_>>();
    (values.iter().sum::<usize>() + span <= len).then_some(values)
}
/// Whether a packet starts with a key frame.
#[allow(dead_code)]
pub(crate) fn key(data: &[u8]) -> Option<bool> {
    let first = *data.first()?;
    if first >> 6 != 2 {
        return None;
    }
    // Neither a repeated frame nor one predicted from others.
    Some(flags(first) & 12 == 0)
}
impl Decoder {
    /// Forget all references. Decoding continues at the next key frame.
    #[allow(dead_code)]
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
        self.last = None;
        self.hidden = false;
    }
    /// The state between two packets, to go back to.
    pub(crate) fn save(&self) -> Self {
        self.clone()
    }
    /// Start jobs that decode the frames of a packet. The result is that of
    /// the last one. None if the packet needs `packet`, which the caller must
    /// then apply to the state before.
    pub(crate) fn start(
        &mut self,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        if let Some(card) = self.card.clone() {
            return self.send(&card, m, data, crew, wanted);
        }
        self.hidden = false;
        let mut shown = None;
        let mut before: Vec<Ticket<()>> = vec![];
        let mut last: Option<(Task, Promise<Probs>, Vec<u8>, Order)> = None;
        let run = |(task, after, data, order): (Task, Promise<Probs>, Vec<u8>, Order), shop| {
            crew.run(move |stop| {
                let shop: Arc<Shop> = shop;
                task.run(
                    &data,
                    &shop,
                    Schedule {
                        order,
                        stop: Some(stop),
                    },
                    after,
                )
            })
        };
        for data in frames(data)? {
            match self.next(data)? {
                Next::Repeat(f) => shown = Some(f),
                Next::Decode(h) => {
                    let (show, adapts) = (h.show, !h.error_resilient && !h.parallel);
                    let (task, outcome, after) = self.prepare(*h)?;
                    let order = if adapts && crew.size() > 1 {
                        Order::Split
                    } else {
                        Order::Rows
                    };
                    if show {
                        shown = Some(outcome.frame.clone())
                    }
                    self.accept(&task.h.clone(), outcome);
                    if let Some(job) = last.replace((task, after, data.to_vec(), order)) {
                        before.push(run(job, self.shop.clone()))
                    }
                }
            }
        }
        match &shown {
            None => self.hidden = true,
            Some(f) if m.w == 0 => (m.w, m.h) = (f.planes[0].w, f.planes[0].h),
            _ => (),
        }
        let (mut m, shop) = (m.apart(), self.shop.clone());
        Some(crew.run(move |stop| {
            if let Some((task, after, data, order)) = last {
                task.run(
                    &data,
                    &shop,
                    Schedule {
                        order,
                        stop: Some(stop),
                    },
                    after,
                )?
            }
            for t in before {
                t.wait()?
            }
            let mut shot = Shot::default();
            if let Some(f) = shown {
                f.lines.wait(usize::MAX);
                shot.show(wanted, move || output(&mut m, &f).map(|_| m))?
            }
            Some(shot)
        }))
    }
    /// Decode the frames of a packet and queue the last one shown.
    pub(crate) fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        self.hidden = false;
        let mut shown = None;
        for data in frames(data)? {
            match self.next(data)? {
                Next::Repeat(f) => shown = Some(f),
                Next::Decode(h) => {
                    let (task, outcome, after) = self.prepare(*h)?;
                    let h = task.h.clone();
                    task.run(
                        data,
                        &self.shop,
                        Schedule {
                            order: Order::Tiles,
                            stop: None,
                        },
                        after,
                    )?;
                    if h.show {
                        shown = Some(outcome.frame.clone())
                    }
                    self.accept(&h, outcome)
                }
            }
        }
        match shown {
            Some(f) => output(m, &f),
            None => {
                self.hidden = true;
                Some(())
            }
        }
    }
    /// Read the header of a frame.
    fn next(&mut self, data: &[u8]) -> Option<Next> {
        let first = *data.first()?;
        if first >> 6 != 2 {
            return None;
        }
        if flags(first) & 8 != 0 {
            let slot = if first >> 4 == 11 {
                (first << 1 | data.get(1)? >> 7) & 7
            } else {
                first & 7
            };
            return self.refs[slot as usize].clone().map(Next::Repeat);
        }
        let mut h = Header::parse(data, self)?;
        if h.independent {
            self.segments = None;
            if h.key || h.error_resilient || h.reset == 3 {
                self.contexts = Default::default();
            } else if h.reset == 2 {
                self.contexts[h.context] = None;
            }
            h.context = 0;
        }
        self.format = h.format;
        Some(Next::Decode(Box::new(h)))
    }
    /// Gather what a frame needs, and what it will give to others.
    fn prepare(&mut self, h: Header) -> Option<(Task, Outcome, Promise<Probs>)> {
        let mut refs: [Option<Arc<Frame>>; 3] = Default::default();
        if !h.modes.intra {
            refs = h.refs.map(|i| self.refs[i].clone());
        }
        let size = [h.width, h.height];
        let cells = h.cols * h.rows;
        if self.last.is_none_or(|l| l.0 != size) {
            self.segments = None;
        }
        let Some(scales) = scales(&h, &refs) else {
            self.mi = None;
            return None;
        };
        let mi = FieldWriter::new(self.shop.mi.writer(cells, Mi::default()));
        // Vectors of the last frame help when it was shown at the same size.
        let old_mi = self.mi.replace(mi.field());
        let usable = self.last == Some((size, true)) && !h.error_resilient && !h.modes.intra;
        let old_mi = old_mi.filter(|m| usable && m.len() == cells);
        let planes = std::array::from_fn(|i| {
            let (sx, sy) = h.format.sub(i);
            let (w, high) = ((h.width + sx) >> sx, (h.height + sy) >> sy);
            Plane::new(w, high, &self.shop.samples[(i > 0) as usize])
        });
        let lines = Finish(Default::default());
        let frame = Arc::new(Frame {
            format: h.format,
            planes: planes.each_ref().map(Plane::share),
            lines: lines.0.clone(),
            surface: Default::default(),
        });
        let map = (h.seg.enabled && h.seg.update_map)
            .then(|| FieldWriter::new(self.shop.segments.writer(cells, 0)));
        let segments = self.segments.clone();
        let probs = self.contexts[h.context].clone();
        let (after, later) = promise();
        let outcome = Outcome {
            frame,
            probs: later,
            segments: map.as_ref().map(FieldWriter::field).or(segments.clone()),
        };
        let task = Task {
            refs,
            scales,
            planes,
            mi,
            old_mi,
            segments: segments.filter(|_| h.seg.enabled),
            map,
            probs: probs.unwrap_or_else(|| Later::known(Probs::default())),
            after_key: self.after_key,
            lines,
            h,
        };
        Some((task, outcome, after))
    }
    /// Make the results of a frame available to the next one.
    fn accept(&mut self, h: &Header, o: Outcome) {
        if h.keep {
            self.contexts[h.context] = Some(o.probs);
        }
        self.segments = o.segments;
        self.after_key = h.key;
        self.last = Some(([h.width, h.height], h.show));
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if h.refresh >> i & 1 == 1 {
                *slot = Some(o.frame.clone())
            }
        }
    }
}
/// Relative sizes of the references. None if they cannot be used.
fn scales(h: &Header, refs: &[Option<Arc<Frame>>; 3]) -> Option<[Option<inter::Scale>; 3]> {
    let mut scales = [None; 3];
    if h.modes.intra {
        return Some(scales);
    }
    for (scale, r) in scales.iter_mut().zip(refs) {
        let r = r.as_ref()?;
        if !r.format.compatible(&h.format) {
            return None;
        }
        *scale = inter::Scale::new([h.width, h.height], [r.planes[0].w, r.planes[0].h]);
    }
    scales.iter().any(Option::is_some).then_some(scales)
}
/// What a frame in a packet asks for.
enum Next {
    /// Show an earlier frame.
    Repeat(Arc<Frame>),
    Decode(Box<Header>),
}
/// Split a packet into frames.
fn frames(mut data: &[u8]) -> Option<Vec<&[u8]>> {
    let mut out = vec![];
    for n in sizes(data, data.len())? {
        let (frame, rest) = data.split_at_checked(n)?;
        data = rest;
        // Skipped frames of layered streams are empty.
        if !frame.is_empty() {
            out.push(frame)
        }
    }
    Some(out)
}
/// Take the data of a tile. All but the last one have a size in front.
fn cut_tile<'a>(data: &mut &'a [u8], sized: bool) -> Option<&'a [u8]> {
    let mut size = data.len();
    if sized {
        let (n, rest) = data.split_first_chunk()?;
        size = u32::from_be_bytes(*n) as usize;
        *data = rest;
    }
    let (tile, rest) = data.split_at_checked(size)?;
    *data = rest;
    Some(tile)
}
/// The meaning of the samples.
fn signal(m: &Media, format: &Format) -> crate::color::Signal {
    let mut signal = m.signal;
    signal.full = format.full;
    signal.matrix = match format.space {
        1 | 3 => 6,
        2 => 1,
        4 => 7,
        5 => 9,
        _ => signal.matrix,
    };
    signal
}
fn output(m: &mut Media, f: &Frame) -> Option<()> {
    let signal = signal(m, &f.format);
    let chroma = match (f.format.sx, f.format.sy) {
        (1, 1) => Chroma::C420,
        (1, _) => Chroma::C422,
        (_, 1) => Chroma::C440,
        _ if f.format.space == 7 => Chroma::Rgb,
        _ => Chroma::C444,
    };
    let planes = f.planes.each_ref().map(Plane::view);
    planar::show(m, &planes, f.format.depth, chroma, signal)
}
#[cfg(test)]
pub(crate) fn taps() -> impl Iterator<Item = &'static [i16; 8]> {
    tables::TAPS.iter()
}

#[cfg(test)]
mod tests;
