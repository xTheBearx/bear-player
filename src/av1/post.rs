//! The filters that follow the reconstruction of a frame. They work on rows
//! of superblocks, a few lines behind, so that other frames can soon refer to
//! the finished lines.
use super::block::Maps;
use super::header::{Header, NONE, Sequence};
use super::{Shop, cdef, deblock, restore};
use crate::planar::Plane;
use crate::pool::{Progress, Writer};

type Planes = [Plane<Writer<u16>>; 3];
/// Lines at the end of what is reconstructed that later blocks change, in
/// luma samples: deblocking reaches 6 lines up from the edge below and waits
/// for intra prediction with 4 more lines, of chroma as well.
const LAG: usize = 16;

pub struct Post<'a> {
    s: &'a Sequence,
    h: &'a Header,
    lines: &'a Progress,
    /// The planes to reconstruct into, which are also deblocked.
    pub canvas: &'a mut Planes,
    /// What directional enhancement makes of them, if more follows.
    enhanced: [Option<Plane<Writer<u16>>>; 3],
    /// The finished planes, unless the canvas becomes that.
    out: [Option<Plane<Writer<u16>>>; 3],
    buffers: Box<restore::Buffers>,
    deblocked: [usize; 3],
    enhanced_to: usize,
    restored: usize,
    /// Give out lines early although that makes more work.
    eager: bool,
}
/// Exchange the finished planes for others where filters follow, and return
/// them.
fn detach(
    s: &Sequence,
    h: &Header,
    planes: &mut Planes,
    shop: &Shop,
) -> [Option<Plane<Writer<u16>>>; 3] {
    let wide = h.upscaled != h.width;
    std::array::from_fn(|i| {
        let more = h.cdef || wide || h.lr_type[i] != NONE;
        (more && i < s.planes()).then(|| {
            let canvas = shop.plane(s, i, h.width, h.height);
            std::mem::replace(&mut planes[i], canvas)
        })
    })
}
impl<'a> Post<'a> {
    pub fn new(
        (s, h): (&'a Sequence, &'a Header),
        planes: &'a mut Planes,
        lines: &'a Progress,
        (shop, eager): (&Shop, bool),
    ) -> Self {
        let out = detach(s, h, planes, shop);
        let wide = h.upscaled != h.width;
        let enhanced = std::array::from_fn(|i| {
            let more = h.cdef && (wide || h.lr_type[i] != NONE);
            (more && i < s.planes()).then(|| shop.plane(s, i, h.width, h.height))
        });
        Self {
            s,
            h,
            lines,
            canvas: planes,
            enhanced,
            out,
            buffers: shop.tools.take(),
            deblocked: [0; 3],
            enhanced_to: 0,
            restored: 0,
            eager,
        }
    }
    /// Give back what others can use.
    pub fn close(self, shop: &Shop) {
        shop.tools.give(self.buffers)
    }

    fn enhance(&mut self, m: &Maps, done: usize) {
        let (s, h) = (self.s, self.h);
        let mut out: Vec<_> = (self.enhanced.iter_mut().zip(&mut self.out))
            .filter_map(|(a, b)| a.as_mut().or(b.as_mut()))
            .collect();
        let range = self.enhanced_to..done;
        cdef::Frame {
            s,
            h,
            src: self.canvas,
        }
        .filter(&mut out, m, range);
        self.enhanced_to = done
    }

    fn deblock(&mut self, maps: &Maps, lf_tx: &[Vec<u8>; 2], end: usize) {
        deblock::Frame {
            s: self.s,
            h: self.h,
            maps,
            lf_tx,
        }
        .filter(self.canvas, &mut self.deblocked, end);
    }
    /// Continue after everything above a line is reconstructed.
    pub fn step(&mut self, m: &Maps, lf_tx: &[Vec<u8>; 2], end: usize, shop: &Shop) {
        let h = self.h;
        let all = h.mi_rows * 4;
        let last = end >= all;
        self.deblock(m, lf_tx, end);
        let mut done = if last { all } else { end - LAG };
        if h.cdef {
            self.enhance(m, done);
        }
        if h.upscaled != h.width {
            if last {
                self.widen(m, shop);
                self.publish(usize::MAX)
            }
            return;
        }
        if h.lr_type != [NONE; 3] {
            // Restoration works on 64 lines that begin 8 lines earlier, and
            // needs 3 lines below those it changes.
            if !last {
                done = if self.eager {
                    done - 8
                } else {
                    end.saturating_sub(64 + 8)
                };
            }
            self.restore(m, done);
        }
        self.publish(if last { usize::MAX } else { done })
    }

    fn restore(&mut self, m: &Maps, done: usize) {
        let (s, h) = (self.s, self.h);
        for i in 0..s.planes() {
            if h.lr_type[i] == NONE {
                continue;
            }
            let sy = if i > 0 { s.sy } else { 0 };
            let before = &self.canvas[i];
            let Some(out) = &mut self.out[i] else {
                continue;
            };
            restore::filter(
                restore::Inputs {
                    sequence: s,
                    header: h,
                    plane: i,
                    before,
                    src: self.enhanced[i].as_ref().unwrap_or(before),
                    units: &m.restore[i],
                },
                out,
                &mut self.buffers,
                self.restored >> sy..done >> sy,
            )
        }
        self.restored = done
    }
    fn publish(&mut self, lines: usize) {
        for (i, (out, canvas)) in self.out.iter_mut().zip(&mut *self.canvas).enumerate() {
            let sy = if i > 0 { self.s.sy } else { 0 };
            out.as_mut().unwrap_or(canvas).open(lines >> sy)
        }
        self.lines.set(lines)
    }
    /// Super resolution, and restoration after it, of the whole frame.
    fn widen(&mut self, m: &Maps, shop: &Shop) {
        for i in 0..self.s.planes() {
            self.widen_plane(m, shop, i);
        }
    }
    fn widen_plane(&mut self, m: &Maps, shop: &Shop, i: usize) {
        let (s, h) = (self.s, self.h);
        let before = &self.canvas[i];
        let source = self.enhanced[i].as_ref().unwrap_or(before);
        let Some(out) = &mut self.out[i] else {
            return;
        };
        if h.lr_type[i] == NONE {
            restore::upscale((s, h), i, source, out);
            return;
        }

        let wide = |p| widened(s, h, i, (p, shop));
        let (before, source) = (wide(before), wide(source));
        let buffers = &mut self.buffers;
        let range = 0..source.h;
        restore::filter(
            restore::Inputs {
                sequence: s,
                header: h,
                plane: i,
                before: &before,
                src: &source,
                units: &m.restore[i],
            },
            out,
            buffers,
            range,
        )
    }
}

fn widened(
    s: &Sequence,
    h: &Header,
    i: usize,
    (p, shop): (&Plane<Writer<u16>>, &Shop),
) -> Plane<Writer<u16>> {
    let mut out = shop.plane(s, i, h.upscaled, h.height);
    restore::upscale((s, h), i, p, &mut out);
    out
}
