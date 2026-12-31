//! DirectX picture parameters and tile descriptors.
use super::*;

impl Task {
    fn dxva_filter(&self, b: &mut Bytes) {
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
        write_deltas(b, h);
        b.b(h.delta_lf_res.unwrap_or(0));
        h.lr_type.iter().for_each(|&v| {
            b.b(v as usize);
        });
        let restored = h.lr_type != [header::NONE; 3];
        for shift in h.lr_shift {
            b.w(if restored { shift as i32 } else { 8 });
        }
        b.w(0);
    }
    fn dxva_quantization(&self, b: &mut Bytes) {
        let h = &self.h;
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

    fn dxva_dimensions(&self, b: &mut Bytes, order: &Order) -> usize {
        let (s, h) = (&*self.s, &self.h);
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
        cols.len()
    }
    fn dxva_flags(s: &Sequence, h: &Header, transforms: usize) -> u32 {
        pack(&[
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
            (transforms, 2),
            (h.ref_mvs as usize, 1),
            (s.ref_mvs as usize, 1),
            (1, 1),
        ])
    }
    fn dxva_references(&self, b: &mut Bytes, order: &Order) {
        let (s, h) = (&*self.s, &self.h);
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
    }
    pub(super) fn dxva(&self, order: &Order) -> Vec<Buffer> {
        let mut b = Bytes::default();
        let cols = self.dxva_dimensions(&mut b, order);
        b.d(Self::dxva_flags(&self.s, &self.h, self.transforms()));
        self.dxva_references(&mut b, order);
        self.dxva_filter(&mut b);
        self.dxva_quantization(&mut b);
        // No film grain.
        b.skip(158).d(0).d(crate::hardware::report());
        let picture = b.done(912);
        let (mut data, places) = self.tile_data();
        for (i, (t, at)) in self.tiles.iter().zip(places).enumerate() {
            b.d(at as u32).d(t.len() as u32);
            b.w((i / cols) as i32).w((i % cols) as i32);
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
