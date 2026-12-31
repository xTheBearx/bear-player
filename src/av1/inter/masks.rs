//! Inter-intra and compound masks for the current prediction.
use super::*;

impl Paint<'_> {
    pub(super) fn build_mask(&mut self, a: Area, interintra: bool, post: u32) -> [usize; 2] {
        let (sx, sy) = a.sub(self.s);
        let b = &self.b;
        let t = &mut self.t.inter;
        if interintra && b.compound != Compound::Wedge {
            t.intra_weights(a, b.interintra);
            return [0, 0];
        }
        if a.plane == 0 {
            match b.compound {
                Compound::Wedge => t.wedge(a.w, b),
                Compound::Difference => {
                    let shift = self.s.depth as u32 - 8 + post;
                    let [p0, p1] = &t.pred;
                    difference(&mut t.mask, a.w, a.h, p0, p1, shift, b.mask_inverse);
                }
                _ => {}
            }
        }
        [sx, sy]
    }
}
impl Buffers {
    fn wedge(&mut self, w: usize, b: &super::super::block::Block) {
        let size = b.mi.size as usize;
        let m = &WEDGES[size][b.wedge_sign][b.wedge];
        for (o, m) in self.mask.chunks_mut(ROW).zip(m.chunks_exact(w)) {
            o[..w].copy_from_slice(m);
        }
    }
    fn intra_weights(&mut self, a: Area, mode: Option<u8>) {
        let (w, h) = (a.w, a.h);
        let scale = ROW / w.max(h);
        for (i, m) in self.mask.chunks_mut(ROW).take(h).enumerate() {
            for (j, m) in m[..w].iter_mut().enumerate() {
                *m = match mode {
                    Some(modes::V) => II_WEIGHTS[i * scale],
                    Some(modes::H) => II_WEIGHTS[j * scale],
                    Some(modes::SMOOTH) => II_WEIGHTS[i.min(j) * scale],
                    _ => 32,
                };
            }
        }
    }
}
