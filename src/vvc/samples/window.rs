//! Bounded reference reads with edge extension and panorama wrapping.
use super::*;

/// The part of a plane that a block reads. Outside the limits it is made of
/// the nearest samples.
pub(super) struct Window<'a> {
    pub(super) p: &'a Plane,
    pub(super) limits: [i32; 4],
    pub(super) clip: Option<[i32; 4]>,
    pub(super) wrap: i32,
}
impl Window<'_> {
    pub(super) fn read<'a>(
        &'a self,
        [x, y, w, h]: [i32; 4],
        pad: &'a mut [u16; ROW * ROW],
    ) -> (&'a [u16], usize) {
        let Self {
            p, limits, clip, ..
        } = *self;
        let inside = |[a, b, c, d]: [i32; 4]| x >= a && y >= b && x + w <= c && y + h <= d;
        if inside(limits) && clip.is_none_or(inside) {
            return (&p.data[y as usize * p.stride + x as usize..], p.stride);
        }
        self.padded([x, y, w, h], pad);
        (&pad[..], ROW)
    }
    fn padded(&self, [x, y, w, h]: [i32; 4], pad: &mut [u16; ROW * ROW]) {
        let (from, to) = self.middle(x, w);
        let (left, right) = ((from - x) as usize, (to - x) as usize);
        let w = w as usize;
        let mut columns = [0; ROW];
        for i in (0..left).chain(right..w) {
            columns[i] = self.place(x + i as i32)
        }
        for (i, row) in pad
            .as_chunks_mut::<ROW>()
            .0
            .iter_mut()
            .take(h as usize)
            .enumerate()
        {
            let line = self.line(y + i as i32);
            for i in 0..left {
                row[i] = line[columns[i]]
            }
            if left < right {
                row[left..right].copy_from_slice(&line[from as usize..to as usize])
            }
            for i in right..w {
                row[i] = line[columns[i]]
            }
        }
    }
    fn line(&self, mut at: i32) -> &[u16] {
        let Self {
            p,
            limits: [_, y0, _, y1],
            clip,
            ..
        } = *self;
        if let Some([_, b, _, d]) = clip {
            at = at.clamp(b, d - 1)
        }
        &p.data[at.clamp(y0, y1 - 1) as usize * p.stride..][..p.w]
    }
    fn place(&self, mut at: i32) -> usize {
        let Self {
            p,
            limits: [x0, _, x1, _],
            clip,
            wrap,
        } = *self;
        if let Some([a, _, c, _]) = clip {
            at = at.clamp(a, c - 1)
        }
        if wrap > 0 {
            if at < 0 {
                at += wrap
            } else if at >= p.w as i32 {
                at -= wrap
            }
        }
        at.clamp(x0, x1 - 1) as usize
    }
    fn middle(&self, x: i32, w: i32) -> (i32, i32) {
        let Self {
            limits: [x0, _, x1, _],
            clip,
            ..
        } = *self;
        // Most columns lie side by side.
        let (mut from, mut to) = (x0.max(x), x1.min(x + w));
        if let Some([a, _, c, _]) = clip {
            from = from.max(a);
            to = to.min(c)
        }
        if from >= to {
            (from, to) = (x, x)
        }
        (from, to)
    }
}
