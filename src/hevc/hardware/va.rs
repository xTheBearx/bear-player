//! Pack VA picture and slice buffers in submission order.
use super::*;

impl Current {
    fn va_slices(&self, b: &mut Bytes, kept: &[Kept], out: &mut Vec<Buffer>) -> Option<()> {
        let (s, p) = (&*self.s, &*self.p);
        let last = self.tasks.len() - 1;
        let mut refs: &[Vec<Reference>; 2] = &[vec![], vec![]];
        for (i, t) in self.tasks.iter().enumerate() {
            let h = &t.h;
            if let Some(r) = &t.refs {
                refs = r
            }
            b.d(t.raw.len() as u32).d(0).d(0);
            b.d(t.start as u32).d(h.segment as u32);
            va_references(b, kept, h, refs)?;
            va_slice_flags(b, h, i == last);
            va_offsets(b, h, p);
            va_weights(b, h, s);
            b.b(if h.kind < 2 { 5 - h.merge } else { 0 }).align(2);
            // Entry points would need a buffer of their own.
            b.w(0).w(0).w(0).align(4).skip(8);
            out.push(Buffer::one(4, b.done(264)));
            out.push(Buffer::one(5, t.raw.clone()))
        }
        Some(())
    }
    pub(super) fn va(&self, kept: &[Kept]) -> Option<Vec<Buffer>> {
        let (s, p) = (&*self.s, &*self.p);
        let mut b = Bytes::default();
        b.d(self.pic.image.name());
        b.d(self.h.poc as u32).d(0).skip(16);
        va_kept(&mut b, kept);
        let pcm = pcm(s);
        va_format(&mut b, s, p, pcm);
        b.b(s.buffers - 1);
        b.b(s.depth[0] - 8).b(s.depth[1] - 8);
        b.b(pcm.depth[0] - 1).b(pcm.depth[1] - 1);
        b.b(s.min - 3).b(s.ctb - s.min);
        b.b(s.min_t - 2).b(s.max_t - s.min_t);
        b.b(pcm.min - 3).b(pcm.max - pcm.min);
        b.b(s.max_split[1]).b(s.max_split[0]);
        b.i(p.qp - 26).b(p.qdepth.unwrap_or(0));
        b.i(p.chroma[0]).i(p.chroma[1]).b(p.parallel - 2);
        write_tiles(&mut b, &self.tiles()?, false);
        self.va_settings(&mut b);
        let mut out = vec![Buffer::one(0, b.done(604))];
        if let Some(lists) = self.matrices(false) {
            out.push(Buffer::one(1, b.many(&lists).skip(16).done(1016)))
        }
        self.va_slices(&mut b, kept, &mut out)?;
        Some(out)
    }

