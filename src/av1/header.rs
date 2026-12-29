//! Sequence and frame headers (sections 5.5 and 5.9 of the specification).
use super::Frame;
use crate::bits::Bits;
use std::sync::Arc;

pub const KEY: u8 = 0;
pub const INTER: u8 = 1;
pub const INTRA_ONLY: u8 = 2;
pub const SWITCH: u8 = 3;
pub const LAST: usize = 1;
pub const GOLDEN: usize = 4;
pub const BWDREF: usize = 5;
pub const ALTREF2: usize = 6;
pub const ALTREF: usize = 7;
/// Value of `Header::filter` when every block chooses its own.
pub const SWITCHABLE: u8 = 4;
/// Loop restoration types.
pub const NONE: u8 = 0;
pub const WIENER: u8 = 1;
pub const SELF_GUIDED: u8 = 2;
pub const SWITCHABLE_LR: u8 = 3;
/// Segment features.
pub const SEG_Q: usize = 0;
pub const SEG_LF: usize = 1;
pub const SEG_REF: usize = 5;
pub const SEG_SKIP: usize = 6;
pub const SEG_GLOBALMV: usize = 7;
const PREC: i32 = 16;

pub type Refs = [Option<Arc<Frame>>; 8];

#[derive(Clone, Default, PartialEq)]
pub struct Sequence {
    pub profile: usize,
    pub still: bool,
    pub reduced: bool,
    pub equal_interval: bool,
    /// Lengths of buffer delay, removal time and presentation time.
    pub model: Option<[usize; 3]>,
    /// Layers of every operating point and whether it has decoder model data.
    pub points: Vec<(usize, bool)>,
    pub size_bits: [usize; 2],
    pub width: usize,
    pub height: usize,
    /// Lengths of the frame id difference and the frame id.
    pub ids: Option<[usize; 2]>,
    pub sb128: bool,
    pub filter_intra: bool,
    pub intra_edge: bool,
    pub interintra: bool,
    pub masked: bool,
    pub warped: bool,
    pub dual_filter: bool,
    pub order_bits: usize,
    pub jnt_comp: bool,
    pub ref_mvs: bool,
    /// Forced values, or 2 when each frame chooses.
    pub screen: usize,
    pub integer_mv: usize,
    pub superres: bool,
    pub cdef: bool,
    pub restoration: bool,
    pub depth: usize,
    pub mono: bool,
    /// Primaries, transfer and matrix.
    pub color: Option<[u8; 3]>,
    pub full: bool,
    pub sx: usize,
    pub sy: usize,
    pub separate_uv: bool,
    pub grain: bool,
}
impl Sequence {
    pub fn parse(data: &[u8]) -> Option<Self> {
        let b = &mut Bits::new(data);
        let mut s = Self {
            profile: b.get(3)?,
            still: b.flag()?,
            reduced: b.flag()?,
            screen: 2,
            integer_mv: 2,
            sx: 1,
            sy: 1,
            ..Self::default()
        };
        if s.profile > 2 {
            return None;
        }
        if s.reduced {
            b.get(5)?;
            s.points.push((0, false));
        } else {
            if b.flag()? {
                b.get(32)?;
                b.get(32)?;
                s.equal_interval = b.flag()?;
                if s.equal_interval {
                    let mut n = 0;
                    while !b.flag()? {
                        n += 1;
                    }
                    if n < 32 {
                        b.get(n)?;
                    }
                }
                if b.flag()? {
                    let delay = b.get(5)? + 1;
                    b.get(32)?;
                    s.model = Some([delay, b.get(5)? + 1, b.get(5)? + 1]);
                }
            }
            let delay = b.flag()?;
            for _ in 0..=b.get(5)? {
                let layers = b.get(12)?;
                if b.get(5)? > 7 {
                    b.get(1)?;
                }
                let mut model = false;
                if let Some([n, ..]) = s.model {
                    model = b.flag()?;
                    if model {
                        b.get(n)?;
                        b.get(n)?;
                        b.get(1)?;
                    }
                }
                if delay && b.flag()? {
                    b.get(4)?;
                }
                s.points.push((layers, model));
            }
        }
        s.size_bits = [b.get(4)? + 1, b.get(4)? + 1];
        s.width = b.get(s.size_bits[0])? + 1;
        s.height = b.get(s.size_bits[1])? + 1;
        if !s.reduced && b.flag()? {
            let diff = b.get(4)? + 2;
            s.ids = Some([diff, diff + b.get(3)? + 1]);
        }
        s.sb128 = b.flag()?;
        s.filter_intra = b.flag()?;
        s.intra_edge = b.flag()?;
        if !s.reduced {
            s.interintra = b.flag()?;
            s.masked = b.flag()?;
            s.warped = b.flag()?;
            s.dual_filter = b.flag()?;
            let hints = b.flag()?;
            if hints {
                s.jnt_comp = b.flag()?;
                s.ref_mvs = b.flag()?;
            }
            if !b.flag()? {
                s.screen = b.get(1)?;
            }
            if s.screen > 0 && !b.flag()? {
                s.integer_mv = b.get(1)?;
            }
            if hints {
                s.order_bits = b.get(3)? + 1;
            }
        }
        s.superres = b.flag()?;
        s.cdef = b.flag()?;
        s.restoration = b.flag()?;
        // Colour configuration.
        let high = b.flag()?;
        s.depth = if s.profile == 2 && high && b.flag()? {
            12
        } else {
            8 + 2 * high as usize
        };
        s.mono = s.profile != 1 && b.flag()?;
        if b.flag()? {
            s.color = Some([b.get(8)? as u8, b.get(8)? as u8, b.get(8)? as u8]);
        }
        if s.mono {
            s.full = b.flag()?;
        } else {
            if s.color == Some([1, 13, 0]) {
                s.full = true;
                (s.sx, s.sy) = (0, 0);
            } else {
                s.full = b.flag()?;
                (s.sx, s.sy) = match (s.profile, s.depth) {
                    (0, _) => (1, 1),
                    (1, _) => (0, 0),
                    (_, 12) => {
                        let x = b.get(1)?;
                        (x, if x == 1 { b.get(1)? } else { 0 })
                    }
                    _ => (1, 0),
                };
                if s.sx + s.sy == 2 {
                    b.get(2)?;
                }
            }
            s.separate_uv = b.flag()?;
        }
        s.grain = b.flag()?;
        Some(s)
    }
    /// Signed distance between two order hints.
    pub fn distance(&self, a: usize, b: usize) -> i32 {
        if self.order_bits == 0 {
            return 0;
        }
        let m = 1 << (self.order_bits - 1);
        let d = a as i32 - b as i32;
        (d & (m - 1)) - (d & m)
    }
    pub fn planes(&self) -> usize {
        if self.mono { 1 } else { 3 }
    }
    /// Whether frames of the two sequences can predict each other.
    pub fn same_format(&self, o: &Self) -> bool {
        (self.depth, self.mono, self.sx, self.sy) == (o.depth, o.mono, o.sx, o.sy)
    }
}

