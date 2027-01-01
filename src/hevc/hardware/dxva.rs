//! Pack DXVA picture parameters and reference lists.
use super::*;

impl Current {
    fn dxva_references(&self, b: &mut Bytes, kept: &[Kept]) -> Option<()> {
        let h = &self.tasks.first()?.h;
        b.d(h.poc as u32);
        for i in 0..15 {
            let entry = |k: &Kept| k.pic.name() as usize | (k.long as usize) << 7;
            b.b(kept.get(i).map_or(255, entry));
        }
        b.b(0);
        (0..15).for_each(|i| {
            b.d(kept.get(i).map_or(0, |k| k.pic.poc as u32));
        });
        for role in [Role::Before, Role::After, Role::Long] {
            // In the order of the reference picture set.
            let mut list: Vec<_> = (0..kept.len()).filter(|&i| kept[i].role == role).collect();
            let place = |i: &usize| {
                let poc = kept[*i].pic.poc;
                let named = |n: &Named| n.mask.map_or(poc, |k| poc & k) == n.poc;
                h.named.iter().position(named)
            };
            list.sort_by_key(place);
            if list.len() > 8 {
                return None;
            }
            (0..8).for_each(|i| {
                b.b(list.get(i).copied().unwrap_or(255));
            })
        }
        b.w(0).w(0).d(crate::hardware::report());
        Some(())
    }
    pub(super) fn dxva(&self, kept: &[Kept]) -> Option<Vec<Buffer>> {
        let (s, p, h) = (&*self.s, &*self.p, &self.tasks.first()?.h);
        let mut b = Bytes::default();
        self.dxva_format(&mut b, h);
        dxva_coding(&mut b, s, p);
        let uniform = p.tiles.as_ref().is_none_or(Tiles::uniform);
        self.dxva_picture(&mut b, uniform);
        b.i(p.chroma[0]).i(p.chroma[1]);
        write_tiles(&mut b, &self.tiles()?, uniform);
        b.b(p.qdepth.unwrap_or(0));
        b.i(p.beta / 2).i(p.tc / 2).b(p.parallel - 2);
        self.dxva_references(&mut b, kept)?;
        let mut out = vec![Buffer::one(0, b.done(232))];
        if let Some(lists) = self.matrices(true) {
            out.push(Buffer::one(4, lists))
        }
        let mut slices = Slices::default();
        for t in &self.tasks {
            slices.push(&[0, 0, 1], &t.raw)
        }
        out.extend(slices.done());
        Some(out)
    }

    fn dxva_format(&self, b: &mut Bytes, h: &Slice) {
        let (s, p) = (&*self.s, &*self.p);
        b.w((s.w >> s.min) as i32).w((s.h >> s.min) as i32);
        b.w(pack(&[
            (s.format, 2),
            (0, 1),
            (s.depth[0] - 8, 3),
            (s.depth[1] - 8, 3),
            (s.bits - 4, 4),
        ]) as i32);
        b.b(self.pic.image.name() as usize);
        b.b(s.buffers - 1);
        b.b(s.min - 3).b(s.ctb - s.min);
        b.b(s.min_t - 2).b(s.max_t - s.min_t);
        b.b(s.max_split[0]).b(s.max_split[1]);
        b.b(s.sets.len()).b(s.long.as_ref().map_or(0, Vec::len));
        b.b(p.refs[0] - 1).b(p.refs[1] - 1);
        b.i(p.qp - 26).b(h.set_base).w(h.set_bits as i32).w(0);
    }
    fn dxva_picture(&self, b: &mut Bytes, uniform: bool) {
        let p = &self.p;
        b.d(pack(&[
            (p.constrained as usize, 1),
            (p.skip as usize, 1),
            (p.qdepth.is_some() as usize, 1),
            (p.offset as usize, 1),
            (p.weight[0] as usize, 1),
            (p.weight[1] as usize, 1),
            (p.loss as usize, 1),
            (p.tiles.is_some() as usize, 1),
            (p.sync as usize, 1),
            (uniform as usize, 1),
            (p.tiles.as_ref().is_some_and(|t| t.across) as usize, 1),
            (p.across as usize, 1),
            (p.override_filter as usize, 1),
            (p.disable as usize, 1),
            (p.lists as usize, 1),
            (p.extension as usize, 1),
            (self.intra() as usize, 1),
            (self.idr() as usize, 1),
            (self.intra() as usize, 1),
        ]));
    }
}
fn dxva_coding(b: &mut Bytes, s: &Sequence, p: &Parameters) {
    let pcm = pcm(s);
    b.d(pack(&[
        (s.scaling.is_some() as usize, 1),
        (s.amp as usize, 1),
        (s.sao as usize, 1),
        (s.pcm.is_some() as usize, 1),
        (pcm.depth[0] - 1, 4),
        (pcm.depth[1] - 1, 4),
        (pcm.min - 3, 2),
        (pcm.max - pcm.min, 2),
        (pcm.unfiltered as usize, 1),
        (s.long.is_some() as usize, 1),
        (s.temporal as usize, 1),
        (s.smoothing as usize, 1),
        (p.dependent as usize, 1),
        (p.output as usize, 1),
        (p.extra, 3),
        (p.hide as usize, 1),
        (p.init as usize, 1),
    ]));
}
