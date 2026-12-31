//! AV1 decoder written from the AV1 bitstream specification.
//!
//! Most frames continue with the probabilities that an earlier one ends with.
//! Jobs that run side by side therefore parse such a frame as a whole before
//! they reconstruct it, while other jobs parse the next.
mod block;
mod cdef;
mod cdf;
mod cdf_tables;
mod deblock;
mod frames;
mod grain;
mod hardware;
mod header;
mod inter;
mod intra;
mod mvpred;
mod paint;
mod post;
mod residual;
mod restore;
mod symbol;
mod tables;
mod transform;
mod warp;

mod decode;
mod obu;
use crate::codec::Shot;
use crate::color::{Chroma, Signal};
use crate::planar::{self, Plane};
use crate::pool::{
    Crew, Field, FieldWriter, Finish, Later, Progress, Promise, Rows, Shelf, Ticket, Tools, Writer,
    promise,
};
use crate::{Media, bits::Bits};
use block::{Area, Cursor, Maps, Scratch, Tile};
use cdf::Cdfs;
use header::{Grain, Header, INTRA_ONLY, KEY, Refs, Sequence};
use mvpred::{Projected, Saved};
use obu::split;
pub use obu::{Obu, key, size, units};
use paint::{Easel, Paint};
use post::Post;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

/// A picture, which a job may still be decoding, and the state later frames
/// may continue from.
pub struct Frame {
    header: Header,
    sequence: Arc<Sequence>,
    planes: [Plane<Arc<Rows<u16>>>; 3],
    /// Finished lines of luma samples, also in the other planes.
    lines: Arc<Progress>,
    motion: Option<Field<Saved>>,
    segments: Option<Field<u8>>,
    cdf: Later<Box<Cdfs>>,
    /// The picture on a graphics card, if that decodes it.
    surface: OnceLock<crate::hardware::Surface>,
}
impl Frame {
    fn grey_header(w: usize, h: usize, order: usize) -> Header {
        Header {
            order,
            kind: INTRA_ONLY,
            intra: true,
            width: w,
            upscaled: w,
            height: h,
            render: [w, h],
            denom: 8,
            mi_cols: w.div_ceil(8) * 2,
            mi_rows: h.div_ceil(8) * 2,
            gm: [(0, header::IDENTITY); 8],
            ..Header::default()
        }
    }
    /// Stand-in for a reference that never arrived.
    fn grey(sequence: &Arc<Sequence>, order: usize, shop: &Shop) -> Self {
        let (w, h) = (sequence.width, sequence.height);
        let planes = std::array::from_fn(|i| {
            let mut p = shop.plane(sequence, i, w, h);
            p.from(0, 0).fill(1 << (sequence.depth - 1));
            p.share()
        });
        let header = Self::grey_header(w, h, order);
        let lines = Arc::new(Progress::default());
        lines.finish();
        Self {
            header,
            sequence: sequence.clone(),
            planes,
            lines,
            motion: None,
            segments: None,
            cdf: Later::known(Cdfs::default_for(0)),
            surface: Default::default(),
        }
    }
    /// Wait for the lines of a plane before `end`, which may be outside.
    #[inline(always)]
    fn wait(&self, end: i64, plane: usize) {
        let sy = if plane > 0 { self.sequence.sy } else { 0 };
        let lines = end.clamp(1, self.planes[plane].h as i64) as usize;
        self.lines.wait((lines << sy).min(self.planes[0].h))
    }
}
/// Buffers of all frames and working memory of all jobs.
#[derive(Default)]
struct Shop {
    samples: [Shelf<u16>; 2],
    motion: Shelf<Saved>,
    segments: Shelf<u8>,
    tools: Tools,
}
impl Shop {
    /// A plane of a frame, given the size of luma. Its samples are old ones.
    fn plane(&self, s: &Sequence, i: usize, w: usize, h: usize) -> Plane<Writer<u16>> {
        let (sx, sy) = if i > 0 { (s.sx, s.sy) } else { (0, 0) };
        let (w, h) = if i < s.planes() {
            ((w + sx) >> sx, (h + sy) >> sy)
        } else {
            (0, 0)
        };
        Plane::new(w, h, &self.samples[(i > 0) as usize])
    }
}
/// Working memory of a job.
#[derive(Default)]
struct Work {
    maps: Maps,
    scratch: Scratch,
    /// Large, so that a new one is not copied over the stack several times.
    easel: Box<Easel>,
    field: Vec<Projected>,
}
/// All that a job needs to decode a frame.
struct Task {
    s: Arc<Sequence>,
    h: Header,
    tiles: Vec<Vec<u8>>,
    refs: [Option<Arc<Frame>>; 7],
    scales: [inter::Scale; 7],
    /// Where motion vectors are predicted from.
    sources: Vec<mvpred::Source>,
    /// Probabilities to start with, unless they are the usual ones.
    cdf: Option<Later<Box<Cdfs>>>,
    after: Promise<Box<Cdfs>>,
    /// Segments of an earlier frame, if they can predict.
    previous: Option<Field<u8>>,
    segments: Option<FieldWriter<u8>>,
    motion: Option<FieldWriter<Saved>>,
    planes: [Plane<Writer<u16>>; 3],
    order: Option<hardware::Order>,
    /// This must come last, so that it ends when all is written.
    lines: Finish,
}
#[derive(Default, Clone)]
pub(crate) struct Decoder {
    sequence: Option<Arc<Sequence>>,
    refs: Refs,
    shop: Arc<Shop>,
    /// Set when the last packet was decoded but shows no picture.
    pub hidden: bool,
    /// Decodes in place of the processor.
    pub card: Option<crate::hardware::Session>,
}
type Shown = Option<(Arc<Frame>, Grain)>;
/// A frame whose tiles are being collected.
struct Pending<'a> {
    header: Header,
    tiles: Vec<&'a [u8]>,
}
impl<'a> Pending<'a> {
    /// Split a tile group, reporting whether it completes the frame.
    fn group(&mut self, data: &'a [u8]) -> Option<bool> {
        let h = &self.header;
        let count = (h.tile_cols.len() - 1) * (h.tile_rows.len() - 1);
        let mut b = Bits::new(data);
        let (mut start, mut end) = (0, count - 1);
        if count > 1 && b.flag()? {
            start = b.get(h.tile_bits)?;
            end = b.get(h.tile_bits)?;
        }
        if start != self.tiles.len() || end < start || end >= count {
            return None;
        }
        let mut data = data.get(b.pos.div_ceil(8)..)?;
        for i in start..=end {
            let mut size = data.len();
            if i < end {
                let (n, rest) = data.split_at_checked(h.tile_size_bytes)?;
                size = 1 + n.iter().rev().fold(0, |v, &b| v << 8 | b as usize);
                data = rest;
            }
            let (tile, rest) = data.split_at_checked(size)?;
            self.tiles.push(tile);
            data = rest;
        }
        Some(end + 1 == count)
    }
}
impl Decoder {
    /// Forget all references. Decoding continues at the next key frame.
    #[allow(dead_code)]
    pub(crate) fn reset(&mut self) {
        self.refs = Default::default();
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
            return self.send(&card, m, data, (crew, wanted));
        }
        let mut tasks = vec![];
        let shown = self.frames(data, &mut |task| {
            tasks.push(task);
            Some(())
        })?;
        match &shown {
            None => self.hidden = true,
            Some((f, _)) if m.w == 0 => (m.w, m.h) = (f.planes[0].w, f.planes[0].h),
            _ => (),
        }

