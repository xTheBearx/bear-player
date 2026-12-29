//! VP9 decoder written from the VP9 bitstream specification.
//!
//! Probabilities adapt to all of a frame, so the next one can be parsed only
//! after this one was. Jobs that run side by side therefore parse a frame as
//! a whole before they reconstruct it, while other jobs parse the next.
mod block;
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
                task.run(&data, &shop, order, after, Some(stop))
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
                task.run(&data, &shop, order, after, Some(stop))?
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
                    task.run(data, &self.shop, Order::Tiles, after, None)?;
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
/// Where the superblock rows of a frame begin and end in the log.
#[derive(Clone, Copy)]
struct Part {
    blocks: usize,
    /// First column of the tile.
    start: usize,
}
impl Task {
    /// Decode a frame. None if it is damaged.
    fn run(
        mut self,
        data: &[u8],
        shop: &Shop,
        order: Order,
        after: Promise<Probs>,
        stop: Option<&Arc<AtomicBool>>,
    ) -> Option<()> {
        let mut work = shop.tools.take::<Work>();
        let mut buffers = shop.tools.take::<inter::Buffers>();
        let done = self.decode(data, order, after, stop, &mut work, &mut buffers);
        if done.is_some() {
            work.log.rewind()
        } else {
            work.log.clear()
        }
        shop.tools.give(work);
        shop.tools.give(buffers);
        done
    }
    fn decode(
        &mut self,
        data: &[u8],
        order: Order,
        after: Promise<Probs>,
        stop: Option<&Arc<AtomicBool>>,
        work: &mut Work,
        buffers: &mut inter::Buffers,
    ) -> Option<()> {
        let stopped = || stop.is_some_and(|s| s.load(Ordering::Relaxed));
        self.mi.cells.from(0).fill(Mi::default());
        let old = self.probs.get()?;
        let mut probs = old.clone();
        let mut r = Reader::new(data.get(self.h.compressed.clone())?);
        if r.flag() {
            return None;
        }
        let h = &mut self.h;
        probs.read(&mut r, &mut h.modes)?;
        if !r.intact() {
            return None;
        }
        let h = &*h;
        let mut data = data.get(h.compressed.end..)?;
        let adapts = !h.error_resilient && !h.parallel;
        let mut after = Some(after);
        if !adapts && order == Order::Rows {
            after.take()?.keep(probs.clone())
        }
        work.counts.clear();
        work.above.clear(h.cols);
        let mut paint = Paint {
            h,
            sources: inter::Sources {
                refs: &self.refs,
                scales: self.scales,
            },
            planes: &mut self.planes,
            buffers,
            filter: deblock::Filter::new(h),
            lines: &self.lines.0,
            mark: Default::default(),
            next: 0,
        };
        let mut parts: Vec<Part> = vec![];
        let (cols, rows) = (1 << h.tile_cols, 1 << h.tile_rows);
        let cut = |i: usize, all: usize, log: usize| ((i * all.div_ceil(8)) >> log << 3).min(all);
        for tile_row in 0..rows {
            let (top, bottom) = (
                cut(tile_row, h.rows, h.tile_rows),
                cut(tile_row + 1, h.rows, h.tile_rows),
            );
            let mut tiles = vec![];
            let mut fine = true;
            for col in 0..cols {
                let tile = cut_tile(&mut data, tile_row + 1 < rows || col + 1 < cols);
                let r = tile.map(Reader::new).filter(|_| tile != Some(&[]));
                let Some(mut r) = r.filter(|r| !r.clone().flag()) else {
                    fine = false;
                    break;
                };
                r.flag();
                let area = [
                    cut(col, h.cols, h.tile_cols),
                    cut(col + 1, h.cols, h.tile_cols),
                ];
                tiles.push((r, area))
            }
            if !fine && order != Order::Tiles {
                return None;
            }
            let count = tiles.len();
            // Pairs of a row and the tiles in it, in either order.
            let steps = (bottom - top).div_ceil(8);
            for k in 0..steps * count {
                let (row, tile) = match order {
                    Order::Tiles => (k % steps, k / steps),
                    _ => (k / count, k % count),
                };
                let row = top + row * 8;
                let end = (row + 8).min(h.rows);
                let (r, [start, stop]) = &mut tiles[tile];
                let mut t = Tile {
                    h,
                    probs: &probs,
                    w: work,
                    mi: &mut self.mi.cells,
                    old_mi: self.old_mi.as_ref().map_or(&[], |m| m.get(end)),
                    segments: self.segments.as_ref().map_or(&[], |m| m.get(end)),
                    r: r.clone(),
                    left: Left::default(),
                    start: *start,
                    end: *stop,
                };
                for col in (*start..*stop).step_by(8) {
                    t.superblock(row, col)?;
                    if order != Order::Split {
                        let blocks = t.w.log.blocks.len();
                        let part = Part {
                            blocks,
                            start: *start,
                        };
                        paint.blocks(t.mi.all(), &mut t.w.log, part)?;
                        t.w.log.rewind();
                        paint.rewind()
                    }
                }
                if !t.r.intact() {
                    return None;
                }
                *r = t.r;
                if order == Order::Split {
                    parts.push(Part {
                        blocks: work.log.blocks.len(),
                        start: *start,
                    })
                }
                if order == Order::Tiles || tile + 1 < count {
                    continue;
                }
                if let Some(map) = &mut self.map {
                    for i in row * h.cols..end * h.cols {
                        map.cells[i] = self.mi.cells[i].segment
                    }
                    map.finish(end, h.cols)
                }
                self.mi.finish(end, h.cols);
                if order == Order::Rows {
                    paint.finish(self.mi.cells.all(), row)
                }
                if stopped() {
                    return None;
                }
            }
            if !fine {
                return None;
            }
        }
        if let Some(after) = after {
            if adapts {
                probs.adapt(old, &work.counts, h.modes.intra, self.after_key);
            }
            after.keep(probs)
        }
        let mi = self.mi.cells.all();
        match order {
            Order::Tiles => {
                if let Some(map) = &mut self.map {
                    for (to, m) in map.cells.from(0).iter_mut().zip(mi) {
                        *to = m.segment
                    }
                }
                for row in (0..h.rows).step_by(8) {
                    paint.filter.row(paint.planes, mi, row)
                }
            }
            Order::Rows => (),
            Order::Split => {
                let count = cols;
                for (k, part) in parts.into_iter().enumerate() {
                    paint.blocks(mi, &mut work.log, part)?;
                    if k % count + 1 == count {
                        paint.finish(mi, k / count * 8);
                        if stopped() {
                            return None;
                        }
                    }
                }
            }
        }
        Some(())
    }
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
/// Reconstructs parsed blocks.
struct Paint<'a> {
    h: &'a Header,
    sources: inter::Sources<'a>,
    planes: &'a mut [Plane<Writer<u16>>; 3],
    buffers: &'a mut inter::Buffers,
    filter: deblock::Filter<'a>,
    lines: &'a Progress,
    /// Position in the log and next block.
    mark: residual::Mark,
    next: usize,
}
impl Paint<'_> {
    fn rewind(&mut self) {
        self.mark = Default::default();
        self.next = 0
    }
    /// Reconstruct the blocks of a tile up to a place in the log.
    fn blocks(&mut self, mi: &[Mi], log: &mut residual::Log, part: Part) -> Option<()> {
        let h = self.h;
        while self.next < part.blocks {
            let at = log.blocks[self.next].map(|v| v as usize);
            let m = &mi[at[0] * h.cols + at[1]];
            if m.inter() {
                inter::predict(h, self.planes, &self.sources, self.buffers, m, at)?
            }
            residual::paint(h, self.planes, log, &mut self.mark, m, at, part.start);
            self.next += 1
        }
        Some(())
    }
    /// Filter what no prediction needs any more after a row of superblocks,
    /// and publish what does not change any more.
    fn finish(&mut self, mi: &[Mi], row: usize) {
        if row >= 8 {
            self.filter.row(self.planes, mi, row - 8)
        }
        let mut lines = (row * 8).saturating_sub(16);
        if row + 8 >= self.h.rows {
            self.filter.row(self.planes, mi, row);
            lines = usize::MAX
        }
        for (i, p) in self.planes.iter_mut().enumerate() {
            p.open(lines >> self.h.format.sub(i).1)
        }
        self.lines.set(lines)
    }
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
