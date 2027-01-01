// Description of frames for decoding by a graphics card.
use super::*;
use crate::hardware::{
    Api, Buffer, Bytes, Format as Coding, Session, Shape, Slices, Surface, deliver, pack,
};

impl Frame {
    fn name(&self) -> u32 {
        self.surface.get().map_or(u32::MAX, Surface::name)
    }
}
impl Decoder {
    fn on_card(&mut self, card: &Session, data: &[u8]) -> Option<Option<Arc<Frame>>> {
        self.hidden = false;
        let mut shown = None;
        for data in frames(data)? {
            match self.next(data)? {
                Next::Repeat(f) => shown = Some(f),
                Next::Decode(h) => {
                    let show = h.show;
                    let (task, outcome, _) = self.prepare(*h)?;
                    self.submit(card, &task, &outcome.frame, data)?;
                    if show {
                        shown = Some(outcome.frame.clone())
                    }
                    self.accept(&task.h.clone(), outcome);
                }
            }
        }
        Some(shown)
    }
    /// Have a card decode the frames of a packet.
    pub(super) fn send(
        &mut self,
        card: &Session,
        m: &mut Media,
        data: &[u8],
        (crew, wanted): (&Crew, bool),
    ) -> Option<Ticket<Shot>> {
        let shown = self.on_card(card, data)?;
        let Some(f) = shown else {
            self.hidden = true;
            return Some(Ticket::known(Shot::default()));
        };
        let (w, h) = (f.planes[0].w, f.planes[0].h);
        let mut m = m.surface_target((w, h));
        let surface = f.surface.get()?.clone();
        let signal = signal(&m, &f.format);
        let offer = m.offer((w, h), signal, true);
        let request = (wanted, Shot::default(), offer);
        deliver(surface, crew, request, move |sheet| {
            sheet.show(&mut m, (w, h), signal)?;
            Some(m)
        })
    }
    fn submit(&self, card: &Session, t: &Task, f: &Frame, data: &[u8]) -> Option<()> {
        let (h, format) = (&t.h, &f.format);
        let plain = matches!((h.profile, format.depth), (0, 8) | (2, 10));
        if !plain || (format.sx, format.sy) != (1, 1) {
            return None;
        }
        let target = card.surface(Shape {
            format: Coding::Vp9,
            w: h.width,
            h: h.height,
            depth: format.depth,
            kept: 9,
        })?;
        let known = |f: &Arc<Frame>| f.surface.get().is_some_and(|s| card.owns(s));
        if !t.refs.iter().flatten().all(known) {
            return None;
        }
        f.surface.set(target.clone()).ok()?;
        target.submit(&match card.api() {
            Api::Va => self.va(t, data),
            Api::Dxva => self.dxva(t, f, data, known),
        })
    }

    fn va_flags(h: &Header) -> u32 {
        let r = |i: usize| (if h.modes.intra { 0 } else { h.refs[i] }, 3);
        let bias = |i: usize| (h.bias[i + 1] as usize, 1);
        pack(&[
            (h.format.sx, 1),
            (h.format.sy, 1),
            (!h.key as usize, 1),
            (h.show as usize, 1),
            (h.error_resilient as usize, 1),
            ((h.modes.intra && !h.key) as usize, 1),
            (h.modes.hp as usize, 1),
            (h.modes.filter, 3),
            (h.parallel as usize, 1),
            (h.reset, 2),
            (h.keep as usize, 1),
            (h.context, 2),
            (h.seg.enabled as usize, 1),
            (h.seg.temporal as usize, 1),
            (h.seg.update_map as usize, 1),
            r(0),
            bias(0),
            r(1),
            bias(1),
            r(2),
            bias(2),
            (h.modes.lossless as usize, 1),
        ])
    }
    fn va_segments(b: &mut Bytes, h: &Header) {
        for k in 0..8 {
            let feature = |i: usize| h.seg.feature(k as u8, i);
            b.w(pack(&[
                (feature(2).is_some() as usize, 1),
                (feature(2).unwrap_or(0) as usize, 2),
                (feature(3).is_some() as usize, 1),
            ]) as i32);
            h.levels[k].iter().for_each(|l| {
                b.many(l);
            });
            let [luma, chroma] = h.steps[k];
            b.w(luma[1]).w(luma[0]).w(chroma[1]).w(chroma[0]);
            b.align(4).skip(16);
        }
        b.skip(16);
    }
    fn va(&self, t: &Task, data: &[u8]) -> Vec<Buffer> {
        let h = &t.h;
        let mut b = Bytes::default();
        b.w(h.width as i32).w(h.height as i32);
        for f in &self.refs {
            b.d(f.as_ref().map_or(u32::MAX, |f| f.name()));
        }
        b.d(Self::va_flags(h));
        b.b(h.level as usize).b(h.sharp as usize);
        b.b(h.tile_rows).b(h.tile_cols);
        b.b(h.compressed.start).align(2);
        b.w(h.compressed.len() as i32);
        let [tree, predict] = h.seg.probabilities();
        b.many(&tree).many(&predict);
        b.b(h.profile).b(h.format.depth).skip(32);
        let picture = b.done(92);
        b.d(data.len() as u32).d(0).d(0);
        Self::va_segments(&mut b, h);
        vec![
            Buffer::one(0, picture),
            Buffer::one(4, b.done(316)),
            Buffer::one(5, data.to_vec()),
        ]
    }

