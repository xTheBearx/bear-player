//! VA-API picture parameters and tile slices.
use super::*;

impl Task {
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
        write_deltas(b, h);
    }
    fn va_quantization(&self, b: &mut Bytes) {
        let h = &self.h;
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
    }
    fn va_filters(&self, b: &mut Bytes) {
        let h = &self.h;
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

    fn va_sequence(&self, b: &mut Bytes) {
        let s = &self.s;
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
    }
    fn va_references(&self, b: &mut Bytes, order: &Order) {
        let h = &self.h;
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
        self.features(b, false);
        b.skip(16);
        // No film grain.
        b.skip(176);
    }
    pub(super) fn va(&self, order: &Order) -> Vec<Buffer> {
        let mut b = Bytes::default();
        self.va_sequence(&mut b);
        self.va_references(&mut b, order);
        let [cols, rows] = self.tile_sizes();
        b.b(cols.len()).b(rows.len());
        for sizes in [&cols, &rows] {
            (0..63).for_each(|i| {
                b.w(sizes.get(i).map_or(0, |&v| v as i32 - 1));
            });
        }
        // The number of tiles counts for lists of tiles only.
        b.w(0);
        b.w(self.h.context_tile as i32).align(4);
        self.va_coding_parameters(&mut b);
        self.va_quantization(&mut b);
        self.va_filters(&mut b);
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
}