/// Film grain parameters.
#[derive(Clone, Default)]
pub struct Grain {
    pub apply: bool,
    pub seed: u32,
    /// Scaling points of Y, Cb and Cr.
    pub points: [Vec<[u8; 2]>; 3],
    pub from_luma: bool,
    pub scaling_shift: u32,
    pub lag: usize,
    pub coeffs: [[i8; 25]; 3],
    pub coeff_shift: u32,
    pub scale_shift: u32,
    /// Chroma multiplier, luma multiplier and offset.
    pub mult: [[i32; 3]; 2],
    pub overlap: bool,
    pub clip: bool,
}

#[derive(Clone, Default)]
pub struct Header {
    pub show_existing: Option<usize>,
    pub kind: u8,
    pub intra: bool,
    pub show: bool,
    pub showable: bool,
    pub resilient: bool,
    pub disable_cdf_update: bool,
    pub screen: bool,
    pub integer_mv: bool,
    /// The same as it was sent.
    pub integer_sent: bool,
    pub id: usize,
    pub order: usize,
    pub primary: Option<usize>,
    pub refresh: usize,
    pub intrabc: bool,
    pub ref_idx: [usize; 7],
    /// Order hint every reference slot must have, when the stream says so.
    pub expected: Option<[usize; 8]>,
    /// Order hints of the references, indexed by reference name.
    pub hints: [usize; 8],
    /// Set for references that follow this frame in display order.
    pub sign_bias: [bool; 8],
    /// Coded width before super resolution.
    pub width: usize,
    pub upscaled: usize,
    pub height: usize,
    pub denom: usize,
    pub render: [usize; 2],
    pub mi_cols: usize,
    pub mi_rows: usize,
    pub high_precision: bool,
    pub filter: u8,
    pub motion_switchable: bool,
    pub ref_mvs: bool,
    pub frame_end_update: bool,
    pub tile_cols: Vec<usize>,
    pub tile_rows: Vec<usize>,
    pub tile_bits: usize,
    /// The tiles have equal sizes.
    pub tile_even: bool,
    pub context_tile: usize,
    pub tile_size_bytes: usize,
    pub q: usize,
    /// DC and AC offsets of every plane.
    pub delta_q: [[i32; 2]; 3],
    pub qm: Option<[usize; 3]>,
    pub seg_enabled: bool,
    pub seg_update_map: bool,
    pub seg_temporal: bool,
    /// The features are new.
    pub seg_data: bool,
    pub seg: [[Option<i16>; 8]; 8],
    pub seg_pre_skip: bool,
    pub last_segment: usize,
    pub delta_q_res: Option<usize>,
    pub delta_lf_res: Option<usize>,
    pub delta_lf_multi: bool,
    pub lossless: [bool; 8],
    pub all_coded_lossless: bool,
    pub lf_level: [usize; 4],
    pub lf_sharp: usize,
    pub lf_delta: bool,
    /// The changes of the level are new.
    pub lf_update: bool,
    pub lf_ref: [i8; 8],
    pub lf_mode: [i8; 2],
    pub cdef: bool,
    pub cdef_damping: i32,
    pub cdef_bits: usize,
    /// Primary and secondary strengths of luma and chroma.
    pub cdef_strength: [[[i32; 2]; 2]; 8],
    pub lr_type: [u8; 3],
    /// Base 2 logarithm of the restoration unit size.
    pub lr_shift: [usize; 3],
    pub tx_select: bool,
    pub reference_select: bool,
    pub skip_mode: Option<[usize; 2]>,
    pub warped: bool,
    pub reduced_tx: bool,
    /// Global motion type and parameters.
    pub gm: [(u8, [i32; 6]); 8],
    pub grain: Grain,
}
/// Largest width and height accepted, to bound the memory damaged headers can
/// ask for.
pub const MAX_SIZE: usize = 8192;
pub const IDENTITY: [i32; 6] = [0, 0, 1 << PREC, 0, 0, 1 << PREC];
const LF_REF: [i8; 8] = [1, 0, 0, 0, -1, 0, -1, -1];