    fn dxva_shape(b: &mut Bytes, h: &Header, f: &Frame) {
        b.b(f.name() as usize).b(h.profile);
        b.w(pack(&[
            (!h.key as usize, 1),
            (h.show as usize, 1),
            (h.error_resilient as usize, 1),
            (h.format.sx, 1),
            (h.format.sy, 1),
            (0, 1),
            (h.keep as usize, 1),
            (h.parallel as usize, 1),
            ((h.modes.intra && !h.key) as usize, 1),
            (h.context, 2),
            (h.reset, 2),
            (h.modes.hp as usize, 1),
        ]) as i32);
        b.d(h.width as u32).d(h.height as u32);
        b.b(h.format.depth - 8).b(h.format.depth - 8);
        b.b(h.modes.filter).b(0);
    }
    fn dxva_refs(&self, b: &mut Bytes, t: &Task, known: impl Fn(&Arc<Frame>) -> bool) {
        let name = |f: &Option<Arc<Frame>>| {
            let f = f.as_ref().filter(|f| known(f));
            f.map_or(255, |f| f.name() as usize)
        };
        self.refs.iter().for_each(|f| {
            b.b(name(f));
        });
        for size in [|f: &Frame| f.planes[0].w, |f: &Frame| f.planes[0].h] {
            for f in &self.refs {
                b.d(f.as_ref().map_or(0, |f| size(f)) as u32);
            }
        }
        t.refs.iter().for_each(|f| {
            b.b(name(f));
        });
        t.h.bias.iter().for_each(|&v| {
            b.b(v as usize);
        });
    }
    fn dxva_filter(b: &mut Bytes, t: &Task) {
        let h = &t.h;
        b.b(h.level as usize).b(h.sharp as usize);
        b.b(h.deltas as usize | (h.new_deltas as usize) << 1 | (t.old_mi.is_some() as usize) << 2);
        h.lf_ref.iter().for_each(|&v| {
            b.i(v);
        });
        h.lf_mode.iter().for_each(|&v| {
            b.i(v);
        });
        b.w(h.q);
        h.delta_q.iter().for_each(|&v| {
            b.i(v);
        });
    }
    fn dxva_segments(b: &mut Bytes, h: &Header) {
        b.b(pack(&[
            (h.seg.enabled as usize, 1),
            (h.seg.update_map as usize, 1),
            (h.seg.temporal as usize, 1),
            (h.seg.absolute as usize, 1),
        ]) as usize);
        let [tree, predict] = h.seg.probabilities();
        b.many(&tree).many(&predict);
        let feature = |k: u8, i: usize| h.seg.feature(k, i);
        for k in 0..8 {
            (0..4).for_each(|i| {
                b.w(feature(k, i).unwrap_or(0) as i32);
            })
        }
        for k in 0..8 {
            b.b((0..4).fold(0, |m, i| m | (feature(k, i).is_some() as usize) << i));
        }
    }
    /// Some of the pictures that later ones could use may be from another
    /// decoder.
    fn dxva(
        &self,
        t: &Task,
        f: &Frame,
        data: &[u8],
        known: impl Fn(&Arc<Frame>) -> bool,
    ) -> Vec<Buffer> {
        let h = &t.h;
        let mut b = Bytes::default();

        Self::dxva_shape(&mut b, h, f);
        self.dxva_refs(&mut b, t, known);
        Self::dxva_filter(&mut b, t);
        Self::dxva_segments(&mut b, h);
        b.b(h.tile_cols).b(h.tile_rows);
        b.w(h.compressed.start as i32);
        b.w(h.compressed.len() as i32)
            .w(0)
            .d(0)
            .d(crate::hardware::report());
        let mut slices = Slices::default();
        slices.push(&[], data);
        let mut out = vec![Buffer::one(0, b.done(208))];
        out.extend(slices.done());
        out
    }
}
