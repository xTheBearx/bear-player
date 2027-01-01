//! Warped, scaled and translational sample prediction.
use super::workspace::{EDGE, ROW};
use super::{Area, To};
use crate::av1::{
    Frame,
    block::{Mi, Motion, modes},
    header::Sequence,
    paint::Paint,
    tables::SUBPEL,
    warp,
};
use crate::planar::Plane;

mod filter;
mod scaled;
struct Sampling {
    a: Area,
    r: i8,
    position: [i64; 2],
    filter: [usize; 2],
}
impl Sampling {
    fn new(a: Area, mi: &Mi, list: usize, s: &Sequence) -> Self {
        let (sx, sy) = a.sub(s);
        let (w, h) = (a.w, a.h);
        let mv = mi.mv[list];
        let filter = |kind: u8, n: usize| match (n <= 4, kind) {
            (true, 0 | 2) => 4,
            (true, 1) => 5,
            _ => (kind as usize).min(3),
        };
        let (fh, fv) = (filter(mi.filter[1], w), filter(mi.filter[0], h));
        let x = ((a.x as i64) << 4) + ((2 * mv.x as i64) >> sx);
        let y = ((a.y as i64) << 4) + ((2 * mv.y as i64) >> sy);
        let r = mi.refs[list];

        Self {
            a,
            r,
            position: [x, y],
            filter: [fh, fv],
        }
    }
    fn filters(&self) -> filter::Filters<'static> {
        let [x, y] = self.position;
        let [fh, fv] = self.filter;
        let (cx, cy) = (
            &SUBPEL[fh][(x & 15) as usize],
            &SUBPEL[fv][(y & 15) as usize],
        );
        [(x & 15 != 0).then_some(cx), (y & 15 != 0).then_some(cy)]
    }
}
fn warp_position(
    a: Area,
    (sx, sy): (usize, usize),
    model: &[i32; 6],
    [x, y]: [usize; 2],
) -> [i64; 2] {
    let px = ((a.x + x + 4) << sx) as i64;
    let py = ((a.y + y + 4) << sy) as i64;
    let m = model.map(|v| v as i64);
    let dx = (m[2] * px + m[3] * py + m[0]) >> sx;
    let dy = (m[4] * px + m[5] * py + m[1]) >> sy;

    [dx, dy]
}
impl Paint<'_> {
    /// The affine transformation that replaces plain motion, if any.
    pub(super) fn warp_model(&self, a: Area, r: i8) -> Option<([i32; 6], warp::Shear)> {
        let b = &self.b;
        if a.w < 8 || a.h < 8 || self.h.integer_mv || r <= 0 {
            return None;
        }
        if b.motion == Motion::Warped
            && let Some(model) = b.warp
        {
            return warp::shear(&model).map(|s| (model, s));
        }
        let (kind, model) = self.h.gm[r as usize];
        let global = matches!(b.mi.mode, modes::GLOBAL | modes::GLOBAL_GLOBAL);
        if !global || kind <= 1 || !self.scales[r as usize - 1].same() {
            return None;
        }
        warp::shear(&model).map(|s| (model, s))
    }

    pub(super) fn warp(&mut self, a: Area, r: i8, (model, shear): ([i32; 6], warp::Shear), to: To) {
        let refs = self.refs;
        let Some(frame) = refs[r as usize - 1].as_deref() else {
            return;
        };
        let depth = self.s.depth;
        let compound = matches!(to, To::List(_));
        let first = if depth == 12 { 5 } else { 3 };
        let round = [first, if compound { 7 } else { 14 - first }];
        for y in (0..a.h).step_by(8) {
            for x in (0..a.w).step_by(8) {
                let [dx, dy] = warp_position(a, a.sub(self.s), &model, [x, y]);
                let t = &mut self.t.inter;
                let at = [(dx >> 16) - 7, (dy >> 16) - 7];
                frame.wait(at[1] + 15, a.plane);
                let src = frame.planes[a.plane].view();
                let (view, stride) = window(src, at, [15, 15], &mut t.edge);
                let mut out = [[0; 8]; 8];
                let frac = [(dx & 0xffff) as i32, (dy & 0xffff) as i32];
                warp::block(view, stride, frac, shear, round, &mut out);

                self.write_warp(a, [x, y], to, &out);
            }
        }
    }
    fn write_warp(&mut self, a: Area, [x, y]: [usize; 2], to: To, out: &[[i32; 8]; 8]) {
        let max = (1 << self.s.depth) - 1;
        let t = &mut self.t.inter;
        match to {
            To::List(i) => {
                for (o, v) in t.pred[i][y * ROW + x..].chunks_mut(ROW).zip(out) {
                    for (o, v) in o.iter_mut().zip(v) {
                        *o = *v as i16;
                    }
                }
            }
            _ => {
                let (o, stride) = match to {
                    To::Single => (&mut t.single[y * ROW + x..], ROW),
                    _ => {
                        let p = &mut self.planes[a.plane];
                        let stride = p.stride;
                        (p.from(a.x + x, a.y + y), stride)
                    }
                };
                for (o, v) in o.chunks_mut(stride).zip(out) {
                    for (o, v) in o.iter_mut().zip(v) {
                        *o = (*v).clamp(0, max) as u16;
                    }
                }
            }
        }
    }
    /// Predict from a reference moved by a motion vector.
    pub(super) fn motion(&mut self, a: Area, mi: &Mi, list: usize, to: To) {
        let plan = Sampling::new(a, mi, list, self.s);
        let r = plan.r;
        let scale = match r {
            ..=0 => None,
            _ => Some(self.scales[r as usize - 1]).filter(|s| !s.same()),
        };

        if let Some(s) = scale {
            self.scaled_motion(plan, s, to);
        } else {
            self.translated(plan, to);
        }
    }

    fn copy_picture(&mut self, plan: &Sampling) {
        let a = plan.a;
        let (sx, sy) = a.sub(self.s);
        // Intra block copy reads the picture being written.
        let p = &self.planes[a.plane];
        let p = Plane {
            data: &p.data[..],
            stride: p.stride,
            w: (self.h.mi_cols * 4) >> sx,
            h: (self.h.mi_rows * 4) >> sy,
        };

        copy_window(p, plan.origin(), plan.need(), &mut self.t.inter.edge);
    }
    fn translated(&mut self, plan: Sampling, to: To) {
        let a = plan.a;
        if plan.r <= 0 {
            self.copy_picture(&plan);
        }
        let t = &mut self.t.inter;
        let Some(k) = plan.kernel(self.s.depth, self.refs, &mut t.edge) else {
            return;
        };
        match to {
            To::List(i) => k.prepare(&mut t.pred[i], &mut t.middle),
            To::Single => k.put((&mut t.single, ROW), &mut t.middle),
            To::Picture => {
                let p = &mut self.planes[a.plane];
                let stride_out = p.stride;
                let out = p.from(a.x, a.y);

                k.put((out, stride_out), &mut t.middle);
            }
        }
    }
}