/// Signed number of n bits.
fn su(b: &mut Bits, n: usize) -> Option<i32> {
    let v = b.get(n)? as i32;
    Some(v - ((v >> (n - 1)) << n))
}
/// Number below n coded with a nearly uniform length.
fn ns(b: &mut Bits, n: usize) -> Option<usize> {
    let w = n.checked_ilog2()? as usize + 1;
    let m = (1 << w) - n;
    let v = b.get(w - 1)?;
    Some(if v < m { v } else { (v << 1) - m + b.get(1)? })
}
fn log2(size: usize, target: usize) -> usize {
    (0..).find(|k| size << k >= target).unwrap()
}
fn delta_q(b: &mut Bits) -> Option<i32> {
    if b.flag()? { su(b, 7) } else { Some(0) }
}
pub fn inverse_recenter(r: i32, v: i32) -> i32 {
    if v > 2 * r {
        v
    } else if v & 1 != 0 {
        r - ((v + 1) >> 1)
    } else {
        r + (v >> 1)
    }
}
fn subexp(b: &mut Bits, n: i32, r: i32) -> Option<i32> {
    let (mut i, mut mk) = (0, 0);
    let v = loop {
        let bits = if i > 0 { 2 + i } else { 3 };
        let a = 1 << bits;
        if n <= mk + 3 * a {
            break ns(b, (n - mk) as usize)? as i32 + mk;
        }
        if !b.flag()? {
            break b.get(bits)? as i32 + mk;
        }
        i += 1;
        mk += a;
    };
    Some(if r << 1 <= n {
        inverse_recenter(r, v)
    } else {
        n - 1 - inverse_recenter(n - 1 - r, v)
    })
}

