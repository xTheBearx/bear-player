// Description of pictures for decoding by a graphics card.
use super::*;
use crate::color::Chroma;
use crate::hardware::{Api, Buffer, Bytes, Format, Session, Shape, Slices, Surface, deliver, pack};

/// How the picture itself uses one that is kept.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Before,
    After,
    Long,
    /// Only later pictures need it.
    Later,
}
struct Kept {
    pic: Arc<Image>,
    long: bool,
    role: Role,
}
impl Image {
    fn name(&self) -> u32 {
        self.surface.get().map_or(u32::MAX, Surface::name)
    }
}
fn decoder_shape(s: &Sequence, p: &Parameters) -> Option<Shape> {
    let depth = s.depth[0];
    let basic = s.range == Range::default() && !p.cross;
    let plain = basic && p.chroma_list.is_empty();
    let plain = plain && p.skip_size == 2 && p.sao_shift == [0; 2];
    if s.format != 1 || !matches!(s.depth, [8, 8] | [10, 10]) || !plain {
        return None;
    }
    Some(Shape {
        format: Format::Hevc,
        w: s.w,
        h: s.h,
        depth,
        kept: s.buffers.clamp(1, 16) + 1,
    })
}
impl Current {
    /// Have a card decode the collected slices.
    pub fn send(
        mut self,
        card: &Session,
        mut m: Media,
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        let s = &self.s;
        let shape = decoder_shape(s, &self.p)?;
        let depth = shape.depth;
        let target = card.surface(shape)?;
        self.pic.image.surface.set(target.clone()).ok()?;
        let mut kept = vec![];
        for r in std::mem::take(&mut self.before) {
            if !card.owns(r.pic.surface.get()?) {
                return None;
            }
            let named = |n: &&Named| n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc;
            let role = match self.h.named.iter().filter(|n| n.used).find(named) {
                Some(n) if n.long => Role::Long,
                Some(n) if n.poc < self.h.poc => Role::Before,
                Some(_) => Role::After,
                None => Role::Later,
            };
            kept.push(Kept {
                pic: r.pic,
                long: r.long,
                role,
            })
        }
        if kept.len() > 15 {
            return None;
        }
        let buffers = match card.api() {
            Api::Va => self.va(&kept)?,
            Api::Dxva => self.dxva(&kept)?,
        };
        target.submit(&buffers)?;
        let mut shot = Shot::default();
        if !self.shown {
            return Some(Ticket::known(shot));
        }
        if m.capture_info {
            shot.info = Some(self.info())
        }
        let [x, y, w, h] = s.window;
        let signal = s.signal.unwrap_or(m.signal);
        let offer = m.offer((w, h), signal, (x, y) == (0, 0));
        deliver(target, crew, (wanted, shot, offer), move |sheet| {
            let planar = sheet.planar([x, y, w, h]);
            m.picture_sized(planar.into(), depth, Chroma::C420, signal, (w, h))?;
            Some(m)
        })
    }
    fn intra(&self) -> bool {
        (16..=23).contains(&self.ty)
    }
    fn idr(&self) -> bool {
        matches!(self.ty, 19 | 20)
    }
    /// Tile columns and rows, less one.
    fn tiles(&self) -> Option<[Vec<usize>; 2]> {
        let Some(t) = &self.p.tiles else {
            return Some([vec![], vec![]]);
        };
        let unit = 1 << self.s.ctb;
        let [w, h] = [self.s.w, self.s.h].map(|v| v.div_ceil(unit));
        let sizes = t.sizes(w, h)?;
        (sizes[0].len() <= 20 && sizes[1].len() <= 22)
            .then(|| sizes.map(|v| v.into_iter().map(|v| v - 1).collect()))
    }
    /// Scaling lists by rows, or in the order of the scan.
    fn matrices(&self, scan: bool) -> Option<Vec<u8>> {
        let own = self.s.scaling.as_ref()?;
        Some(self.p.scaling.as_ref().unwrap_or(own).lists(scan))
    }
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
            b.align(4);
            let (list, index) = h.col.unwrap_or((0, 0));
            b.d(pack(&[
                ((i == last) as usize, 1),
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
            b.b(if h.kind < 2 { 5 - h.merge } else { 0 }).align(2);
            // Entry points would need a buffer of their own.
            b.w(0).w(0).w(0).align(4).skip(8);
            out.push(Buffer::one(4, b.done(264)));
            out.push(Buffer::one(5, t.raw.clone()))
        }
        Some(())
    }
    fn va(&self, kept: &[Kept]) -> Option<Vec<Buffer>> {
        let (s, p) = (&*self.s, &*self.p);
        let mut b = Bytes::default();
        b.d(self.pic.image.name());
        b.d(self.h.poc as u32).d(0).skip(16);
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
        let pcm = s.pcm.unwrap_or(Pcm {
            depth: [1; 2],
            min: 3,
            max: 3,
            unfiltered: false,
        });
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
        b.b(s.buffers - 1);
        b.b(s.depth[0] - 8).b(s.depth[1] - 8);
        b.b(pcm.depth[0] - 1).b(pcm.depth[1] - 1);
        b.b(s.min - 3).b(s.ctb - s.min);
        b.b(s.min_t - 2).b(s.max_t - s.min_t);
        b.b(pcm.min - 3).b(pcm.max - pcm.min);
        b.b(s.max_split[1]).b(s.max_split[0]);
        b.i(p.qp - 26).b(p.qdepth.unwrap_or(0));
        b.i(p.chroma[0]).i(p.chroma[1]).b(p.parallel - 2);
        let tiles = self.tiles()?;
        tiles.iter().for_each(|t| {
            b.b(t.len().saturating_sub(1));
        });
        for (t, n) in tiles.iter().zip([19, 21]) {
            (0..n).for_each(|i| {
                b.w(t.get(i).map_or(0, |&v| v as i32));
            })
        }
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
        let mut out = vec![Buffer::one(0, b.done(604))];
        if let Some(lists) = self.matrices(false) {
            out.push(Buffer::one(1, b.many(&lists).skip(16).done(1016)))
        }
        self.va_slices(&mut b, kept, &mut out)?;
        Some(out)
    }
}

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
    fn dxva(&self, kept: &[Kept]) -> Option<Vec<Buffer>> {
        let (s, p, h) = (&*self.s, &*self.p, &self.tasks.first()?.h);
        let mut b = Bytes::default();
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
        let pcm = s.pcm.unwrap_or(Pcm {
            depth: [1; 2],
            min: 3,
            max: 3,
            unfiltered: false,
        });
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
        let uniform = p.tiles.as_ref().is_none_or(Tiles::uniform);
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
        b.i(p.chroma[0]).i(p.chroma[1]);
        let tiles = self.tiles()?;
        tiles.iter().for_each(|t| {
            b.b(t.len().saturating_sub(1));
        });
        for (t, n) in tiles.iter().zip([19, 21]) {
            let get = |i: usize| t.get(i).filter(|_| !uniform);
            (0..n).for_each(|i| {
                b.w(get(i).map_or(0, |&v| v as i32));
            })
        }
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
}
impl Scaling {
    /// The lists as values by rows or as they were sent: 4x4, 8x8, 16x16 and 32x32, and the first
    /// values of the larger ones.
    fn lists(&self, scan: bool) -> Vec<u8> {
        let mut out = vec![];
        let matrices = |size: usize| (0..6).step_by(if size == 3 { 3 } else { 1 });
        for (size, all) in self.0.iter().enumerate() {
            let (n, side) = (4 << size, if size == 0 { 4 } else { 8 });
            let step = n / side;
            for i in matrices(size) {
                // Each value fills a square, whose first one may differ.
                let at = |v: usize| v * step + step - 1;
                let rows = || (0..side * side).map(|i| (i % side, i / side));
                let order = if scan {
                    diagonal(side)
                } else {
                    rows().collect()
                };
                out.extend(order.into_iter().map(|(x, y)| all[i][at(y) * n + at(x)]))
            }
        }
        for (size, all) in self.0.iter().enumerate().skip(2) {
            out.extend(matrices(size).map(|i| all[i][0]))
        }
        out
    }
}
