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
use paint::{Easel, Paint};
use post::Post;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, PartialEq, Eq)]
pub struct Obu<'a> {
    pub kind: u8,
    pub temporal_id: u8,
    pub spatial_id: u8,
    pub payload: &'a [u8],
}
impl<'a> Obu<'a> {
    /// Parse a single open bitstream unit from a bounded sample, returning
    /// the remaining units. Without an explicit length the sample ends here.
    pub fn parse(mut data: &'a [u8]) -> Option<(Self, &'a [u8])> {
        let (&h, rest) = data.split_first()?;
        if h & 0x81 != 0 {
            return None;
        }
        data = rest;
        let ext = if h & 4 != 0 {
            let (&v, tail) = data.split_first()?;
            if v & 7 != 0 {
                return None;
            }
            data = tail;
            v
        } else {
            0
        };
        let size = if h & 2 != 0 {
            let mut value = 0u64;
            for i in 0..8 {
                let (&v, tail) = data.split_first()?;
                data = tail;
                value |= ((v & 127) as u64) << (i * 7);
                if v & 128 == 0 {
                    break;
                }
                if i == 7 {
                    return None;
                }
            }
            u32::try_from(value).ok()? as usize
        } else {
            data.len()
        };
        let (payload, remaining) = data.split_at_checked(size)?;
        Some((
            Self {
                kind: h >> 3,
                temporal_id: ext >> 5,
                spatial_id: (ext >> 3) & 3,
                payload,
            },
            remaining,
        ))
    }
}
/// Little endian number of up to 8 groups of 7 bits.
fn leb128(data: &[u8]) -> Option<(usize, &[u8])> {
    let n = data.iter().take(8).position(|&v| v & 128 == 0)? + 1;
    let (bytes, rest) = data.split_at(n);
    let v = bytes
        .iter()
        .rev()
        .fold(0u64, |v, &b| v << 7 | (b & 127) as u64);
    Some((u32::try_from(v).ok()? as usize, rest))
}
/// Units of a temporal unit in the length delimited format of Annex B.
fn delimited(data: &[u8]) -> Option<Vec<Obu<'_>>> {
    let (n, mut data) = leb128(data)?;
    if n != data.len() {
        return None;
    }
    let mut out = vec![];
    while !data.is_empty() {
        let (n, rest) = leb128(data)?;
        let (mut frame, rest) = rest.split_at_checked(n)?;
        data = rest;
        while !frame.is_empty() {
            let (n, rest) = leb128(frame)?;
            let (unit, rest) = rest.split_at_checked(n)?;
            out.push(Obu::parse(unit)?.0);
            frame = rest;
        }
    }
    (out.first()?.kind == 2).then_some(out)
}
/// Units of a temporal unit in either format.
fn split(data: &[u8]) -> Option<Vec<Obu<'_>>> {
    delimited(data).or_else(|| {
        let (mut data, mut out) = (data, vec![]);
        while !data.is_empty() {
            let (obu, rest) = Obu::parse(data)?;
            out.push(obu);
            data = rest;
        }
        Some(out)
    })
}
/// Find the temporal units of a raw stream, either the low overhead format of
/// Section 5 or Annex B. `Decoder::packet` accepts the units of both.
pub fn units(data: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    let mut out = vec![];
    if data.starts_with(&[0x12, 0]) {
        let mut rest = data;
        let mut start = 0;
        while let Some((obu, tail)) = Obu::parse(rest) {
            let at = data.len() - rest.len();
            if obu.kind == 2 && at > start {
                out.push(start..at);
                start = at;
            }
            rest = tail;
        }
        // What follows a cut or damaged unit is left out.
        let end = data.len() - rest.len();
        if end > start {
            out.push(start..end);
        }
    } else {
        let mut start = 0;
        while let Some((n, rest)) = leb128(&data[start..]) {
            let end = data.len() - rest.len() + n;
            if end > data.len() || out.is_empty() && delimited(&data[start..end]).is_none() {
                break;
            }
            out.push(start..end);
            start = end;
        }
    }
    (!out.is_empty()).then_some(out)
}
/// Size of the pictures of a temporal unit that has a sequence header.
pub fn size(data: &[u8]) -> Option<[usize; 2]> {
    let list = split(data)?;
    let head = list.iter().find(|o| o.kind == 1)?;
    let s = Sequence::parse(head.payload)?;
    Some([s.width, s.height])
}
/// Whether the first frame of a temporal unit is a key frame.
pub fn key(data: &[u8]) -> Option<bool> {
    let mut reduced = false;
    for obu in split(data)? {
        match obu.kind {
            1 => reduced = Sequence::parse(obu.payload)?.reduced,
            // A new frame of type 0, not a repeated one.
            3 | 6 => return Some(reduced || obu.payload.first()? >> 5 == 0),
            _ => {}
        }
    }
    Some(false)
}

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
    /// Stand-in for a reference that never arrived.
    fn grey(sequence: &Arc<Sequence>, order: usize, shop: &Shop) -> Self {
        let (w, h) = (sequence.width, sequence.height);
        let planes = std::array::from_fn(|i| {
            let mut p = shop.plane(sequence, i, w, h);
            p.from(0, 0).fill(1 << (sequence.depth - 1));
            p.share()
        });
        let header = Header {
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
        };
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
            return self.send(&card, m, data, crew, wanted);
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
        let (mut m, shop, many) = (m.apart(), self.shop.clone(), crew.size() > 1);
        let last = tasks.pop();
        let run = |task: Task| {
            let shop = shop.clone();
            crew.run(move |stop| task.run(&shop, many, Some(stop)))
        };
        let before: Vec<_> = tasks.into_iter().map(run).collect();
        let shop = shop.clone();
        Some(crew.run(move |stop| {
            if let Some(task) = last {
                task.run(&shop, many, Some(stop))?
            }
            for t in before {
                t.wait()?
            }
            let mut shot = Shot::default();
            if let Some((f, grain)) = shown {
                f.lines.wait(usize::MAX);
                shot.show(wanted, move || {
                    output(&mut m, &f, &grain, &shop.tools).map(|_| m)
                })?
            }
            Some(shot)
        }))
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
    /// Give the tasks of a temporal unit to `run`, and find the last picture
    /// it shows.
    fn frames(&mut self, data: &[u8], run: &mut dyn FnMut(Task) -> Option<()>) -> Option<Shown> {
        self.hidden = false;
        let mut pending: Option<Pending> = None;
        let mut shown: Shown = None;
        for obu in split(data)? {
            let layers = self.sequence.as_ref().map_or(0, |s| s.points[0].0);
            let extended = obu.temporal_id != 0 || obu.spatial_id != 0;
            let inside =
                layers >> obu.temporal_id & 1 != 0 && layers >> (obu.spatial_id + 8) & 1 != 0;
            if obu.kind != 1 && layers != 0 && extended && !inside {
                continue;
            }
            match obu.kind {
                1 => {
                    let s = Sequence::parse(obu.payload)?;
                    if self.sequence.as_deref() != Some(&s) {
                        self.sequence = Some(Arc::new(s));
                    }
                }
                3 | 6 if pending.is_none() => {
                    let s = self.sequence.clone()?;
                    let mut b = Bits::new(obu.payload);
                    let layer = [obu.temporal_id, obu.spatial_id];
                    let h = Header::parse(&mut b, &s, &self.refs, layer)?;
                    if let Some(i) = h.show_existing {
                        let f = self.refs[i].clone().filter(|f| f.header.showable)?;
                        if f.header.kind == KEY {
                            self.refs.fill(Some(f.clone()));
                        }
                        let grain = f.header.grain.clone();
                        shown = Some((f, grain));
                        continue;
                    }
                    self.replace_missing(&s, &h)?;
                    let mut p = Pending {
                        header: h,
                        tiles: vec![],
                    };
                    if obu.kind == 6 {
                        let rest = obu.payload.get(b.pos.div_ceil(8)..)?;
                        if p.group(rest)? {
                            let f = self.finish(p, run)?;
                            if f.header.show {
                                let grain = f.header.grain.clone();
                                shown = Some((f, grain));
                            }
                            continue;
                        }
                    }
                    pending = Some(p);
                }
                4 => {
                    if pending.as_mut()?.group(obu.payload)? {
                        let f = self.finish(pending.take()?, run)?;
                        if f.header.show {
                            let grain = f.header.grain.clone();
                            shown = Some((f, grain));
                        }
                    }
                }
                _ => {}
            }
        }
        if pending.is_some() {
            return None;
        }
        Some(shown)
    }
    /// References announced with another order hint were lost.
    fn replace_missing(&mut self, s: &Arc<Sequence>, h: &Header) -> Option<()> {
        let Some(expected) = h.expected else {
            return Some(());
        };
        for (slot, order) in self.refs.iter_mut().zip(expected) {
            if slot.as_ref().is_none_or(|f| f.header.order != order) {
                if s.width.max(s.height) > header::MAX_SIZE {
                    return None;
                }
                *slot = Some(Arc::new(Frame::grey(s, order, &self.shop)));
            }
        }
        Some(())
    }
    /// Let `run` decode a frame and update the references.
    fn finish(
        &mut self,
        p: Pending,
        run: &mut dyn FnMut(Task) -> Option<()>,
    ) -> Option<Arc<Frame>> {
        let s = self.sequence.clone()?;
        let mut h = p.header;
        let refs: [Option<Arc<Frame>>; 7] = std::array::from_fn(|i| {
            if h.intra {
                None
            } else {
                self.refs[h.ref_idx[i]].clone()
            }
        });
        let mut scales: [inter::Scale; 7] = Default::default();
        let mut sources = vec![];
        if !h.intra {
            for (scale, r) in scales.iter_mut().zip(&refs) {
                *scale = inter::usable(&s, &h, r.as_ref()?)?;
            }
            if h.ref_mvs {
                sources = mvpred::sources(&s, &h, &refs)?;
            }
        }
        let primary = match h.primary {
            Some(i) => Some(self.refs[h.ref_idx[i]].clone()?),
            None => None,
        };
        let previous = primary.as_ref().filter(|f| {
            h.seg_enabled && (f.header.mi_cols, f.header.mi_rows) == (h.mi_cols, h.mi_rows)
        });
        let previous = previous.and_then(|f| f.segments.clone());
        let segments = (h.seg_enabled && h.seg_update_map)
            .then(|| FieldWriter::new(self.shop.segments.writer(h.mi_rows * h.mi_cols, 0)));
        let motion = (!h.intra).then(|| {
            let cells = h.mi_rows * h.mi_cols / 4;
            FieldWriter::new(self.shop.motion.writer(cells, Saved::default()))
        });
        let planes = std::array::from_fn(|i| self.shop.plane(&s, i, h.upscaled, h.height));
        let lines = Finish(Default::default());
        let (after, cdf) = promise();
        let tile_cols = std::mem::take(&mut h.tile_cols);
        let tile_rows = std::mem::take(&mut h.tile_rows);
        let f = Arc::new(Frame {
            // Later frames do not need the geometry of the tiles.
            header: h.clone(),
            sequence: s.clone(),
            planes: planes.each_ref().map(Plane::share),
            lines: lines.0.clone(),
            motion: motion.as_ref().map(FieldWriter::field),
            segments: match &segments {
                Some(w) => Some(w.field()),
                None => previous.clone(),
            },
            cdf,
            surface: Default::default(),
        });
        let refresh = h.refresh;
        (h.tile_cols, h.tile_rows) = (tile_cols, tile_rows);
        run(Task {
            s,
            h,
            tiles: p.tiles.into_iter().map(<[u8]>::to_vec).collect(),
            refs,
            scales,
            sources,
            cdf: primary.map(|f| f.cdf.clone()),
            after,
            previous,
            segments,
            motion,
            planes,
            order: self.card.as_ref().map(|_| hardware::Order {
                frame: f.clone(),
                refs: self.refs.clone(),
            }),
            lines,
        })?;
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if refresh >> i & 1 == 1 {
                *slot = Some(f.clone())
            }
        }
        Some(f)
    }
}
/// Blocks of a row of superblocks in a tile.
struct Part {
    /// Number of blocks up to its end.
    blocks: usize,
    area: Area,
    /// Lines above the end of the row, if it is the last tile there.
    lines: Option<usize>,
}
impl Task {
    /// Decode a frame. None if it is damaged. If there are `many` jobs at a
    /// time, others should not wait long for the results.
    fn run(self, shop: &Shop, many: bool, stop: Option<&Arc<AtomicBool>>) -> Option<()> {
        let mut work = shop.tools.take::<Work>();
        let done = self.decode(shop, many, stop, &mut work);
        work.scratch.log.clear();
        shop.tools.give(work);
        done
    }
    fn decode(
        mut self,
        shop: &Shop,
        many: bool,
        stop: Option<&Arc<AtomicBool>>,
        work: &mut Work,
    ) -> Option<()> {
        let stopped = || stop.is_some_and(|s| s.load(Ordering::Relaxed));
        let (s, h) = (&*self.s, &self.h);
        let Work {
            maps,
            scratch,
            easel,
            field,
        } = work;
        maps.prepare(s, h);
        for v in &mut easel.lf_tx {
            v.resize(maps.mi.len(), 0);
        }
        field.clear();
        if h.ref_mvs && !h.intra {
            field.resize(h.mi_rows * h.mi_cols / 4, Projected::default())
        }
        let start = match &self.cdf {
            Some(cdf) => cdf.get()?.restart(),
            None => Cdfs::default_for(h.q),
        };
        let mut after = Some(self.after);
        let split = many && h.frame_end_update;
        if !h.frame_end_update {
            after.take()?.keep(start.clone())
        }
        let past: [bool; 8] = std::array::from_fn(|i| s.distance(h.hints[i], h.order) < 0);
        let mut post = Post::new(s, h, &mut self.planes, &self.lines.0, shop, many);
        let mut parts: Vec<Part> = vec![];
        let columns = h.tile_cols.len() - 1;
        let n = if s.sb128 { 32 } else { 16 };
        for (k, rows) in h.tile_rows.windows(2).enumerate() {
            scratch.above.reset(maps.stride);
            let mut tiles: Vec<_> = (h.tile_cols.windows(2).enumerate())
                .map(|(i, cols)| {
                    let area = Area {
                        top: rows[0],
                        bottom: rows[1],
                        left: cols[0],
                        right: cols[1],
                    };
                    let data = &self.tiles[k * columns + i];
                    Cursor::new(h, area, start.clone(), data)
                })
                .collect();
            for row in (rows[0]..rows[1]).step_by(n) {
                let end = (row + n).min(h.mi_rows);
                if !field.is_empty() {
                    for top in (row / 2..end / 2).step_by(8) {
                        mvpred::motion_rows(&self.sources, h, top, field)
                    }
                }
                let previous = self.previous.as_ref().map(|f| f.get(end));
                for (i, cursor) in tiles.iter_mut().enumerate() {
                    let area = cursor.area;
                    let mut t =
                        Tile::new(s, h, cursor, maps, previous, &self.scales, field, scratch);
                    for col in (area.left..area.right).step_by(n) {
                        t.superblock(row, col)?;
                        if split {
                            continue;
                        }
                        let log = &mut t.t.log;
                        let (mi, inter_tx) = (&t.m.mi, &t.m.inter_tx);
                        let (planes, refs) = (&mut *post.canvas, &self.refs);
                        Paint::new(s, h, area, planes, mi, inter_tx, refs, &self.scales, easel)
                            .blocks(log, &mut Default::default(), log.len());
                        log.clear()
                    }
                    if !t.intact() {
                        return None;
                    }
                    let lines = (i + 1 == columns).then_some(4 * (row + n));
                    if split {
                        parts.push(Part {
                            blocks: scratch.log.len(),
                            area,
                            lines,
                        })
                    } else if let Some(end) = lines {
                        post.step(maps, &easel.lf_tx, end, shop)
                    }
                }
                if let Some(to) = &mut self.segments {
                    for r in row..end {
                        let from = &maps.mi[r * maps.stride..][..h.mi_cols];
                        for (to, m) in to.cells.from(r * h.mi_cols).iter_mut().zip(from) {
                            *to = m.segment
                        }
                    }
                    to.finish(end, h.mi_cols)
                }
                if let Some(to) = &mut self.motion {
                    for r in (row..end).step_by(2) {
                        // The last of each group of four blocks counts.
                        let from = &maps.mi[(r + 1) * maps.stride..][..h.mi_cols];
                        let to = &mut to.cells.from(r / 2 * h.mi_cols / 2)[..h.mi_cols / 2];
                        for (to, m) in to.iter_mut().zip(from.iter().skip(1).step_by(2)) {
                            *to = Saved::of(m, &past)
                        }
                    }
                    to.finish(end / 2, h.mi_cols / 2)
                }
                if stopped() {
                    return None;
                }
            }
            if (k * columns..(k + 1) * columns).contains(&h.context_tile)
                && let Some(after) = after.take()
            {
                after.keep(tiles.swap_remove(h.context_tile % columns).cdf)
            }
        }
        if let Some(after) = after {
            after.keep(start)
        }
        let mut at = Default::default();
        for part in parts {
            let planes = &mut *post.canvas;
            let (mi, inter_tx) = (&maps.mi, &maps.inter_tx);
            Paint::new(
                s,
                h,
                part.area,
                planes,
                mi,
                inter_tx,
                &self.refs,
                &self.scales,
                easel,
            )
            .blocks(&scratch.log, &mut at, part.blocks);
            if let Some(end) = part.lines {
                post.step(maps, &easel.lf_tx, end, shop);
                if stopped() {
                    return None;
                }
            }
        }
        post.close(shop);
        Some(())
    }
}
/// Queue a finished picture with its film grain.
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
fn output(m: &mut Media, f: &Frame, grain: &Grain, tools: &Tools) -> Option<()> {
    let s = &f.sequence;
    let (signal, chroma) = signal(m, s);
    let planes = f.planes.each_ref().map(Plane::view);
    if !grain.apply {
        return planar::show(m, &planes[..s.planes()], s.depth, chroma, signal);
    }
    let mut noisy = tools.take::<[Plane; 3]>();
    for (o, p) in noisy.iter_mut().zip(&planes) {
        o.data.clear();
        o.data.extend_from_slice(p.data);
        (o.stride, o.w, o.h) = (p.stride, p.w, p.h);
    }
    grain::apply(grain, s, &mut noisy, f.header.upscaled, f.header.height);
    let done = planar::show(m, &noisy[..s.planes()], s.depth, chroma, signal);
    tools.give(noisy);
    done
}
#[cfg(test)]
pub(crate) fn taps() -> impl Iterator<Item = &'static [i16; 8]> {
    tables::SUBPEL.iter().flatten()
}
#[cfg(test)]
mod tests {
    use super::*;
    /// Samples of the first reference up to its coded size.
    fn coded(d: &Decoder) -> Vec<u16> {
        let f = d.refs[0].as_ref().unwrap();
        let (w, h) = (f.header.mi_cols * 4, f.header.mi_rows * 4);
        let mut out = vec![];
        let planes = f.planes.each_ref().map(Plane::view);
        for (p, s) in planes.iter().zip([1, 2, 2]) {
            for y in 0..h / s {
                out.extend(&p.row(y)[..w / s]);
            }
        }
        out
    }
    // Native-plane checksums from FFmpeg decoding libaom key frames with
    // horizontal, vertical and two-dimensional gradients, including chroma.
    #[test]
    fn quantized_ac_samples() {
        for (packet, expected) in [
            // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
            (
                &[
                    18, 0, 10, 11, 0, 0, 0, 3, 188, 252, 249, 181, 242, 128, 128, 50, 84, 16, 0,
                    140, 128, 0, 0, 144, 0, 0, 10, 208, 126, 228, 18, 174, 147, 80, 237, 109, 12,
                    217, 54, 82, 222, 252, 149, 120, 105, 114, 36, 147, 160, 166, 55, 121, 82, 199,
                    173, 251, 209, 82, 95, 184, 217, 210, 92, 207, 125, 149, 107, 210, 115, 89,
                    162, 196, 176, 246, 160, 192, 122, 208, 88, 30, 104, 210, 214, 115, 101, 79,
                    219, 216, 129, 76, 22, 77, 184, 185, 55, 225, 129, 172, 201, 161, 61,
                ][..],
                11609026815676179529u64,
            ),
            // 16x16 blocks with Paeth, vertical, horizontal and smooth modes.
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 3, 53, 251, 230, 215, 200, 2, 50, 49, 16, 0, 140, 128,
                    8, 32, 0, 9, 2, 0, 10, 208, 126, 228, 19, 240, 158, 107, 72, 122, 77, 237, 183,
                    76, 151, 13, 222, 0, 197, 28, 222, 254, 6, 30, 227, 155, 141, 30, 152, 127, 4,
                    159, 27, 182, 131, 11, 126, 216, 173,
                ][..],
                699904422510158270u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 32, 8, 50, 15, 20, 0, 44, 128, 0,
                    0, 144, 0, 0, 19, 42, 157, 71, 215, 239,
                ][..],
                18115708821640548608u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 3, 55, 255, 230, 215, 202, 2, 50, 32, 20, 0, 35, 32, 2,
                    8, 0, 2, 75, 0, 0, 15, 38, 246, 2, 80, 130, 211, 87, 254, 218, 124, 38, 139,
                    92, 244, 79, 148, 13, 240, 124, 24,
                ][..],
                6405817099208377213u64,
            ),
            (
                &[
                    18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 15, 16, 0, 208, 0,
                    0, 2, 128, 0, 0, 19, 176, 107, 142, 19, 64,
                ][..],
                11937064026927843520u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 39, 254, 109, 124, 128, 32, 50, 17, 20, 0, 44, 128,
                    0, 0, 144, 0, 0, 2, 142, 241, 28, 115, 110, 87, 32,
                ][..],
                15449820364831793952u64,
            ),
            (
                &[
                    18, 0, 10, 10, 0, 0, 0, 2, 175, 255, 155, 95, 40, 8, 50, 22, 20, 0, 44, 128, 0,
                    0, 146, 192, 0, 15, 38, 246, 2, 80, 130, 104, 17, 4, 186, 117, 18, 236,
                ][..],
                15665679691958882812u64,
            ),
            (
                &[
                    18, 0, 10, 10, 64, 0, 0, 2, 175, 255, 155, 95, 44, 97, 50, 22, 16, 0, 178, 0,
                    0, 2, 64, 0, 0, 10, 208, 126, 228, 18, 18, 3, 9, 190, 158, 222, 130, 32,
                ][..],
                18211942408957340864u64,
            ),
        ] {
            let mut d = Decoder::default();
            d.packet(&mut Media::default(), packet).unwrap();
            let samples = coded(&d);
            assert_eq!(
                samples
                    .iter()
                    .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
                expected
            );
        }
    }
    // libaom 12-bit 128x128 CRF 12, 25 and 50. Compare the native
    // reference samples against FFmpeg before conversion to 8-bit RGB.
    #[test]
    fn filtered_key_pictures() {
        for (packet, expected) in [
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 21, 16, 0, 134,
                    0, 0, 0, 128, 11, 128, 0, 226, 56, 129, 214, 66, 123, 227, 106, 119, 155, 202,
                ][..],
                10332282709355786209u64,
            ),
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 22, 16, 0, 140,
                    128, 2, 8, 1, 9, 0, 184, 3, 186, 29, 167, 193, 234, 185, 149, 198, 90, 3, 128,
                ][..],
                17790515502791556164u64,
            ),
            (
                &[
                    18, 0, 10, 11, 64, 0, 0, 3, 55, 255, 230, 215, 203, 24, 64, 50, 20, 16, 0, 153,
                    0, 2, 8, 0, 139, 46, 184, 10, 1, 178, 169, 28, 180, 30, 66, 10, 64,
                ][..],
                7522998322765708859u64,
            ),
        ] {
            let mut d = Decoder::default();
            d.packet(&mut Media::default(), packet).unwrap();
            let samples = coded(&d);
            assert_eq!(samples.len(), 128 * 128 * 3 / 2);
            assert_eq!(
                samples
                    .iter()
                    .fold(0u64, |n, &v| n.wrapping_mul(31).wrapping_add(v as u64)),
                expected
            );
        }
    }
    #[test]
    fn packet_bounds_and_layer_ids() {
        let (first, rest) = Obu::parse(&[0x12, 0, 0x36, 0x68, 0x81, 0, 5]).unwrap();
        assert_eq!(first.kind, 2);
        let (second, rest) = Obu::parse(rest).unwrap();
        assert_eq!(
            (second.kind, second.temporal_id, second.spatial_id),
            (6, 3, 1)
        );
        assert_eq!(second.payload, &[5]);
        assert!(rest.is_empty());
        assert!(Obu::parse(&[0x32, 2, 1]).is_none());
        assert!(Obu::parse(&[0x32, 128, 128, 128, 128, 128, 128, 128, 128, 0]).is_none());
    }
    #[test]
    fn units_of_both_raw_formats() {
        // Two temporal units holding a delimiter and a padding unit.
        let plain = [0x12, 0, 0x7a, 1, 128, 0x12, 0, 0x7a, 2, 1, 128];
        assert_eq!(units(&plain).unwrap(), [0..5, 5..11]);
        assert_eq!(units(&plain[..10]).unwrap(), [0..5, 5..7]);
        let delimited = [6, 5, 1, 0x10, 2, 0x78, 128, 7, 6, 1, 0x10, 3, 0x78, 1, 128];
        assert_eq!(units(&delimited).unwrap(), [0..7, 7..15]);
        assert_eq!(units(&delimited[..14]).unwrap(), [0..7]);
        assert_eq!(split(&delimited[..7]).unwrap().len(), 2);
        assert_eq!(key(&delimited[..7]), Some(false));
        assert!(units(&[1, 2, 3]).is_none());
        assert!(units(&[]).is_none());
    }
}