impl Header {
    /// Parse an uncompressed header; `layer` holds the temporal and spatial id.
    pub fn parse(b: &mut Bits, s: &Sequence, refs: &Refs, layer: [u8; 2]) -> Option<Self> {
        let mut h = Self {
            denom: 8,
            lf_ref: LF_REF,
            lf_delta: true,
            gm: [(0, IDENTITY); 8],
            cdef_damping: 3,
            frame_end_update: true,
            ..Self::default()
        };
        let time = |b: &mut Bits| match s.model {
            Some([_, _, n]) if !s.equal_interval => b.get(n).map(|_| ()),
            _ => Some(()),
        };
        if s.reduced {
            h.show = true;
            h.resilient = true;
        } else {
            if b.flag()? {
                h.show_existing = Some(b.get(3)?);
                return Some(h);
            }
            h.kind = b.get(2)? as u8;
            h.show = b.flag()?;
            if h.show {
                time(b)?;
                h.showable = h.kind != KEY;
            } else {
                h.showable = b.flag()?;
            }
            h.resilient = h.kind == SWITCH || h.kind == KEY && h.show || b.flag()?;
        }
        h.intra = h.kind == KEY || h.kind == INTRA_ONLY;
        let shown_key = h.kind == KEY && h.show;
        h.disable_cdf_update = b.flag()?;
        h.screen = if s.screen == 2 {
            b.flag()?
        } else {
            s.screen == 1
        };
        if h.screen {
            h.integer_mv = if s.integer_mv == 2 {
                b.flag()?
            } else {
                s.integer_mv == 1
            };
        }
        h.integer_sent = h.integer_mv;
        h.integer_mv |= h.intra;
        if let Some([_, n]) = s.ids {
            h.id = b.get(n)?;
        }
        let size_override = h.kind == SWITCH || !s.reduced && b.flag()?;
        h.order = b.get(s.order_bits)?;
        if !(h.intra || h.resilient) {
            h.primary = Some(b.get(3)?).filter(|&v| v != 7);
        }
        if let Some([_, n, _]) = s.model
            && b.flag()?
        {
            for &(layers, model) in &s.points {
                let inside =
                    layers == 0 || layers >> layer[0] & 1 != 0 && layers >> (layer[1] + 8) & 1 != 0;
                if model && inside {
                    b.get(n)?;
                }
            }
        }
        h.refresh = if h.kind == SWITCH || shown_key {
            255
        } else {
            b.get(8)?
        };
        let mut hints: [Option<usize>; 8] = std::array::from_fn(|i| {
            refs[i]
                .as_ref()
                .filter(|_| !shown_key)
                .map(|f| f.header.order)
        });
        if (!h.intra || h.refresh != 255) && h.resilient && s.order_bits > 0 {
            let mut expected = [0; 8];
            for (v, hint) in expected.iter_mut().zip(&mut hints) {
                *v = b.get(s.order_bits)?;
                *hint = Some(*v);
            }
            h.expected = Some(expected);
        }
        if h.intra {
            h.frame_size(b, s, size_override)?;
            h.render_size(b)?;
            if h.screen && h.upscaled == h.width {
                h.intrabc = b.flag()?;
            }
        } else {
            let short = s.order_bits > 0 && b.flag()?;
            if short {
                let known = hints.map(|v| v.unwrap_or(0));
                h.ref_idx = short_refs(s, &known, h.order, b.get(3)?, b.get(3)?);
            }
            for v in &mut h.ref_idx {
                if !short {
                    *v = b.get(3)?;
                }
                if let Some([n, _]) = s.ids {
                    b.get(n)?;
                }
            }
            let mut found = None;
            if size_override && !h.resilient {
                for &i in &h.ref_idx {
                    if b.flag()? {
                        found = Some(i);
                        break;
                    }
                }
            }
            if let Some(i) = found {
                let r = &refs[i].as_ref()?.header;
                h.width = r.upscaled;
                h.height = r.height;
                h.render = r.render;
                h.superres(b, s)?;
            } else {
                h.frame_size(b, s, size_override)?;
                h.render_size(b)?;
            }
            h.high_precision = !h.integer_mv && b.flag()?;
            h.filter = if b.flag()? {
                SWITCHABLE
            } else {
                b.get(2)? as u8
            };
            h.motion_switchable = b.flag()?;
            h.ref_mvs = !h.resilient && s.ref_mvs && b.flag()?;
            for (i, &r) in h.ref_idx.iter().enumerate() {
                let hint = hints[r]?;
                h.hints[i + 1] = hint;
                h.sign_bias[i + 1] = s.distance(hint, h.order) > 0;
            }
        }
        h.frame_end_update = !(s.reduced || h.disable_cdf_update || b.flag()?);
        let previous = match h.primary {
            Some(i) => {
                let p = &refs[h.ref_idx[i]].as_ref()?.header;
                h.lf_ref = p.lf_ref;
                h.lf_mode = p.lf_mode;
                h.seg = p.seg;
                p.gm
            }
            None => h.gm,
        };
        h.tiles(b, s)?;
        h.quantizer(b, s)?;
        h.segmentation(b)?;
        if h.q > 0 && b.flag()? {
            h.delta_q_res = Some(b.get(2)?);
            if !h.intrabc && b.flag()? {
                h.delta_lf_res = Some(b.get(2)?);
                h.delta_lf_multi = b.flag()?;
            }
        }
        for i in 0..8 {
            h.lossless[i] = h.segment_q(i, h.q) == 0 && h.delta_q == [[0; 2]; 3];
        }
        h.all_coded_lossless = h.lossless == [true; 8];
        h.loop_filter(b, s)?;
        h.enhancement(b, s)?;
        h.tx_select = !h.all_coded_lossless && b.flag()?;
        h.reference_select = !h.intra && b.flag()?;
        h.skip_mode_frames(s);
        if h.skip_mode.is_some() && !b.flag()? {
            h.skip_mode = None;
        }
        h.warped = !(h.intra || h.resilient || !s.warped) && b.flag()?;
        h.reduced_tx = b.flag()?;
        if !h.intra {
            h.global_motion(b, &previous)?;
        }
        if s.grain && (h.show || h.showable) {
            h.film_grain(b, s, refs)?;
        }
        Some(h)
    }
    fn frame_size(&mut self, b: &mut Bits, s: &Sequence, given: bool) -> Option<()> {
        (self.width, self.height) = (s.width, s.height);
        if given {
            self.width = b.get(s.size_bits[0])? + 1;
            self.height = b.get(s.size_bits[1])? + 1;
        }
        self.superres(b, s)
    }
    fn render_size(&mut self, b: &mut Bits) -> Option<()> {
        self.render = [self.upscaled, self.height];
        if b.flag()? {
            self.render = [b.get(16)? + 1, b.get(16)? + 1];
        }
        Some(())
    }
    fn superres(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        if s.superres && b.flag()? {
            self.denom = b.get(3)? + 9;
        }
        if self.width.max(self.height) > MAX_SIZE {
            return None;
        }
        self.upscaled = self.width;
        self.width = (self.upscaled * 8 + self.denom / 2) / self.denom;
        self.mi_cols = self.width.div_ceil(8) * 2;
        self.mi_rows = self.height.div_ceil(8) * 2;
        Some(())
    }
    fn tiles(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let shift = 4 + s.sb128 as usize;
        let cols = self.mi_cols.div_ceil(1 << shift);
        let rows = self.mi_rows.div_ceil(1 << shift);
        let widest = 4096 >> (shift + 2);
        let area = (4096 * 2304) >> (2 * (shift + 2));
        let min_cols = log2(widest, cols);
        let min_tiles = min_cols.max(log2(area, rows * cols));
        let mut bits = [0; 2];
        self.tile_even = b.flag()?;
        if self.tile_even {
            let mut grow = |mut k: usize, max: usize| {
                while k < max && b.flag()? {
                    k += 1;
                }
                Some(k)
            };
            bits[0] = grow(min_cols, log2(1, cols.min(64)))?;
            bits[1] = grow(min_tiles.saturating_sub(bits[0]), log2(1, rows.min(64)))?;
            let starts = |n: usize, k: usize| {
                let step = n.div_ceil(1 << k);
                (0..n).step_by(step).map(|v| v << shift).collect()
            };
            self.tile_cols = starts(cols, bits[0]);
            self.tile_rows = starts(rows, bits[1]);
        } else {
            let mut at = 0;
            let mut wide = 0;
            while at < cols {
                self.tile_cols.push(at << shift);
                let n = ns(b, (cols - at).min(widest))? + 1;
                wide = wide.max(n);
                at += n;
            }
            let area = if min_tiles > 0 {
                (rows * cols) >> (min_tiles + 1)
            } else {
                rows * cols
            };
            let tallest = (area / wide).max(1);
            at = 0;
            while at < rows {
                self.tile_rows.push(at << shift);
                at += ns(b, (rows - at).min(tallest))? + 1;
            }
            bits = [log2(1, self.tile_cols.len()), log2(1, self.tile_rows.len())];
        }
        if self.tile_cols.len() > 64 || self.tile_rows.len() > 64 {
            return None;
        }
        self.tile_cols.push(self.mi_cols);
        self.tile_rows.push(self.mi_rows);
        self.tile_bits = bits[0] + bits[1];
        if self.tile_bits > 0 {
            self.context_tile = b.get(self.tile_bits)?;
            self.tile_size_bytes = b.get(2)? + 1;
        }
        Some(())
    }
    fn quantizer(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        self.q = b.get(8)?;
        self.delta_q[0][0] = delta_q(b)?;
        if !s.mono {
            let separate = s.separate_uv && b.flag()?;
            self.delta_q[1] = [delta_q(b)?, delta_q(b)?];
            self.delta_q[2] = if separate {
                [delta_q(b)?, delta_q(b)?]
            } else {
                self.delta_q[1]
            };
        }
        if b.flag()? {
            let (y, u) = (b.get(4)?, b.get(4)?);
            self.qm = Some([y, u, if s.separate_uv { b.get(4)? } else { u }]);
        }
        Some(())
    }
    fn segmentation(&mut self, b: &mut Bits) -> Option<()> {
        self.seg_enabled = b.flag()?;
        if self.seg_enabled {
            let mut data = true;
            self.seg_update_map = true;
            if self.primary.is_some() {
                self.seg_update_map = b.flag()?;
                self.seg_temporal = self.seg_update_map && b.flag()?;
                data = b.flag()?;
            }
            self.seg_data = data;
            if data {
                for segment in &mut self.seg {
                    for (j, v) in segment.iter_mut().enumerate() {
                        *v = None;
                        if b.flag()? {
                            let value = match j {
                                0 => su(b, 9)?.clamp(-255, 255),
                                1..=4 => su(b, 7)?.clamp(-63, 63),
                                5 => b.get(3)? as i32,
                                _ => 0,
                            };
                            *v = Some(value as i16);
                        }
                    }
                }
            }
        } else {
            self.seg = Default::default();
        }
        for (i, segment) in self.seg.iter().enumerate() {
            for (j, v) in segment.iter().enumerate() {
                if v.is_some() {
                    self.last_segment = i;
                    self.seg_pre_skip |= j >= SEG_REF;
                }
            }
        }
        Some(())
    }
    /// Quantiser index of a segment given the frame or block index.
    pub fn segment_q(&self, segment: usize, base: usize) -> usize {
        match self.seg[segment][SEG_Q] {
            Some(v) => (base as i32 + v as i32).clamp(0, 255) as usize,
            None => base,
        }
    }
    fn loop_filter(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        if self.all_coded_lossless || self.intrabc {
            self.lf_ref = LF_REF;
            self.lf_mode = [0; 2];
            return Some(());
        }
        self.lf_level[0] = b.get(6)?;
        self.lf_level[1] = b.get(6)?;
        if !s.mono && self.lf_level[0] + self.lf_level[1] > 0 {
            self.lf_level[2] = b.get(6)?;
            self.lf_level[3] = b.get(6)?;
        }
        self.lf_sharp = b.get(3)?;
        self.lf_delta = b.flag()?;
        self.lf_update = self.lf_delta && b.flag()?;
        if self.lf_update {
            for v in self.lf_ref.iter_mut().chain(&mut self.lf_mode) {
                if b.flag()? {
                    *v = su(b, 7)? as i8;
                }
            }
        }
        Some(())
    }
    /// CDEF and loop restoration parameters.
    fn enhancement(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        self.cdef = !(self.all_coded_lossless || self.intrabc || !s.cdef);
        if self.cdef {
            self.cdef_damping = b.get(2)? as i32 + 3;
            self.cdef_bits = b.get(2)?;
            for strength in &mut self.cdef_strength[..1 << self.cdef_bits] {
                for v in &mut strength[..s.planes().min(2)] {
                    *v = [b.get(4)? as i32, b.get(2)? as i32];
                    v[1] += (v[1] == 3) as i32;
                }
            }
        }
        let all_lossless = self.all_coded_lossless && self.width == self.upscaled;
        if all_lossless || self.intrabc || !s.restoration {
            return Some(());
        }
        for v in &mut self.lr_type[..s.planes()] {
            *v = [NONE, SWITCHABLE_LR, WIENER, SELF_GUIDED][b.get(2)?];
        }
        if self.lr_type != [NONE; 3] {
            let mut shift = b.get(1)?;
            if s.sb128 {
                shift += 1;
            } else if shift > 0 {
                shift += b.get(1)?;
            }
            let chroma = self.lr_type[1..] != [NONE; 2] && s.sx + s.sy == 2;
            let less = if chroma { b.get(1)? } else { 0 };
            self.lr_shift = [6 + shift, 6 + shift - less, 6 + shift - less];
        }
        Some(())
    }
    fn skip_mode_frames(&mut self, s: &Sequence) {
        if self.intra || !self.reference_select || s.order_bits == 0 {
            return;
        }
        let mut forward: Option<(usize, usize)> = None;
        let mut backward: Option<(usize, usize)> = None;
        for (i, &hint) in self.hints.iter().enumerate().skip(1) {
            let d = s.distance(hint, self.order);
            if d < 0 && forward.is_none_or(|(_, v)| s.distance(hint, v) > 0) {
                forward = Some((i, hint));
            }
            if d > 0 && backward.is_none_or(|(_, v)| s.distance(hint, v) < 0) {
                backward = Some((i, hint));
            }
        }
        let Some((first, hint)) = forward else { return };
        if backward.is_none() {
            // Two forward references are used when nothing follows.
            for (i, &other) in self.hints.iter().enumerate().skip(1) {
                if s.distance(other, hint) < 0
                    && backward.is_none_or(|(_, v)| s.distance(other, v) > 0)
                {
                    backward = Some((i, other));
                }
            }
        }
        self.skip_mode = backward.map(|(i, _)| [first.min(i), first.max(i)]);
    }
    fn global_motion(&mut self, b: &mut Bits, previous: &[(u8, [i32; 6]); 8]) -> Option<()> {
        for (r, before) in previous.iter().enumerate().skip(1) {
            let kind = if !b.flag()? {
                0
            } else if b.flag()? {
                2
            } else if b.flag()? {
                1
            } else {
                3
            };
            let mut m = IDENTITY;
            let coarse = !self.high_precision as i32;
            let mut read = |i: usize| {
                let (abs, prec) = match (i < 2, kind) {
                    (true, 1) => (9 - coarse, 3 - coarse),
                    (true, _) => (12, 6),
                    _ => (12, 15),
                };
                let diff = PREC - prec;
                let one = (i % 3 == 2) as i32;
                let mx = 1 << abs;
                let r = (before.1[i] >> diff) - (one << prec);
                let v = subexp(b, 2 * mx + 1, r + mx)? - mx;
                Some((v << diff) + (one << PREC))
            };
            if kind >= 2 {
                m[2] = read(2)?;
                m[3] = read(3)?;
                (m[4], m[5]) = if kind == 3 {
                    (read(4)?, read(5)?)
                } else {
                    (-m[3], m[2])
                };
            }
            if kind >= 1 {
                m[0] = read(0)?;
                m[1] = read(1)?;
            }
            self.gm[r] = (kind, m);
        }
        Some(())
    }
    fn film_grain(&mut self, b: &mut Bits, s: &Sequence, refs: &Refs) -> Option<()> {
        if !b.flag()? {
            return Some(());
        }
        let seed = b.get(16)? as u32;
        if self.kind == INTER && !b.flag()? {
            let i = b.get(3)?;
            self.grain = refs[i].as_ref()?.header.grain.clone();
            self.grain.seed = seed;
            return Some(());
        }
        let g = &mut self.grain;
        g.apply = true;
        g.seed = seed;
        let points = |b: &mut Bits, max: usize| {
            let n = b.get(4)?;
            if n > max {
                return None;
            }
            (0..n)
                .map(|_| Some([b.get(8)? as u8, b.get(8)? as u8]))
                .collect::<Option<Vec<_>>>()
        };
        g.points[0] = points(b, 14)?;
        g.from_luma = !s.mono && b.flag()?;
        if !(s.mono || g.from_luma || s.sx + s.sy == 2 && g.points[0].is_empty()) {
            g.points[1] = points(b, 10)?;
            g.points[2] = points(b, 10)?;
        }
        g.scaling_shift = b.get(2)? as u32 + 8;
        g.lag = b.get(2)?;
        let n = 2 * g.lag * (g.lag + 1);
        let luma = !g.points[0].is_empty();
        for i in 0..3 {
            if !g.points[i].is_empty() || i > 0 && g.from_luma {
                for v in &mut g.coeffs[i][..n + (i > 0 && luma) as usize] {
                    *v = (b.get(8)? as i32 - 128) as i8;
                }
            }
        }
        g.coeff_shift = b.get(2)? as u32 + 6;
        g.scale_shift = b.get(2)? as u32;
        for i in 0..2 {
            if !g.points[i + 1].is_empty() {
                g.mult[i] = [b.get(8)? as i32, b.get(8)? as i32, b.get(9)? as i32];
            }
        }
        g.overlap = b.flag()?;
        g.clip = b.flag()?;
        Some(())
    }
}