    fn va_settings(&self, b: &mut Bytes) {
        let (s, p) = (&*self.s, &*self.p);
        b.d(pack(&[
            (p.lists as usize, 1),
            (s.long.is_some() as usize, 1),
            (s.temporal as usize, 1),
            (p.init as usize, 1),
            (p.output as usize, 1),
            (p.dependent as usize, 1),
            (p.offset as usize, 1),
            (s.sao as usize, 1),
            (p.override_filter as usize, 1),
            (p.disable as usize, 1),
            (p.extension as usize, 1),
            (self.intra() as usize, 1),
            (self.idr() as usize, 1),
            (self.intra() as usize, 1),
        ]));
        b.b(s.bits - 4).b(s.sets.len());
        b.b(s.long.as_ref().map_or(0, Vec::len));
        b.b(p.refs[0] - 1).b(p.refs[1] - 1);
        b.i(p.beta / 2).i(p.tc / 2).b(p.extra);
        b.d(self.h.set_bits as u32).skip(32);
    }
}
fn va_kept(b: &mut Bytes, kept: &[Kept]) {
    for i in 0..15 {
        match kept.get(i) {
            Some(k) => {
                let role = match k.role {
                    Role::Before => 16,
                    Role::After => 32,
                    Role::Long => 64,
                    Role::Later => 0,
                };
                let long = if k.long { 8 } else { 0 };
                b.d(k.pic.name()).d(k.pic.poc as u32).d(role | long)
            }
            None => b.d(u32::MAX).d(0).d(1),
        };
        b.skip(16);
    }
}
fn va_format(b: &mut Bytes, s: &Sequence, p: &Parameters, pcm: Pcm) {
    b.w(s.w as i32).w(s.h as i32);
    b.d(pack(&[
        (s.format, 2),
        (0, 1),
        (s.pcm.is_some() as usize, 1),
        (s.scaling.is_some() as usize, 1),
        (p.skip as usize, 1),
        (s.amp as usize, 1),
        (s.smoothing as usize, 1),
        (p.hide as usize, 1),
        (p.constrained as usize, 1),
        (p.qdepth.is_some() as usize, 1),
        (p.weight[0] as usize, 1),
        (p.weight[1] as usize, 1),
        (p.loss as usize, 1),
        (p.tiles.is_some() as usize, 1),
        (p.sync as usize, 1),
        (p.across as usize, 1),
        (p.tiles.as_ref().is_none_or(|t| t.across) as usize, 1),
        (pcm.unfiltered as usize, 1),
    ]));
}
fn va_references(
    b: &mut Bytes,
    kept: &[Kept],
    h: &Slice,
    refs: &[Vec<Reference>; 2],
) -> Option<()> {
    for (list, n) in refs.iter().zip(h.count) {
        // A lost picture is hidden better by the processor.
        let known = |r: &Reference| kept.iter().any(|k| Arc::ptr_eq(&k.pic, &r.pic));
        if h.kind < 2 && !list.iter().take(n).all(known) {
            return None;
        }
        for i in 0..15 {
            let at = list.get(i).and_then(|r| {
                let same = |k: &Kept| Arc::ptr_eq(&k.pic, &r.pic);
                kept.iter().position(same)
            });
            b.b(at.unwrap_or(255));
        }
    }
    Some(())
}
fn va_slice_flags(b: &mut Bytes, h: &Slice, last: bool) {
    b.align(4);
    let (list, index) = h.col.unwrap_or((0, 0));
    b.d(pack(&[
        (last as usize, 1),
        (h.dependent as usize, 1),
        (h.kind, 2),
        (0, 2),
        (h.sao[0] as usize, 1),
        (h.sao[1] as usize, 1),
        (h.mvd_zero as usize, 1),
        ((h.kind < 2 && h.init != 2 - h.kind) as usize, 1),
        (h.temporal as usize, 1),
        (h.disabled as usize, 1),
        ((list == 0) as usize, 1),
        (h.across as usize, 1),
    ]));
    b.b(if h.temporal { index } else { 255 });
    b.b(h.count[0].saturating_sub(1));
    b.b(h.count[1].saturating_sub(1));
}
fn va_offsets(b: &mut Bytes, h: &Slice, p: &Parameters) {
    b.i(h.qp - p.qp);
    b.i(h.chroma[0] - p.chroma[0]);
    b.i(h.chroma[1] - p.chroma[1]);
    b.i(h.beta / 2).i(h.tc / 2);
    b.b(h.denom[0]);
    b.i(if h.weighted {
        h.denom[1] as i32 - h.denom[0] as i32
    } else {
        0
    });
}
fn va_weights(b: &mut Bytes, h: &Slice, s: &Sequence) {
    let shift = s.depth[0] - 8;
    for w in &h.weights {
        let get = |i: usize, c: usize| {
            let unit = 1 << h.denom[c.min(1)];
            w.get(i)
                .map_or((0, 0), |w| (w[c].0 - unit, w[c].1 >> shift))
        };
        (0..15).for_each(|i| {
            b.i(get(i, 0).0);
        });
        (0..15).for_each(|i| {
            b.i(get(i, 0).1);
        });
        (0..30).for_each(|i| {
            b.i(get(i / 2, 1 + i % 2).0);
        });
        (0..30).for_each(|i| {
            b.i(get(i / 2, 1 + i % 2).1);
        })
    }
}
