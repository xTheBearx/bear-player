// Description of frames for decoding by a graphics card. Film grain is added
// afterwards by the program.
use super::*;
use crate::hardware::{Api, Buffer, Bytes, Format, Session, Shape, Surface, deliver, pack};

/// What a card needs of a frame besides the work itself.
pub(super) struct Order {
    pub frame: Arc<Frame>,
    /// All kept frames, before this one takes the place of some.
    pub refs: Refs,
}
impl Frame {
    fn name(&self) -> u32 {
        self.surface.get().map_or(u32::MAX, Surface::name)
    }
}
impl Decoder {
    /// Have a card decode the frames of a temporal unit.
    pub(super) fn send(
        &mut self,
        card: &Session,
        m: &mut Media,
        data: &[u8],
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let Some((f, grain)) = self.frames(data, &mut |task| task.send(card))? else {
            self.hidden = true;
            return Some(Ticket::known(Shot::default()));
        };
        let (w, h) = (f.planes[0].w, f.planes[0].h);
        let mut m = m.surface_target((w, h));
        let surface = f.surface.get()?.clone();
        let (signal, chroma) = signal(&m, &f.sequence);
        let offer = m.offer((w, h), signal, !grain.apply);
        let request = (wanted, Shot::default(), offer);
        deliver(surface, crew, request, move |sheet| {
            let s = &f.sequence;
            if grain.apply {
                let mut planes = sheet.planes(w, h);
                grain::apply(&grain, s, &mut planes, w, h);
                planar::show(&mut m, &planes, s.depth, chroma, signal)?
            } else {
                sheet.show(&mut m, (w, h), signal)?
            }
            Some(m)
        })
    }
}
impl Task {
    fn send(mut self, card: &Session) -> Option<()> {
        let order = self.order.take();
        let (s, h) = (&*self.s, &self.h);
        let mut order = order?;
        if s.profile != 0 || s.mono || (s.sx, s.sy) != (1, 1) {
            return None;
        }
        let target = card.surface(Shape {
            format: Format::Av1,
            // Room for all sizes, which spatial layers use in turn.
            w: s.width.max(h.upscaled),
            h: s.height.max(h.height),
            depth: s.depth,
            kept: 9,
        })?;
        let known = |f: &Arc<Frame>| f.surface.get().is_some_and(|s| card.owns(s));
        if !self.refs.iter().flatten().all(known) {
            return None;
        }
        // Later pictures could use these, but not with this decoder.
        for r in &mut order.refs {
            r.take_if(|f| !known(f));
        }
        order.frame.surface.set(target.clone()).ok()?;
        target.submit(&match card.api() {
            Api::Va => self.va(&order),
            Api::Dxva => self.dxva(&order),
        })
    }
    /// Widths and heights of the tiles in superblocks.
    fn tile_sizes(&self) -> [Vec<usize>; 2] {
        let shift = 4 + self.s.sb128 as usize;
        [&self.h.tile_cols, &self.h.tile_rows].map(|v| {
            let size = |v: &[usize]| (v[1] - v[0]).div_ceil(1 << shift);
            v.windows(2).map(size).collect()
        })
    }
    /// The tiles one after the other, and the position of each.
    fn tile_data(&self) -> (Vec<u8>, Vec<usize>) {
        let mut data = vec![];
        let place = |t: &Vec<u8>| {
            let at = data.len();
            data.extend(t);
            at
        };
        let places = self.tiles.iter().map(place).collect();
        (data, places)
    }
    /// Zero for only the smallest transforms, one for the largest, two if the
    /// blocks tell.
    fn transforms(&self) -> usize {
        match (self.h.all_coded_lossless, self.h.tx_select) {
            (true, _) => 0,
            (_, false) => 1,
            _ => 2,
        }
    }
    /// Strengths of the directional filter as they were sent.
    fn strengths(&self, plane: usize) -> [[usize; 2]; 8] {
        self.h.cdef_strength.map(|s| {
            let [first, second] = s[plane];
            [first as usize, second.min(3) as usize]
        })
    }
    fn warps(&self) -> impl Iterator<Item = (usize, &[i32; 6], bool)> {
        self.h.gm[1..].iter().map(|(kind, m)| {
            let bad = *kind > 1 && warp::shear(m).is_none();
            (*kind as usize, m, bad)
        })
    }
    fn va_coding_parameters(&self, b: &mut Bytes) {
        let h = &self.h;
        b.d(pack(&[
            (h.kind as usize, 2),
            (h.show as usize, 1),
            (h.showable as usize, 1),
            (h.resilient as usize, 1),
            (h.disable_cdf_update as usize, 1),
            (h.screen as usize, 1),
            (h.integer_sent as usize, 1),
            (h.intrabc as usize, 1),
            ((h.denom != 8) as usize, 1),
            (h.high_precision as usize, 1),
            (h.motion_switchable as usize, 1),
            (h.ref_mvs as usize, 1),
            (!h.frame_end_update as usize, 1),
            (h.tile_even as usize, 1),
            (h.warped as usize, 1),
        ]));
        b.b(h.denom).b(h.filter as usize);
        h.lf_level.iter().for_each(|&v| {
            b.b(v);
        });
        b.b(h.lf_sharp | (h.lf_delta as usize) << 3 | (h.lf_update as usize) << 4);
        h.lf_ref.iter().for_each(|&v| {
            b.i(v as i32);
        });
        h.lf_mode.iter().for_each(|&v| {
            b.i(v as i32);
        });
        b.b(h.q).i(h.delta_q[0][0]);
        for v in h.delta_q[1].iter().chain(&h.delta_q[2]) {
            b.i(*v);
        }
        b.align(2);
        let qm = h.qm.unwrap_or_default();
        b.w(pack(&[
            (h.qm.is_some() as usize, 1),
            (qm[0], 4),
            (qm[1], 4),
            (qm[2], 4),
        ]) as i32);
        b.align(4).d(pack(&[
            (h.delta_q_res.is_some() as usize, 1),
            (h.delta_q_res.unwrap_or(0), 2),
            (h.delta_lf_res.is_some() as usize, 1),
            (h.delta_lf_res.unwrap_or(0), 2),
            (h.delta_lf_multi as usize, 1),
            (self.transforms(), 2),
            (h.reference_select as usize, 1),
            (h.reduced_tx as usize, 1),
            (h.skip_mode.is_some() as usize, 1),
        ]));
        b.b(h.cdef_damping as usize - 3).b(h.cdef_bits);
        for plane in 0..2 {
            for [first, second] in self.strengths(plane) {
                b.b(first << 2 | second);
            }
        }
        let unit = h.lr_shift[0].max(6) - 6;
        b.w(pack(&[
            (h.lr_type[0] as usize, 2),
            (h.lr_type[1] as usize, 2),
            (h.lr_type[2] as usize, 2),
            (unit, 2),
            (h.lr_shift[0] - h.lr_shift[1], 1),
        ]) as i32);
        b.align(4);
        for (kind, m, bad) in self.warps() {
            b.d(kind as u32);
            m.iter().for_each(|&v| {
                b.d(v as u32);
            });
            b.skip(8).b(bad as usize).align(4).skip(16);
        }
        b.skip(32).align(8);
    }
    fn va(&self, order: &Order) -> Vec<Buffer> {
        let (s, h) = (&*self.s, &self.h);
        let mut b = Bytes::default();
        b.b(s.profile).b(s.order_bits.saturating_sub(1));
        b.b((s.depth - 8) / 2);
        b.b(s.color.map_or(2, |c| c[2] as usize));
        b.d(pack(&[
            (s.still as usize, 1),
            (s.sb128 as usize, 1),
            (s.filter_intra as usize, 1),
            (s.intra_edge as usize, 1),
            (s.interintra as usize, 1),
            (s.masked as usize, 1),
            (s.dual_filter as usize, 1),
            ((s.order_bits > 0) as usize, 1),
            (s.jnt_comp as usize, 1),
            (s.cdef as usize, 1),
            (s.mono as usize, 1),
            (s.full as usize, 1),
            (s.sx, 1),
            (s.sy, 1),
        ]));
        b.d(order.frame.name()).d(order.frame.name());
        b.b(0).align(8).skip(8);
        b.w(h.upscaled as i32 - 1).w(h.height as i32 - 1).w(0).w(0);
        for f in &order.refs {
            b.d(f.as_ref().map_or(u32::MAX, |f| f.name()));
        }
        h.ref_idx.iter().for_each(|&i| {
            b.b(i);
        });
        b.b(h.primary.unwrap_or(7)).b(h.order).align(4);
        // Segments.
        b.d(pack(&[
            (h.seg_enabled as usize, 1),
            (h.seg_update_map as usize, 1),
            (h.seg_temporal as usize, 1),
            (h.seg_data as usize, 1),
        ]));
        self.features(&mut b, false);
        b.skip(16);
        // No film grain.
        b.skip(176);
        let [cols, rows] = self.tile_sizes();
        b.b(cols.len()).b(rows.len());
        for sizes in [&cols, &rows] {
            (0..63).for_each(|i| {
                b.w(sizes.get(i).map_or(0, |&v| v as i32 - 1));
            });
        }
        // The number of tiles counts for lists of tiles only.
        b.w(0);
        b.w(h.context_tile as i32).align(4);
        self.va_coding_parameters(&mut b);
        let picture = b.done(1160);
        let mut out = vec![Buffer::one(0, picture)];
        for (i, t) in self.tiles.iter().enumerate() {
            b.d(t.len() as u32).d(0).d(0);
            b.w((i / cols.len()) as i32).w((i % cols.len()) as i32);
            // As if one group held all tiles.
            b.w(0).w(self.tiles.len() as i32 - 1);
            out.push(Buffer::one(4, b.skip(20).done(40)));
            out.push(Buffer::one(5, t.clone()))
        }
        out
    }
    /// Values and presence of the features of all segments.
    fn features(&self, b: &mut Bytes, first: bool) {
        let masks = |b: &mut Bytes| {
            for s in &self.h.seg {
                b.b((0..8).fold(0, |m, i| m | (s[i].is_some() as usize) << i));
            }
        };
        if first {
            masks(b)
        }
        for v in self.h.seg.iter().flatten() {
            b.w(v.unwrap_or(0) as i32);
        }
        if !first {
            masks(b)
        }
    }
    fn dxva_filters_and_segments(&self, b: &mut Bytes) {
        let h = &self.h;
        h.lf_level.iter().for_each(|&v| {
            b.b(v);
        });
        b.b(h.lf_sharp).b(pack(&[
            (h.lf_delta as usize, 1),
            (h.lf_update as usize, 1),
            (h.delta_lf_multi as usize, 1),
            (h.delta_lf_res.is_some() as usize, 1),
        ]) as usize);
        h.lf_ref.iter().for_each(|&v| {
            b.i(v as i32);
        });
        h.lf_mode.iter().for_each(|&v| {
            b.i(v as i32);
        });
        b.b(h.delta_lf_res.unwrap_or(0));
        h.lr_type.iter().for_each(|&v| {
            b.b(v as usize);
        });
        let restored = h.lr_type != [header::NONE; 3];
        for shift in h.lr_shift {
            b.w(if restored { shift as i32 } else { 8 });
        }
        b.w(0);
        b.b(h.delta_q_res.is_some() as usize | h.delta_q_res.unwrap_or(0) << 1);
        let [y, u, v] = h.delta_q;
        b.b(h.q).i(y[0]).i(u[0]).i(v[0]).i(u[1]).i(v[1]);
        (h.qm.unwrap_or([255; 3]).iter()).for_each(|&v| {
            b.b(v);
        });
        b.w(0);
        b.b((h.cdef_damping as usize - 3) | h.cdef_bits << 2);
        for plane in 0..2 {
            for [first, second] in self.strengths(plane) {
                b.b(first | second << 6);
            }
        }
        b.b(h.filter as usize);
        b.b(pack(&[
            (h.seg_enabled as usize, 1),
            (h.seg_update_map as usize, 1),
            (h.seg_data as usize, 1),
            (h.seg_temporal as usize, 1),
        ]) as usize);
        b.skip(3);
        self.features(b, true);
    }
    fn dxva(&self, order: &Order) -> Vec<Buffer> {
        let (s, h) = (&*self.s, &self.h);
        let mut b = Bytes::default();
        b.d(h.upscaled as u32).d(h.height as u32);
        b.d(s.width as u32).d(s.height as u32);
        b.b(order.frame.name() as usize).b(h.denom);
        b.b(s.depth).b(s.profile);
        let [cols, rows] = self.tile_sizes();
        b.b(cols.len()).b(rows.len()).w(h.context_tile as i32);
        for sizes in [&cols, &rows] {
            (0..64).for_each(|i| {
                b.w(sizes.get(i).map_or(0, |&v| v as i32));
            });
        }
        b.d(pack(&[
            (s.sb128 as usize, 1),
            (s.intra_edge as usize, 1),
            (s.interintra as usize, 1),
            (s.masked as usize, 1),
            (h.warped as usize, 1),
            (s.dual_filter as usize, 1),
            (s.jnt_comp as usize, 1),
            (h.screen as usize, 1),
            ((h.integer_sent || h.intra) as usize, 1),
            (s.cdef as usize, 1),
            (s.restoration as usize, 1),
            (0, 1),
            (h.intrabc as usize, 1),
            (h.high_precision as usize, 1),
            (h.motion_switchable as usize, 1),
            (s.filter_intra as usize, 1),
            (!h.frame_end_update as usize, 1),
            (h.disable_cdf_update as usize, 1),
            (h.reference_select as usize, 1),
            (h.skip_mode.is_some() as usize, 1),
            (h.reduced_tx as usize, 1),
            ((h.denom != 8) as usize, 1),
            (self.transforms(), 2),
            (h.ref_mvs as usize, 1),
            (s.ref_mvs as usize, 1),
            (1, 1),
        ]));
        b.b(pack(&[
            (h.kind as usize, 2),
            (h.show as usize, 1),
            (h.showable as usize, 1),
            (s.sx, 1),
            (s.sy, 1),
            (s.mono as usize, 1),
        ]) as usize);
        b.b(h.primary.unwrap_or(7)).b(h.order).b(s.order_bits);
        for (i, (kind, m, bad)) in self.warps().enumerate() {
            let f = self.refs[i].as_ref();
            b.d(f.map_or(0, |f| f.header.upscaled as u32));
            b.d(f.map_or(0, |f| f.header.height as u32));
            m.iter().for_each(|&v| {
                b.d(v as u32);
            });
            b.b(bad as usize | kind << 1);
            // The place among the kept frames, not that of the picture.
            b.b(f.map_or(255, |_| h.ref_idx[i])).w(0);
        }
        for f in &order.refs {
            b.b(f.as_ref().map_or(255, |f| f.name() as usize));
        }
        self.dxva_filters_and_segments(&mut b);
        // No film grain.
        b.skip(158).d(0).d(crate::hardware::report());
        let picture = b.done(912);
        let (mut data, places) = self.tile_data();
        for (i, (t, at)) in self.tiles.iter().zip(places).enumerate() {
            b.d(at as u32).d(t.len() as u32);
            b.w((i / cols.len()) as i32).w((i % cols.len()) as i32);
            b.w(0).b(255).b(0);
        }
        data.resize(data.len().next_multiple_of(128), 0);
        vec![
            Buffer::one(0, picture),
            Buffer {
                kind: 5,
                count: self.tiles.len(),
                data: b.done(16 * self.tiles.len()),
            },
            Buffer::one(6, data),
        ]
    }
}