/// Derive all references from the last and golden ones (section 7.8).
fn short_refs(
    s: &Sequence,
    hints: &[usize; 8],
    order: usize,
    last: usize,
    gold: usize,
) -> [usize; 7] {
    let shifted = hints.map(|v| s.distance(v, order));
    let mut used = [false; 8];
    let mut out = [None; 7];
    let mut set = |out: &mut [Option<usize>; 7], name: usize, i: Option<usize>| {
        if let Some(i) = i {
            out[name - 1] = Some(i);
            used[i] = true;
        }
        used
    };
    set(&mut out, LAST, Some(last));
    let mut taken = set(&mut out, GOLDEN, Some(gold));
    let latest = |taken: &[bool; 8], back: bool| {
        (0..8)
            .filter(|&i| !taken[i] && (shifted[i] >= 0) == back)
            .max_by_key(|&i| shifted[i])
    };
    let earliest = |taken: &[bool; 8]| {
        (0..8)
            .filter(|&i| !taken[i] && shifted[i] >= 0)
            .min_by_key(|&i| shifted[i])
    };
    taken = set(&mut out, ALTREF, latest(&taken, true));
    taken = set(&mut out, BWDREF, earliest(&taken));
    taken = set(&mut out, ALTREF2, earliest(&taken));
    for name in [2, 3, BWDREF, ALTREF2, ALTREF] {
        if out[name - 1].is_none() {
            taken = set(&mut out, name, latest(&taken, false));
        }
    }
    let first = (0..8).min_by_key(|&i| shifted[i]).unwrap();
    out.map(|v| v.unwrap_or(first))
}
