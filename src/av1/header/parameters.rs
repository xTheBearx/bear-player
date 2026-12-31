//! Frame quantization, segmentation, filtering and motion syntax.
use super::*;

impl Header {
    pub(super) fn quantizer(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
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
    pub(super) fn segmentation(&mut self, b: &mut Bits) -> Option<()> {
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
                self.segment_features(b)?;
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
    fn segment_features(&mut self, b: &mut Bits) -> Option<()> {
        for segment in &mut self.seg {
            for (j, v) in segment.iter_mut().enumerate() {
                *v = None;
                if !b.flag()? {
                    continue;
                }
                let value = match j {
                    0 => su(b, 9)?.clamp(-255, 255),
                    1..=4 => su(b, 7)?.clamp(-63, 63),
                    5 => b.get(3)? as i32,
                    _ => 0,
                };
                *v = Some(value as i16);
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
    pub(super) fn loop_filter(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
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
    pub(super) fn enhancement(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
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
        self.restoration(b, s)
    }
    fn restoration(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let all_lossless = self.all_coded_lossless && self.width == self.upscaled;
        if all_lossless || self.intrabc || !s.restoration {
            return Some(());
        }
        for v in &mut self.lr_type[..s.planes()] {
            *v = [NONE, SWITCHABLE_LR, WIENER, SELF_GUIDED][b.get(2)?];
        }
        if self.lr_type != [NONE; 3] {
            self.restoration_shift(b, s)?;
        }
        Some(())
    }
    fn restoration_shift(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let mut shift = b.get(1)?;
        if s.sb128 {
            shift += 1;
        } else if shift > 0 {
            shift += b.get(1)?;
        }
        let chroma = self.lr_type[1..] != [NONE; 2] && s.sx + s.sy == 2;
        let less = if chroma { b.get(1)? } else { 0 };
        self.lr_shift = [6 + shift, 6 + shift - less, 6 + shift - less];
        Some(())
    }

    fn second_forward(&self, s: &Sequence, hint: usize) -> Option<(usize, usize)> {
        let mut backward = None;
        // Two forward references are used when nothing follows.
        for (i, &other) in self.hints.iter().enumerate().skip(1) {
            if s.distance(other, hint) < 0 && backward.is_none_or(|(_, v)| s.distance(other, v) > 0)
            {
                backward = Some((i, other));
            }
        }
        backward
    }
    pub(super) fn skip_mode_frames(&mut self, s: &Sequence) {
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
            backward = self.second_forward(s, hint);
        }
        self.skip_mode = backward.map(|(i, _)| [first.min(i), first.max(i)]);
    }
    pub(super) fn global_motion(
        &mut self,
        b: &mut Bits,
        previous: &[(u8, [i32; 6]); 8],
    ) -> Option<()> {
        for (r, before) in previous.iter().enumerate().skip(1) {
            let kind = motion_type(b)?;
            let mut m = IDENTITY;
            let coarse = !self.high_precision as i32;
            let mut read = |i: usize| motion_component(b, (kind, coarse), i, before.1[i]);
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
    pub(super) fn film_grain(&mut self, b: &mut Bits, s: &Sequence, refs: &Refs) -> Option<()> {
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
        g.scaling_points(b, s)?;
        g.coefficients(b)
    }
}

impl Grain {
    fn scaling_points(&mut self, b: &mut Bits, s: &Sequence) -> Option<()> {
        let points = |b: &mut Bits, max: usize| {
            let n = b.get(4)?;
            if n > max {
                return None;
            }
            (0..n)
                .map(|_| Some([b.get(8)? as u8, b.get(8)? as u8]))
                .collect::<Option<Vec<_>>>()
        };
        self.points[0] = points(b, 14)?;
        self.from_luma = !s.mono && b.flag()?;
        if !(s.mono || self.from_luma || s.sx + s.sy == 2 && self.points[0].is_empty()) {
            self.points[1] = points(b, 10)?;
            self.points[2] = points(b, 10)?;
        }
        Some(())
    }
    fn coefficients(&mut self, b: &mut Bits) -> Option<()> {
        self.scaling_shift = b.get(2)? as u32 + 8;
        self.lag = b.get(2)?;
        let n = 2 * self.lag * (self.lag + 1);
        let luma = !self.points[0].is_empty();
        for i in 0..3 {
            if !self.points[i].is_empty() || i > 0 && self.from_luma {
                for v in &mut self.coeffs[i][..n + (i > 0 && luma) as usize] {
                    *v = (b.get(8)? as i32 - 128) as i8;
                }
            }
        }
        self.coeff_shift = b.get(2)? as u32 + 6;
        self.scale_shift = b.get(2)? as u32;
        for i in 0..2 {
            if !self.points[i + 1].is_empty() {
                self.mult[i] = [b.get(8)? as i32, b.get(8)? as i32, b.get(9)? as i32];
            }
        }
        self.overlap = b.flag()?;
        self.clip = b.flag()?;
        Some(())
    }
}

fn motion_type(b: &mut Bits) -> Option<u8> {
    let kind = if !b.flag()? {
        0
    } else if b.flag()? {
        2
    } else if b.flag()? {
        1
    } else {
        3
    };
    Some(kind)
}
fn motion_component(b: &mut Bits, (kind, coarse): (u8, i32), i: usize, before: i32) -> Option<i32> {
    let (abs, prec) = match (i < 2, kind) {
        (true, 1) => (9 - coarse, 3 - coarse),
        (true, _) => (12, 6),
        _ => (12, 15),
    };
    let diff = PREC - prec;
    let one = (i % 3 == 2) as i32;
    let mx = 1 << abs;
    let r = (before >> diff) - (one << prec);
    let v = subexp(b, 2 * mx + 1, r + mx)? - mx;
    Some((v << diff) + (one << PREC))
}
