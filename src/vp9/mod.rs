//! VP9 decoder written from the VP9 bitstream specification.
mod block;
mod deblock;
mod header;
mod inter;
mod intra;
mod probs;
mod residual;
mod tables;
mod transform;
use crate::Media;
use crate::color::Chroma;
use crate::planar::{self, Plane};
use crate::range::Reader;
use block::{Above, Mi};
use header::{Header, Segments};
use probs::{Counts, Probs};
use std::sync::Arc;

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
    planes: [Plane; 3],
}
/// Storage used while decoding a frame, kept for the next one.
#[derive(Default)]
struct Work {
    planes: [Plane; 3],
    mi: Vec<Mi>,
    /// Modes of the frame before, or nothing when they cannot predict.
    old_mi: Vec<Mi>,
    /// Segments of earlier frames.
    segments: Vec<u8>,
    above: Above,
    coeffs: residual::Coeffs,
    scales: [Option<inter::Scale>; 3],
    buffers: inter::Buffers,
}
#[derive(Default)]
pub(crate) struct Decoder {
    refs: [Option<Arc<Frame>>; 8],
    contexts: [Probs; 4],
    counts: Counts,
    format: Format,
    seg: Segments,
    /// Changes of the filter level by reference and mode.
    lf_ref: [i32; 4],
    lf_mode: [i32; 2],
    work: Work,
    /// Size of the last frame and whether it was shown.
    last: Option<([usize; 2], bool)>,
    after_key: bool,
    /// Planes of frames no longer needed.
    free: Vec<[Plane; 3]>,
    /// Set when the last packet was decoded but shows no picture.
    pub hidden: bool,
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
    /// Decode the frames of a packet and queue the last one shown.
    pub(crate) fn packet(&mut self, m: &mut Media, mut data: &[u8]) -> Option<()> {
        self.hidden = false;
        let mut shown = None;
        for n in sizes(data, data.len())? {
            let (frame, rest) = data.split_at_checked(n)?;
            data = rest;
            // Skipped frames of layered streams are empty.
            if !frame.is_empty()
                && let Some(f) = self.frame(frame)?
            {
                shown = Some(f);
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
    /// Decode a frame, returning the picture if it is shown.
    fn frame(&mut self, data: &[u8]) -> Option<Option<Arc<Frame>>> {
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
            return self.refs[slot as usize].clone().map(Some);
        }
        let mut h = Header::parse(data, self)?;
        if h.independent {
            self.work.segments.clear();
            if h.key || h.error_resilient || h.reset == 3 {
                self.contexts = Default::default();
            } else if h.reset == 2 {
                self.contexts[h.context] = Probs::default();
            }
            h.context = 0;
        }
        self.format = h.format;
        let mut refs: [Option<Arc<Frame>>; 3] = Default::default();
        if !h.modes.intra {
            refs = h.refs.map(|i| self.refs[i].clone());
        }
        self.prepare(&h, &refs)?;
        let mut probs = self.contexts[h.context].clone();
        let mut r = Reader::new(data.get(h.compressed.clone())?);
        if r.flag() {
            return None;
        }
        probs.read(&mut r, &mut h.modes)?;
        if !r.intact() {
            return None;
        }
        self.counts.clear();
        self.tiles(&h, &refs, &probs, data.get(h.compressed.end..)?)?;
        let w = &mut self.work;
        deblock::filter(&h, &mut w.planes, &w.mi);
        if h.seg.enabled && h.seg.update_map {
            w.segments.clear();
            w.segments.extend(w.mi.iter().map(|m| m.segment));
        }
        if !h.error_resilient && !h.parallel {
            let old = &self.contexts[h.context];
            probs.adapt(old, &self.counts, h.modes.intra, self.after_key);
        }
        if h.keep {
            self.contexts[h.context] = probs;
        }
        self.after_key = h.key;
        self.last = Some(([h.width, h.height], h.show));
        // Replaced references can be used again once nothing else holds them.
        drop(refs);
        let next = self.free.pop().unwrap_or_default();
        let f = Arc::new(Frame {
            format: h.format,
            planes: std::mem::replace(&mut w.planes, next),
        });
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if h.refresh >> i & 1 == 1
                && let Some(old) = slot.replace(f.clone())
                && let Some(old) = Arc::into_inner(old)
                && self.free.len() < 4
            {
                self.free.push(old.planes);
            }
        }
        Some(h.show.then_some(f))
    }
    fn prepare(&mut self, h: &Header, refs: &[Option<Arc<Frame>>; 3]) -> Option<()> {
        let w = &mut self.work;
        let size = [h.width, h.height];
        let cells = h.cols * h.rows;
        // Vectors of the last frame help when it was shown at the same size.
        std::mem::swap(&mut w.mi, &mut w.old_mi);
        let usable = self.last == Some((size, true)) && !h.error_resilient && !h.modes.intra;
        if !usable || w.old_mi.len() != cells {
            w.old_mi.clear();
        }
        w.mi.clear();
        w.mi.resize(cells, Mi::default());
        if self.last.is_none_or(|l| l.0 != size) {
            w.segments.clear();
        }
        w.segments.resize(cells, 0);
        for (i, p) in w.planes.iter_mut().enumerate() {
            let (sx, sy) = h.format.sub(i);
            p.resize((h.width + sx) >> sx, (h.height + sy) >> sy);
        }
        w.above.clear(h.cols);
        w.scales = [None; 3];
        if h.modes.intra {
            return Some(());
        }
        for (scale, r) in w.scales.iter_mut().zip(refs) {
            let r = r.as_ref()?;
            if !r.format.compatible(&h.format) {
                return None;
            }
            *scale = inter::Scale::new(size, [r.planes[0].w, r.planes[0].h]);
        }
        w.scales.iter().any(Option::is_some).then_some(())
    }
    fn tiles(
        &mut self,
        h: &Header,
        refs: &[Option<Arc<Frame>>; 3],
        probs: &Probs,
        mut data: &[u8],
    ) -> Option<()> {
        let (cols, rows) = (1 << h.tile_cols, 1 << h.tile_rows);
        let cut = |i: usize, all: usize, log: usize| ((i * all.div_ceil(8)) >> log << 3).min(all);
        for row in 0..rows {
            for col in 0..cols {
                let mut size = data.len();
                if row + 1 < rows || col + 1 < cols {
                    let (n, rest) = data.split_first_chunk()?;
                    size = u32::from_be_bytes(*n) as usize;
                    data = rest;
                }
                let (tile, rest) = data.split_at_checked(size)?;
                data = rest;
                let area = [
                    cut(row, h.rows, h.tile_rows),
                    cut(row + 1, h.rows, h.tile_rows),
                    cut(col, h.cols, h.tile_cols),
                    cut(col + 1, h.cols, h.tile_cols),
                ];
                let w = &mut self.work;
                block::decode_tile(h, refs, probs, &mut self.counts, w, tile, area)?;
            }
        }
        Some(())
    }
}
fn output(m: &mut Media, f: &Frame) -> Option<()> {
    let mut signal = m.signal;
    signal.full = f.format.full;
    signal.matrix = match f.format.space {
        1 | 3 => 6,
        2 => 1,
        4 => 7,
        5 => 9,
        _ => signal.matrix,
    };
    let chroma = match (f.format.sx, f.format.sy) {
        (1, 1) => Chroma::C420,
        (1, _) => Chroma::C422,
        (_, 1) => Chroma::C440,
        _ if f.format.space == 7 => Chroma::Rgb,
        _ => Chroma::C444,
    };
    planar::show(m, &f.planes, f.format.depth, chroma, signal)
}
#[cfg(test)]
pub(crate) fn taps() -> impl Iterator<Item = &'static [i16; 8]> {
    tables::TAPS.iter()
}
