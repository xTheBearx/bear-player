//! AV1 decoder written from the AV1 bitstream specification.
mod block;
mod cdef;
mod cdf;
mod cdf_tables;
mod deblock;
mod grain;
mod header;
mod inter;
mod intra;
mod mvpred;
mod residual;
mod restore;
mod symbol;
mod tables;
mod transform;
mod warp;
use crate::color::{Chroma, Signal};
use crate::planar::{self, Plane};
use crate::{Media, bits::Bits};
use block::{Area, Mi, Restore, Scratch};
use cdf::Cdfs;
use header::{Grain, Header, INTRA_ONLY, KEY, Refs, Sequence};
use mvpred::{Projected, Saved};
use std::sync::Arc;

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

/// A decoded picture and the state later frames may continue from.
pub struct Frame {
    header: Header,
    sequence: Arc<Sequence>,
    planes: [Plane; 3],
    motion: Vec<Saved>,
    segments: Vec<u8>,
    cdf: Box<Cdfs>,
}
impl Frame {
    /// Stand-in for a reference that never arrived.
    fn grey(sequence: &Arc<Sequence>, order: usize) -> Self {
        let (w, h) = (sequence.width, sequence.height);
        let mut planes: [Plane; 3] = Default::default();
        for (i, p) in planes.iter_mut().enumerate().take(sequence.planes()) {
            let (sx, sy) = if i > 0 {
                (sequence.sx, sequence.sy)
            } else {
                (0, 0)
            };
            p.resize((w + sx) >> sx, (h + sy) >> sy);
            p.data.fill(1 << (sequence.depth - 1));
        }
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
        Self {
            header,
            sequence: sequence.clone(),
            planes,
            motion: vec![],
            segments: vec![],
            cdf: Cdfs::default_for(0),
        }
    }
}
/// Storage used while decoding a frame, kept for the next one.
#[derive(Default)]
struct Work {
    planes: [Plane; 3],
    spare: Plane,
    mi: Vec<Mi>,
    /// Length of rows of `mi` and of the other maps in 4x4 units.
    stride: usize,
    inter_tx: Vec<u8>,
    lf_tx: [Vec<u8>; 2],
    cdef: Vec<i8>,
    restore: [Vec<Restore>; 3],
    previous: Option<Arc<Frame>>,
    scratch: Scratch,
    scales: [inter::Scale; 7],
    field: Vec<Projected>,
    restoration: Box<restore::Buffers>,
}
#[derive(Default)]
pub(crate) struct Decoder {
    sequence: Option<Arc<Sequence>>,
    refs: Refs,
    work: Work,
    /// Planes of frames no longer needed.
    free: Vec<[Plane; 3]>,
    /// Set when the last packet was decoded but shows no picture.
    pub hidden: bool,
}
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
    /// Decode a temporal unit and queue the last picture it shows, which is
    /// the one of the highest spatial layer.
    pub(crate) fn packet(&mut self, m: &mut Media, data: &[u8]) -> Option<()> {
        self.hidden = false;
        let mut pending: Option<Pending> = None;
        let mut shown: Option<(Arc<Frame>, Grain)> = None;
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
                            let f = self.finish(p)?;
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
                        let f = self.finish(pending.take()?)?;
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
        let Some((frame, grain)) = shown else {
            self.hidden = true;
            return Some(());
        };
        self.output(m, &frame, &grain)
    }
    fn output(&mut self, m: &mut Media, f: &Frame, grain: &Grain) -> Option<()> {
        let s = &f.sequence;
        let (w, h) = (f.header.upscaled, f.header.height);
        let mut noisy;
        let mut planes = &f.planes;
        if grain.apply {
            noisy = self.free.pop().unwrap_or_default();
            for (o, p) in noisy.iter_mut().zip(planes) {
                o.clone_from(p);
            }
            grain::apply(grain, s, &mut noisy, w, h);
            planes = &noisy;
        }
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
        planar::show(m, &planes[..s.planes()], s.depth, chroma, signal)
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
                *slot = Some(Arc::new(Frame::grey(s, order)));
            }
        }
        Some(())
    }
    /// Decode all tiles of a frame, filter it and update the references.
    fn finish(&mut self, p: Pending) -> Option<Arc<Frame>> {
        let s = self.sequence.clone()?;
        let mut h = p.header;
        let w = &mut self.work;
        let refs: [Option<Arc<Frame>>; 7] = std::array::from_fn(|i| {
            if h.intra {
                None
            } else {
                self.refs[h.ref_idx[i]].clone()
            }
        });
        w.prepare(&s, &h, &refs)?;
        let primary = h.primary.and_then(|i| self.refs[h.ref_idx[i]].clone());
        w.previous = primary.clone().filter(|f| {
            h.seg_enabled
                && (f.header.mi_cols, f.header.mi_rows) == (h.mi_cols, h.mi_rows)
                && !f.segments.is_empty()
        });
        let start = match &primary {
            Some(f) => f.cdf.restart(),
            None if h.primary.is_none() => Cdfs::default_for(h.q),
            None => return None,
        };
        let mut saved = None;
        let columns = h.tile_cols.len() - 1;
        for (i, data) in p.tiles.iter().enumerate() {
            let (row, col) = (i / columns, i % columns);
            let area = Area {
                top: h.tile_rows[row],
                bottom: h.tile_rows[row + 1],
                left: h.tile_cols[col],
                right: h.tile_cols[col + 1],
            };
            let cdf = block::decode_tile(&s, &h, &refs, w, start.clone(), area, data)?;
            if h.frame_end_update && i == h.context_tile {
                saved = Some(cdf);
            }
        }
        let cdf = saved.unwrap_or(start);
        let planes = w.post_filter(&s, &h, &mut self.free);
        let motion = w.motion(&s, &h);
        let segments = w.segments(&h);
        w.previous = None;
        // Later frames only need the geometry of the tiles while decoding.
        h.tile_cols = vec![];
        h.tile_rows = vec![];
        let refresh = h.refresh;
        let f = Arc::new(Frame {
            header: h,
            sequence: s,
            planes,
            motion,
            segments,
            cdf,
        });
        // Replaced references can be used again once nothing else holds them.
        drop((refs, primary));
        for (i, slot) in self.refs.iter_mut().enumerate() {
            if refresh >> i & 1 == 1
                && let Some(old) = slot.replace(f.clone())
                && let Some(old) = Arc::into_inner(old)
                && self.free.len() < 4
            {
                self.free.push(old.planes);
            }
        }
        Some(f)
    }
}
impl Work {
    fn prepare(&mut self, s: &Sequence, h: &Header, refs: &[Option<Arc<Frame>>; 7]) -> Option<()> {
        self.stride = h.mi_cols.next_multiple_of(32);
        let rows = h.mi_rows.next_multiple_of(32);
        let cells = self.stride * rows;
        for (i, p) in self.planes.iter_mut().enumerate() {
            let (sx, sy) = if i > 0 { (s.sx, s.sy) } else { (0, 0) };
            if i < s.planes() {
                p.resize((h.width + sx) >> sx, (h.height + sy) >> sy);
            } else {
                *p = Plane::default();
            }
        }
        self.mi.clear();
        self.mi.resize(cells, Mi::EMPTY);
        self.inter_tx.resize(cells, 0);
        for v in &mut self.lf_tx {
            v.resize(cells, 0);
        }
        self.cdef.clear();
        self.cdef.resize(cells / 256, -1);
        for (i, v) in self.restore.iter_mut().enumerate() {
            v.clear();
            if i < s.planes() && h.lr_type[i] != header::NONE {
                let (a, b) = block::restore_units(s, h, i);
                v.resize(a * b, Restore::default());
            }
        }
        self.field.clear();
        if !h.intra {
            for (scale, r) in self.scales.iter_mut().zip(refs) {
                *scale = inter::usable(s, h, r.as_ref()?)?;
            }
            if h.ref_mvs {
                mvpred::motion_field(s, h, refs, &mut self.field)?;
            }
        }
        Some(())
    }
    /// Apply the filters of a frame and hand over its planes.
    fn post_filter(&mut self, s: &Sequence, h: &Header, free: &mut Vec<[Plane; 3]>) -> [Plane; 3] {
        let stride = self.stride;
        deblock::filter(s, h, &mut self.planes, &self.mi, &self.lf_tx, stride);
        let restored = h.lr_type != [header::NONE; 3];
        let mut out = free.pop().unwrap_or_default();
        if h.cdef {
            for (o, p) in out.iter_mut().zip(&self.planes) {
                o.clone_from(p);
            }
            cdef::filter(s, h, &self.planes, &mut out, &self.mi, stride, &self.cdef);
        } else if restored {
            for (o, p) in out.iter_mut().zip(&self.planes) {
                o.clone_from(p);
            }
        } else {
            std::mem::swap(&mut out, &mut self.planes);
        }
        if h.upscaled != h.width {
            restore::upscale(s, h, &mut out, &mut self.spare);
            if restored {
                restore::upscale(s, h, &mut self.planes, &mut self.spare);
            }
        }
        if restored {
            let mut done = free.pop().unwrap_or_default();
            for i in 0..3 {
                done[i].clone_from(&out[i]);
                let (before, units) = (&self.planes[i], &self.restore[i]);
                restore::filter(
                    s,
                    h,
                    i,
                    before,
                    &out[i],
                    &mut done[i],
                    units,
                    &mut self.restoration,
                );
            }
            free.push(std::mem::replace(&mut out, done));
        }
        out
    }
    /// Motion kept for later frames, one vector for each 8x8 block.
    fn motion(&self, s: &Sequence, h: &Header) -> Vec<Saved> {
        if h.intra {
            return vec![];
        }
        let past: [bool; 8] = std::array::from_fn(|i| s.distance(h.hints[i], h.order) < 0);
        let mut out = Vec::with_capacity(h.mi_rows * h.mi_cols / 4);
        for row in self
            .mi
            .chunks_exact(self.stride)
            .take(h.mi_rows)
            .skip(1)
            .step_by(2)
        {
            out.extend(row[..h.mi_cols].iter().skip(1).step_by(2).map(|m| {
                let mut v = Saved::default();
                for (r, mv) in m.refs.into_iter().zip(m.mv) {
                    let small = mv.y.unsigned_abs() <= 4095 && mv.x.unsigned_abs() <= 4095;
                    if r > 0 && past[r as usize] && small {
                        v = Saved {
                            reference: r as u8,
                            mv,
                        };
                    }
                }
                v
            }));
        }
        out
    }
    fn segments(&self, h: &Header) -> Vec<u8> {
        if !h.seg_enabled {
            return vec![];
        }
        if !h.seg_update_map {
            return self
                .previous
                .as_ref()
                .map_or(vec![], |f| f.segments.clone());
        }
        let rows = self.mi.chunks_exact(self.stride).take(h.mi_rows);
        rows.flat_map(|row| row[..h.mi_cols].iter().map(|m| m.segment))
            .collect()
    }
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
        for (p, s) in f.planes.iter().zip([1, 2, 2]) {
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