        Some(self.schedule(m.apart(), tasks, shown, (crew, wanted)))
    }
    fn schedule(
        &self,
        m: Media,
        mut tasks: Vec<Task>,
        shown: Shown,
        (crew, wanted): (&Crew, bool),
    ) -> Ticket<Shot> {
        let (shop, many) = (self.shop.clone(), crew.size() > 1);
        let last = tasks.pop();
        let run = |task: Task| {
            let shop = shop.clone();
            crew.run(move |stop| task.run(&shop, many, Some(stop)))
        };
        let before: Vec<_> = tasks.into_iter().map(run).collect();
        crew.run(move |stop| {
            if let Some(task) = last {
                task.run(&shop, many, Some(stop))?
            }
            for t in before {
                t.wait()?
            }
            finish_shot(m, shown, wanted, shop)
        })
    }
    /// Decode a temporal unit and queue the last picture it shows, which is
    /// the one of the highest spatial layer.
    pub(crate) fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        let shop = self.shop.clone();
        let shown = self.frames(data, &mut |task| task.run(&shop, false, None))?;
        let Some((frame, grain)) = shown else {
            self.hidden = true;
            return Some(());
        };
        output(m, &frame, &grain, &shop.tools)
    }
}

fn finish_shot(mut m: Media, shown: Shown, wanted: bool, shop: Arc<Shop>) -> Option<Shot> {
    let mut shot = Shot::default();
    if let Some((f, grain)) = shown {
        f.lines.wait(usize::MAX);
        shot.show(wanted, move || {
            output(&mut m, &f, &grain, &shop.tools).map(|_| m)
        })?
    }
    Some(shot)
}
/// Immutable frame parameters shared by tile parsing and reconstruction.
#[derive(Clone, Copy)]
struct Picture<'a> {
    s: &'a Sequence,
    h: &'a Header,
    refs: &'a [Option<Arc<Frame>>; 7],
    scales: &'a [inter::Scale; 7],
}
/// The meaning and the layout of the samples.
fn signal(m: &Media, s: &Sequence) -> (Signal, Chroma) {
    let mut signal = m.signal;
    signal.full = s.full;
    if let Some([primaries, transfer, matrix]) = s.color {
        signal = Signal {
            full: s.full,
            primaries: primaries as usize,
            transfer: transfer as usize,
            matrix: matrix as usize,
        };
    }
    let chroma = match (s.mono, s.sx, s.sy) {
        (true, ..) => Chroma::Mono,
        (_, 1, 1) => Chroma::C420,
        (_, 1, _) => Chroma::C422,
        _ if s.color.is_some_and(|c| c[2] == 0) => Chroma::Rgb,
        _ => Chroma::C444,
    };
    (signal, chroma)
}
/// Queue a finished picture with its film grain.
fn output(m: &mut Media, f: &Frame, grain: &Grain, tools: &Tools) -> Option<()> {
    let s = &f.sequence;
    let (signal, chroma) = signal(m, s);
    let planes = f.planes.each_ref().map(Plane::view);
    if !grain.apply {
        return planar::show(m, &planes[..s.planes()], (s.depth, chroma), signal);
    }
    let mut noisy = tools.take::<[Plane; 3]>();
    for (o, p) in noisy.iter_mut().zip(&planes) {
        o.data.clear();
        o.data.extend_from_slice(p.data);
        (o.stride, o.w, o.h) = (p.stride, p.w, p.h);
    }
    grain::apply(grain, s, &mut noisy, [f.header.upscaled, f.header.height]);
    let done = planar::show(m, &noisy[..s.planes()], (s.depth, chroma), signal);
    tools.give(noisy);
    done
}
#[cfg(test)]
pub(crate) fn taps() -> impl Iterator<Item = &'static [i16; 8]> {
    tables::SUBPEL.iter().flatten()
}
#[cfg(test)]
mod tests;
#[cfg(test)]
mod units;
