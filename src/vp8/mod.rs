//! VP8 decoder written from RFC 6386. The first partition of a frame carries
//! modes and probability updates. The others have the coefficients, taking
//! turns by macroblock row.
mod filter;
mod motion;
mod predict;
mod residual;
mod tables;
use crate::Media;
use crate::color::Chroma;
use crate::planar::{self, Plane};
use crate::range::Reader;
use std::sync::Arc;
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
}
impl Mb {
    /// Whether 4x4 blocks are predicted on their own.
    fn small(&self) -> bool {
        matches!(self.mode, B_PRED | SPLIT)
    }
}
/// Parameters of the loop filter.
struct Loop {
    simple: bool,
    sharp: i16,
    key: bool,
}
type Picture = [Plane; 3];

pub(crate) struct Decoder {
    context: motion::Context,
    refs: [Option<Arc<Picture>>; 3],
    size: [usize; 2],
    probs: [u8; 1056],
    /// Quantizers and filter levels of segments.
    seg: [[i32; 4]; 2],
    absolute: bool,
    /// Changes of the filter level by reference and mode.
    adjust: [i32; 8],
    map: Vec<u8>,
    blocks: Vec<Mb>,
    coeffs: residual::Coeffs,
    buffers: crate::mc::Buffers,
    /// Planes of a frame no longer needed.
    free: Vec<Picture>,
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
            blocks: vec![],
            coeffs: Default::default(),
            buffers: Default::default(),
            free: vec![],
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
fn output(m: &mut Media, p: &Picture) -> Option<()> {
    planar::show(m, p, 8, Chroma::C420, m.signal)
}
impl Decoder {
    /// Forget all references. Decoding continues at the next key frame.
    #[allow(dead_code)]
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
                self.free.clear();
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
        let data = b.get(if key { 10 } else { 3 }..)?;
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
            simple: r.flag(),
            key,
            sharp: 0,
        };
        let level = r.take(6) as i32;
        let filter = Loop {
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
        let mut rest = data.get(size + 3 * (count - 1)..)?;
        let mut parts = Vec::with_capacity(count);
        for i in 0..count {
            let mut n = rest.len();
            if i + 1 < count {
                let b = &data[size + 3 * i..][..3];
                n = u32::from_le_bytes([b[0], b[1], b[2], 0]) as usize;
            }
            let (part, next) = rest.split_at_checked(n)?;
            parts.push(Reader::new(part));
            rest = next;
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
        let mut above = vec![0; cols * 4];
        let mut top = vec![residual::Edge::default(); cols];
        self.blocks.clear();
        self.blocks.resize(cols * rows, Mb::default());
        let mut pic = self.free.pop().unwrap_or_default();
        for (i, p) in pic.iter_mut().enumerate() {
            let [w, h] = self.size.map(|v| if i == 0 { v } else { v.div_ceil(2) });
            p.resize(w, h);
        }
        let area = [cols * 16, rows * 16];
        for y in 0..rows {
            let mut left = [0; 4];
            let mut edge = residual::Edge::default();
            let part = &mut parts[y % count];
            for x in 0..cols {
                let index = y * cols + x;
                let (before, rest) = self.blocks.split_at_mut(index);
                let mb = &mut rest[0];
                if update {
                    self.map[index] = r.tree(&[2, 4, 0, -1, -2, -3], &segprob) as u8;
                }
                let segment = self.map[index] as usize & 3;
                if let Some(p) = skip {
                    mb.skip = r.bit(p);
                }
                let mut small = [0; 16];
                let mut uv = 0;
                if !key && r.bit(self.context.choice[0]) {
                    self.context.modes(&mut r, mb, before, cols, rows);
                } else {
                    mb.mode = if key {
                        r.tree(&[-4, 2, 4, 6, 0, -2, -3, -1], &[145, 156, 163, 128])
                    } else {
                        r.tree(&[0, 2, 4, 6, -2, -3, -1, -4], &self.context.y)
                    } as u8;
                    let above = &mut above[x * 4..][..4];
                    if mb.mode == B_PRED {
                        for (i, b) in small.iter_mut().enumerate() {
                            let (a, l) = (&mut above[i % 4], &mut left[i / 4]);
                            let start = (*a as usize * 10 + *l as usize) * 9;
                            let probs = if key {
                                &KF[start..]
                            } else {
                                &[120, 90, 79, 133, 87, 85, 80, 111, 151]
                            };
                            *b = r.tree(&SMALL, probs) as u8;
                            (*a, *l) = (*b, *b);
                        }
                    } else {
                        above.fill(mb.mode);
                        left.fill(mb.mode);
                    }
                    let probs = if key {
                        &[142, 114, 183]
                    } else {
                        &self.context.uv
                    };
                    uv = r.tree(&[0, 2, -2, 4, -3, -1], probs) as u8;
                }
                let mut level = levels[segment];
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
                let any = self.coeffs.read(
                    part,
                    &self.probs,
                    mb,
                    &mut top[x],
                    &mut edge,
                    &steps[segment],
                );
                mb.inner = any || mb.small();
                if mb.reference > 0 {
                    let from = self.refs[mb.reference as usize - 1].as_ref()?;
                    let b = &mut self.buffers;
                    motion::inter(&mut pic, from, area, x, y, mb, version, b);
                } else {
                    if mb.mode != B_PRED {
                        predict::whole(&mut pic[0], 16 * x, 16 * y, 16, mb.mode);
                    }
                    for p in &mut pic[1..] {
                        predict::whole(p, 8 * x, 8 * y, 8, uv);
                    }
                }
                for i in 0..24 {
                    let (plane, x, y) = if i < 16 {
                        (0, 16 * x + 4 * (i % 4), 16 * y + 4 * (i / 4))
                    } else {
                        (i / 4 - 3, 8 * x + 4 * (i % 2), 8 * y + 4 * (i % 4 / 2))
                    };
                    let p = &mut pic[plane];
                    if i < 16 && mb.mode == B_PRED {
                        predict::small(p, x, y, area[0], small[i]);
                    }
                    let stride = p.stride;
                    self.coeffs.add(i, p.from(x, y), stride);
                }
            }
            if !r.intact() || !part.intact() {
                return None;
            }
        }
        if let Some((context, probs)) = saved {
            (self.context, self.probs) = (context, probs);
        }
        if level != 0 {
            for (i, mb) in self.blocks.iter().enumerate() {
                filter::apply(&mut pic, i % cols, i / cols, mb, &filter);
            }
        }
        for k in [2, 1] {
            match copy[k] {
                1 => self.refs[k] = self.refs[0].clone(),
                2 => self.refs[k] = self.refs[3 - k].clone(),
                _ => (),
            }
        }
        let pic = Arc::new(pic);
        for (slot, update) in self.refs.iter_mut().zip(refresh) {
            if update
                && let Some(old) = slot.replace(pic.clone())
                && let Some(old) = Arc::into_inner(old)
            {
                self.free.push(old);
            }
        }
        if tag & 16 == 0 {
            self.hidden = true;
            return Some(());
        }
        output(m, &pic)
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
