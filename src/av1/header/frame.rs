//! Uncompressed frame header, prediction references and tile geometry.
use super::*;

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

        if !s.reduced && b.flag()? {
            h.show_existing = Some(b.get(3)?);
            return Some(h);
        }
        h.presentation(b, s)?;
        h.coding_tools(b, s)?;
        let size_override = h.kind == SWITCH || !s.reduced && b.flag()?;
        h.order = b.get(s.order_bits)?;
        if !(h.intra || h.resilient) {
            h.primary = Some(b.get(3)?).filter(|&v| v != 7);
        }

        Self::removal_times(b, s, layer)?;
        let hints = h.refresh_hints(b, s, refs)?;
        if h.intra {
            h.frame_size(b, s, size_override)?;
            h.render_size(b)?;
            if h.screen && h.upscaled == h.width {
                h.intrabc = b.flag()?;
            }
        } else {
            h.inter_prediction(b, s, refs, hints, size_override)?;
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

        h.quantization(b, s)?;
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

    fn presentation(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let time = |b: &mut Bits| match s.model {
            Some([_, _, n]) if !s.equal_interval => b.get(n).map(|_| ()),
            _ => Some(()),
        };
        if s.reduced {
            self.show = true;
            self.resilient = true;
        } else {
            self.kind = b.get(2)? as u8;
            self.show = b.flag()?;
            if self.show {
                time(b)?;
                self.showable = self.kind != KEY;
            } else {
                self.showable = b.flag()?;
            }
            self.resilient = self.kind == SWITCH || self.kind == KEY && self.show || b.flag()?;
        }
        self.intra = self.kind == KEY || self.kind == INTRA_ONLY;

        Some(())
    }
    fn coding_tools(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        self.disable_cdf_update = b.flag()?;
        self.screen = if s.screen == 2 {
            b.flag()?
        } else {
            s.screen == 1
        };
        if self.screen {
            self.integer_mv = if s.integer_mv == 2 {
                b.flag()?
            } else {
                s.integer_mv == 1
            };
        }
        self.integer_sent = self.integer_mv;
        self.integer_mv |= self.intra;
        if let Some([_, n]) = s.ids {
            self.id = b.get(n)?;
        }
        Some(())
    }

    fn removal_times(b: &mut Bits, s: &Sequence, layer: [u8; 2]) -> Option<()> {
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

        Some(())
    }
    fn refresh_hints(
        &mut self,
        b: &mut Bits,
        s: &Sequence,
        refs: &Refs,
    ) -> Option<[Option<usize>; 8]> {
        let shown_key = self.kind == KEY && self.show;
        self.refresh = if self.kind == SWITCH || shown_key {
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
        if (!self.intra || self.refresh != 255) && self.resilient && s.order_bits > 0 {
            let mut expected = [0; 8];
            for (v, hint) in expected.iter_mut().zip(&mut hints) {
                *v = b.get(s.order_bits)?;
                *hint = Some(*v);
            }
            self.expected = Some(expected);
        }

        Some(hints)
    }
    fn inter_prediction(
        &mut self,
        b: &mut Bits,
        s: &Sequence,
        refs: &Refs,
        hints: [Option<usize>; 8],
        size_override: bool,
    ) -> Option<()> {
        let short = s.order_bits > 0 && b.flag()?;
        if short {
            let known = hints.map(|v| v.unwrap_or(0));
            self.ref_idx = short_refs(s, &known, self.order, b.get(3)?, b.get(3)?);
        }
        for v in &mut self.ref_idx {
            if !short {
                *v = b.get(3)?;
            }
            if let Some([n, _]) = s.ids {
                b.get(n)?;
            }
        }
        let mut found = None;
        if size_override && !self.resilient {
            for &i in &self.ref_idx {
                if b.flag()? {
                    found = Some(i);
                    break;
                }
            }
        }
        if let Some(i) = found {
            let r = &refs[i].as_ref()?.header;
            self.width = r.upscaled;
            self.height = r.height;
            self.render = r.render;
            self.superres(b, s)?;
        } else {
            self.frame_size(b, s, size_override)?;
            self.render_size(b)?;
        }
        self.high_precision = !self.integer_mv && b.flag()?;
        self.filter = if b.flag()? {
            SWITCHABLE
        } else {
            b.get(2)? as u8
        };
        self.motion_switchable = b.flag()?;
        self.ref_mvs = !self.resilient && s.ref_mvs && b.flag()?;
        for (i, &r) in self.ref_idx.iter().enumerate() {
            let hint = hints[r]?;
            self.hints[i + 1] = hint;
            self.sign_bias[i + 1] = s.distance(hint, self.order) > 0;
        }
        Some(())
    }
    fn quantization(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        self.quantizer(b, s)?;
        self.segmentation(b)?;
        if self.q > 0 && b.flag()? {
            self.delta_q_res = Some(b.get(2)?);
            if !self.intrabc && b.flag()? {
                self.delta_lf_res = Some(b.get(2)?);
                self.delta_lf_multi = b.flag()?;
            }
        }
        for i in 0..8 {
            self.lossless[i] = self.segment_q(i, self.q) == 0 && self.delta_q == [[0; 2]; 3];
        }
        self.all_coded_lossless = self.lossless == [true; 8];
        Some(())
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
