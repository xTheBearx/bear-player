//! Uncompressed frame header (section 6.2).
use super::probs::Modes;
mod quantizers;
use super::{Decoder, Format};
use crate::bits::Bits;
use quantizers::*;

/// Segment features persist until changed by a later frame.
#[derive(Default, Clone)]
pub struct Segments {
    pub enabled: bool,
    pub update_map: bool,
    pub temporal: bool,
    pub absolute: bool,
    pub tree: [u8; 7],
    pub predict: [u8; 3],
    /// Quantiser, filter level, reference and skip.
    data: [[Option<i16>; 4]; 8],
}
impl Segments {
    fn read(&mut self, r: &mut Bits) -> Option<()> {
        self.update_map = false;
        self.temporal = false;
        self.enabled = r.flag()?;
        if !self.enabled {
            return Some(());
        }
        let probability =
            |r: &mut Bits| -> Option<u8> { Some(if r.flag()? { r.get(8)? as u8 } else { 255 }) };
        self.update_map = r.flag()?;
        if self.update_map {
            for p in &mut self.tree {
                *p = probability(r)?;
            }
            self.temporal = r.flag()?;
            for p in &mut self.predict {
                *p = if self.temporal { probability(r)? } else { 255 };
            }
        }
        if r.flag()? {
            self.features(r)?;
        }
        Some(())
    }
    fn features(&mut self, r: &mut Bits) -> Option<()> {
        self.absolute = r.flag()?;
        for row in &mut self.data {
            for (v, (bits, sign)) in
                row.iter_mut()
                    .zip([(8, true), (6, true), (2, false), (0, false)])
            {
                *v = if r.flag()? {
                    Some(feature_value(r, bits, sign)?)
                } else {
                    None
                };
            }
        }
        Some(())
    }
    /// Of the tree and of the prediction of segments.
    pub fn probabilities(&self) -> [Vec<u8>; 2] {
        if self.enabled && self.update_map {
            [self.tree.to_vec(), self.predict.to_vec()]
        } else {
            [vec![255; 7], vec![255; 3]]
        }
    }
    pub fn feature(&self, segment: u8, i: usize) -> Option<i16> {
        self.data[segment as usize & 7][i].filter(|_| self.enabled)
    }
    fn value(&self, segment: usize, i: usize, base: i32) -> i32 {
        match self.feature(segment as u8, i) {
            Some(v) if self.absolute => v as i32,
            Some(v) => base + v as i32,
            None => base,
        }
    }
}
#[derive(Default, Clone)]
pub struct Header {
    pub key: bool,
    pub show: bool,
    pub error_resilient: bool,
    pub format: Format,
    pub width: usize,
    pub height: usize,
    /// Size in units of 8x8 samples.
    pub cols: usize,
    pub rows: usize,
    pub refresh: u8,
    pub refs: [usize; 3],
    /// Direction of the references, indexed from 1.
    pub bias: [bool; 4],
    pub modes: Modes,
    pub reset: usize,
    pub keep: bool,
    pub parallel: bool,
    pub context: usize,
    /// Reset what earlier frames left behind.
    pub independent: bool,
    pub sharp: i32,
    /// Values as they were sent, for a card.
    pub profile: usize,
    pub level: i32,
    pub deltas: bool,
    pub new_deltas: bool,
    pub lf_ref: [i32; 4],
    pub lf_mode: [i32; 2],
    pub q: i32,
    pub delta_q: [i32; 3],
    pub filtered: bool,
    /// Filter level by segment, reference and whether motion is not zero.
    pub levels: [[[u8; 2]; 4]; 8],
    pub seg: Segments,
    /// DC and AC steps by segment for luma and chroma.
    pub steps: [[[i32; 2]; 2]; 8],
    /// Logarithms of the number of tiles.
    pub tile_cols: usize,
    pub tile_rows: usize,
    /// Position and size of the compressed header.
    pub compressed: std::ops::Range<usize>,
}
fn feature_value(r: &mut Bits, bits: usize, sign: bool) -> Option<i16> {
    let n = r.get(bits)? as i16;
    Some(if sign && r.flag()? { -n } else { n })
}
fn signed(r: &mut Bits, n: usize) -> Option<i32> {
    let v = r.get(n)? as i32;
    Some(if r.flag()? { -v } else { v })
}
fn sync(r: &mut Bits) -> Option<()> {
    (r.get(24)? == 0x498342).then_some(())
}
fn format(r: &mut Bits, profile: usize) -> Option<Format> {
    let mut f = Format {
        depth: 8,
        sx: 1,
        sy: 1,
        ..Format::default()
    };
    if profile >= 2 {
        f.depth = 10 + 2 * r.get(1)?;
    }
    f.space = r.get(3)? as u8;
    if f.space == 7 {
        if profile & 1 == 0 {
            return None;
        }
        f.full = true;
        (f.sx, f.sy) = (0, 0);
        r.skip(1)?;
    } else {
        f.full = r.flag()?;
        if profile & 1 == 1 {
            (f.sx, f.sy) = (r.get(1)?, r.get(1)?);
            r.skip(1)?;
        }
    }
    Some(f)
}
impl Header {
    /// Read the header of a frame that is not a repetition. Values persisting
    /// between frames are changed in the decoder.
    pub fn parse(b: &[u8], d: &mut Decoder) -> Option<Self> {
        let mut r = Bits::new(b);
        let r = &mut r;
        if r.get(2)? != 2 {
            return None;
        }
        let profile = r.get(1)? + 2 * r.get(1)?;
        if profile == 3 && r.flag()? || r.flag()? {
            return None;
        }
        let mut h = Self {
            format: d.format,
            profile,
            ..Self::default()
        };
        h.key = !r.flag()?;
        h.show = r.flag()?;
        h.error_resilient = r.flag()?;

        let size = h.frame_type(r, d)?;
        h.dimensions(r, size)?;
        h.context(r, d)?;
        h.loop_filter(r, d)?;
        h.quantization(r, d)?;
        h.tiles(r)?;
        Some(h)
    }
    fn frame_type(&mut self, r: &mut Bits, d: &Decoder) -> Option<Option<(usize, usize)>> {
        let profile = self.profile;
        if self.key {
            sync(r)?;
            self.format = format(r, profile)?;
            self.refresh = 255;
            self.modes.intra = true;
        } else {
            self.modes.intra = !self.show && r.flag()?;
            if !self.error_resilient {
                self.reset = r.get(2)?;
            }
            if self.modes.intra {
                self.intra_refresh(r)?;
            } else {
                return self.references(r, d);
            }
        }
        Some(None)
    }
    fn intra_refresh(&mut self, r: &mut Bits) -> Option<()> {
        let profile = self.profile;
        sync(r)?;
        self.format = if profile > 0 {
            format(r, profile)?
        } else {
            Format {
                depth: 8,
                sx: 1,
                sy: 1,
                ..self.format
            }
        };
        self.refresh = r.get(8)? as u8;

        Some(())
    }
    fn references(&mut self, r: &mut Bits, d: &Decoder) -> Option<Option<(usize, usize)>> {
        self.refresh = r.get(8)? as u8;
        for i in 0..3 {
            self.refs[i] = r.get(3)?;
            self.bias[i + 1] = r.flag()?;
        }
        for i in self.refs {
            if r.flag()? {
                let f = d.refs[i].as_ref()?;

                return Some(Some((f.planes[0].w, f.planes[0].h)));
            }
        }
        Some(None)
    }
    fn dimensions(&mut self, r: &mut Bits, size: Option<(usize, usize)>) -> Option<()> {
        (self.width, self.height) = match size {
            Some(v) => v,
            None => (1 + r.get(16)?, 1 + r.get(16)?),
        };
        if self.width > 8192 || self.height > 8192 {
            return None;
        }
        self.cols = self.width.div_ceil(8);
        self.rows = self.height.div_ceil(8);
        // The size for display is only a hint.
        if r.flag()? {
            r.skip(32)?;
        }
        if !self.modes.intra {
            self.modes.hp = r.flag()?;
            self.modes.filter = if r.flag()? {
                4
            } else {
                [1, 0, 2, 3][r.get(2)?]
            };
            self.modes.compound_allowed =
                self.bias[1] != self.bias[2] || self.bias[1] != self.bias[3];
        }

        Some(())
    }
    fn context(&mut self, r: &mut Bits, d: &mut Decoder) -> Option<()> {
        self.parallel = true;
        if !self.error_resilient {
            self.keep = r.flag()?;
            self.parallel = r.flag()?;
        }
        self.context = r.get(2)?;
        self.independent = self.modes.intra || self.error_resilient;
        if self.independent {
            d.seg = Segments::default();
            d.lf_ref = [1, 0, -1, -1];
            d.lf_mode = [0; 2];
        }

        Some(())
    }
    fn loop_filter(&mut self, r: &mut Bits, d: &mut Decoder) -> Option<()> {
        let level = r.get(6)? as i32;
        self.filtered = level > 0;
        self.sharp = r.get(3)? as i32;
        self.level = level;
        let deltas = r.flag()?;
        self.deltas = deltas;
        self.new_deltas = deltas && r.flag()?;
        if self.new_deltas {
            for v in d.lf_ref.iter_mut().chain(&mut d.lf_mode) {
                if r.flag()? {
                    *v = signed(r, 6)?;
                }
            }
        }
        (self.lf_ref, self.lf_mode) = (d.lf_ref, d.lf_mode);

        Some(())
    }
    fn quantization(&mut self, r: &mut Bits, d: &mut Decoder) -> Option<()> {
        let q = r.get(8)? as i32;
        let mut delta = [0; 3];
        for v in &mut delta {
            if r.flag()? {
                *v = signed(r, 4)?;
            }
        }
        (self.q, self.delta_q) = (q, delta);
        self.modes.lossless = q == 0 && delta == [0; 3];
        d.seg.read(r)?;
        self.seg = d.seg.clone();
        let (dc, ac) = match self.format.depth {
            8 => (&DC, &AC),
            10 => (&DC10, &AC10),
            _ => (&DC12, &AC12),
        };
        for k in 0..8 {
            let base = self.seg.value(k, 0, q).clamp(0, 255);
            let at = |n: i32| (base + n).clamp(0, 255) as usize;
            self.steps[k] = [
                [dc[at(delta[0])], ac[at(0)]],
                [dc[at(delta[1])], ac[at(delta[2])]],
            ];

            self.segment_filter(k);
        }
        Some(())
    }
    fn segment_filter(&mut self, k: usize) {
        let level = self.level;
        let base = self.seg.value(k, 1, level).clamp(0, 63);
        let shift = level >> 5;
        for i in 0..4 {
            for j in 0..2 {
                let mut v = base;
                if self.deltas {
                    v += self.lf_ref[i] << shift;
                }
                if self.deltas && i > 0 {
                    v += self.lf_mode[j] << shift;
                }
                self.levels[k][i][j] = v.clamp(0, 63) as u8;
            }
        }
    }

    fn tiles(&mut self, r: &mut Bits) -> Option<()> {
        let wide = self.cols.div_ceil(8);
        while 64 << self.tile_cols < wide {
            self.tile_cols += 1;
        }
        while wide >> (self.tile_cols + 1) >= 4 && r.flag()? {
            self.tile_cols += 1;
        }
        if r.flag()? {
            self.tile_rows = 1 + r.get(1)?;
        }
        let len = r.get(16)?;
        let at = r.pos.div_ceil(8);
        self.compressed = at..at + len;

        (len > 0).then_some(())
    }
}