impl Sampling {
    fn origin(&self) -> [i64; 2] {
        self.position.map(|v| (v >> 4) - 3)
    }
    fn need(&self) -> [usize; 2] {
        [self.a.w + 7, self.a.h + 7]
    }
    fn kernel<'a>(
        &self,
        depth: usize,
        refs: &'a [Option<std::sync::Arc<Frame>>; 7],
        edge: &'a mut [u16; EDGE * EDGE],
    ) -> Option<filter::Kernel<'a>> {
        let a = self.a;
        let (at, need) = (self.origin(), self.need());
        let (src, stride) = if self.r <= 0 {
            (&edge[..], EDGE)
        } else {
            let frame = refs[self.r as usize - 1].as_deref()?;
            frame.wait(at[1] + need[1] as i64, a.plane);
            window(frame.planes[a.plane].view(), at, need, edge)
        };
        Some(filter::Kernel {
            depth,
            src,
            stride,
            size: (a.w, a.h),
            filters: self.filters(),
        })
    }
}
/// Reference samples starting at a position that may lie outside.
fn window<'a>(
    p: Plane<&'a [u16]>,
    at: [i64; 2],
    size: [usize; 2],
    edge: &'a mut [u16; EDGE * EDGE],
) -> (&'a [u16], usize) {
    let [x, y] = at;
    if x >= 0 && y >= 0 && x as usize + size[0] <= p.w && y as usize + size[1] <= p.h {
        return (&p.data[y as usize * p.stride + x as usize..], p.stride);
    }
    copy_window(p, at, size, edge);
    (&edge[..], EDGE)
}
/// Copy reference samples, repeating those at the borders.
fn copy_window(p: Plane<&[u16]>, at: [i64; 2], [w, h]: [usize; 2], edge: &mut [u16; EDGE * EDGE]) {
    let left = (-at[0]).clamp(0, w as i64) as usize;
    let have = (p.w as i64 - at[0].max(0)).clamp(0, (w - left) as i64) as usize;
    for (i, line) in edge
        .as_chunks_mut::<EDGE>()
        .0
        .iter_mut()
        .take(h)
        .enumerate()
    {
        let y = (at[1] + i as i64).clamp(0, p.h as i64 - 1) as usize;
        let src = &p.row(y)[..p.w];
        line[..left].fill(src[0]);
        if have > 0 {
            let from = at[0].max(0) as usize;
            line[left..left + have].copy_from_slice(&src[from..from + have]);
        }
        line[left + have..w].fill(src[p.w - 1]);
    }
}
