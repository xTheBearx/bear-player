// Description of pictures for decoding by a graphics card.
use super::{Current, Task, frame::Frame, header::Kind, slice::Ref, tables::*};
use crate::Media;
use crate::codec::Shot;
use crate::color::Chroma;
use crate::hardware::{Api, Buffer, Bytes, Format, Session, Shape, Slices, Surface, deliver, pack};
use crate::pool::{Crew, Ticket};

/// What a field, or a frame, had to know before it was decoded.
pub struct Before {
    /// Frames kept for reference, the latest first, then the lasting ones.
    frames: Vec<Frame>,
}
impl Before {
    pub fn new(frames: &[Frame], current: Option<&Frame>) -> Self {
        let mut frames: Vec<_> = frames.iter().chain(current).cloned().collect();
        frames.retain(Frame::used);
        frames.sort_by_key(|f| {
            (
                f.long != 0,
                if f.long != 0 { f.long_index } else { 0 },
                !f.id,
            )
        });
        Self { frames }
    }
}
impl Frame {
    fn surface(&self) -> u32 {
        self.pic.surface.get().map_or(u32::MAX, Surface::name)
    }
    fn index(&self) -> i32 {
        if self.long != 0 {
            self.long_index
        } else {
            self.number
        }
    }
}
fn known(v: i32) -> u32 {
    if v == i32::MAX { 0 } else { v as u32 }
}
fn decoder_shape(sps: &super::Sps) -> Option<Shape> {
    // The extended profile has tools that no card knows.
    let plain = sps.format == 1 && !sps.separate && !sps.lossless;
    if sps.profile == 88 || !plain || sps.depth != [8; 2] {
        return None;
    }
    Some(Shape {
        format: Format::Avc,
        w: sps.cols * 16,
        h: sps.rows * 16,
        depth: 8,
        kept: sps.refs.max(1) + 1,
    })
}

impl Before {
    fn attach(&self, card: &Session, shape: Shape) -> Option<()> {
        for f in &self.frames {
            // Those that were never decoded have some content.
            match f.pic.surface.get() {
                Some(s) if !card.owns(s) => return None,
                Some(_) => (),
                None => drop(f.pic.surface.set(card.surface(shape)?)),
            }
        }
        Some(())
    }
}
fn supported_slice(tasks: &[Task]) -> Option<&Task> {
    let plain = |t: &Task| {
        let h = &t.work.h;
        !h.partitioned && !matches!(h.kind, Kind::Sp | Kind::Si)
    };
    let first = tasks.first()?;
    let ordered = tasks.is_sorted_by_key(|t| t.work.h.first);
    if first.work.pps.groups.is_some() || !ordered || !tasks.iter().all(plain) {
        return None;
    }
    Some(first)
}
// Fields are named by 2 and 4, short and long references by 8 and 16.
fn picture(b: &mut Bytes, f: &Frame, side: u8, used: u32) {
    let side = if side == 3 { 0 } else { (side as u32) << 1 };
    b.d(f.surface()).d(f.index() as u32).d(side | used);
    b.d(known(f.poc[0])).d(known(f.poc[1])).skip(16);
}
fn none(b: &mut Bytes) {
    b.d(u32::MAX).d(0).d(1).skip(24);
}
fn kind(f: &Frame) -> u32 {
    if f.long != 0 { 16 } else { 8 }
}
impl Current {
    /// Have a card decode the collected slices.
    pub fn send(
        mut self,
        card: &Session,
        mut m: Media,
        (w, h): (usize, usize),
        (crew, wanted): (&Crew, bool),
    ) -> Option<Ticket<Shot>> {
        let sps = self.sps.clone();
        let shape = decoder_shape(&sps)?;
        let target = card.surface(shape)?;
        self.frame.pic.surface.set(target.clone()).ok()?;
        let passes = std::mem::take(&mut self.passes);
        let before = std::mem::take(&mut self.before);
        self.submit((card, shape), &target, &passes, &before)?;
        let shot = self.output_shot(&m);
        if self.hidden {
            return Some(Ticket::known(shot));
        }
        let signal = sps.signal.unwrap_or(m.signal);
        let plain = sps.frame_only && (sps.crop[0], sps.crop[2]) == (0, 0);
        let request = (wanted, shot, m.offer((w, h), signal, plain));
        deliver(target, crew, request, move |sheet| {
            let planar = sheet.planar([sps.crop[0], sps.crop[2], w, h]);
            m.sized_picture(&planar, (w, h), (8, Chroma::C420), signal)?;
            Some(m)
        })
    }
    fn submit(
        &self,
        (card, shape): (&Session, Shape),
        target: &Surface,
        passes: &[Vec<Task>],
        before: &[Before],
    ) -> Option<()> {
        for (k, (tasks, before)) in passes.iter().zip(before).enumerate() {
            before.attach(card, shape)?;
            let first = supported_slice(tasks)?;
            let mut frame = self.frame.clone();
            if k == 0 && passes.len() > 1 {
                // The other field was not known yet.
                frame.poc[2 - first.work.h.side as usize] = i32::MAX
            }
            let buffers = match card.api() {
                Api::Va => self.va(&frame, tasks, before),
                Api::Dxva => self.dxva(&frame, tasks, before)?,
            };
            target.submit(&buffers)?
        }
        Some(())
    }
    fn va_weights(b: &mut Bytes, t: &Task) {
        let (h, pps) = (&t.work.h, &t.work.pps);
        // Weights are complete even where the slice has none. Those which
        // follow from the distances have 5 binary digits.
        let implied = h.kind == Kind::B && pps.bipred == 2;
        let shift = if implied { [5; 2] } else { h.shift };
        b.b(shift[0] as usize).b(shift[1] as usize);
        for (k, &n) in h.active.iter().enumerate() {
            let unit = [1i16 << shift[0], 1 << shift[1]];
            let table = match &h.weights {
                Some(w) => w[k][..n].to_vec(),
                None => vec![[(unit[0], 0), (unit[1], 0), (unit[1], 0)]; n],
            };

            Self::va_table(b, &table, unit);
        }
        b.align(4).skip(16);
    }

    fn va_table(b: &mut Bytes, table: &[super::header::Weight], unit: [i16; 2]) {
        let luma = table.iter().any(|w| w[0] != (unit[0], 0));
        let chroma = table.iter().any(|w| w[1..] != [(unit[1], 0); 2]);
        b.b(luma as usize).align(2);
        let get = |i: usize| table.get(i).copied().unwrap_or_default();
        (0..32).for_each(|i| {
            b.w(get(i)[0].0 as i32);
        });
        (0..32).for_each(|i| {
            b.w(get(i)[0].1 as i32);
        });
        b.b(chroma as usize).align(2);
        (0..64).for_each(|i| {
            b.w(get(i / 2)[1 + i % 2].0 as i32);
        });
        (0..64).for_each(|i| {
            b.w(get(i / 2)[1 + i % 2].1 as i32);
        });
    }
    fn va_references(b: &mut Bytes, h: &super::Header, frame: &Frame, before: &Before) {
        let used = if h.reference != 0 { 8 } else { 0 };
        let mut now = frame.clone();
        (now.long, now.number) = (0, h.number);
        picture(b, &now, h.side, used);
        let mut seen = vec![];
        for f in &before.frames {
            if seen.len() < 16 && !seen.contains(&f.surface()) {
                seen.push(f.surface());
                picture(b, f, f.short | f.long, kind(f))
            }
        }
        for _ in seen.len()..16 {
            none(b)
        }
    }
    fn va_sequence(b: &mut Bytes, sps: &super::Sps) {
        b.w(sps.cols as i32 - 1).w(sps.rows as i32 - 1);
        b.b(sps.depth[0] - 8).b(sps.depth[1] - 8);
        b.b(sps.refs).align(4);
        b.d(pack(&[
            (sps.format, 2),
            (0, 1),
            (sps.gaps as usize, 1),
            (sps.frame_only as usize, 1),
            (sps.mbaff as usize, 1),
            (sps.direct8 as usize, 1),
            ((sps.level >= 31) as usize, 1),
            (sps.frame_bits - 4, 4),
            (sps.poc_type as usize, 2),
            (sps.poc_bits.max(4) - 4, 4),
            (sps.delta_always_zero as usize, 1),
        ]));
        b.skip(4);
    }
    fn va_parameters(b: &mut Bytes, h: &super::Header, pps: &super::Pps) {
        b.i(pps.qp - 26).i(pps.qs - 26);
        b.i(pps.chroma[0]).i(pps.chroma[1]);
        b.d(pack(&[
            (pps.cabac as usize, 1),
            (pps.weighted as usize, 1),
            (pps.bipred as usize, 2),
            (pps.transform8 as usize, 1),
            (h.field() as usize, 1),
            (pps.constrained as usize, 1),
            (pps.bottom_delta as usize, 1),
            (pps.filter as usize, 1),
            (pps.redundant as usize, 1),
            ((h.reference != 0) as usize, 1),
        ]));
        b.w(h.number).align(4).skip(32);
    }
    fn va_slice(&self, b: &mut Bytes, t: &Task, frame: &Frame, before: &Before) {
        let (h, pps) = (&t.work.h, &t.work.pps);
        b.d(t.raw.len() as u32).d(0).d(0);
        b.w(t.pos as i32 + 8).w(h.first as i32);
        b.b(match h.kind {
            Kind::P => 0,
            Kind::B => 1,
            _ => 2,
        });
        b.b(h.spatial as usize);
        b.b(h.active[0].saturating_sub(1));
        b.b(h.active[1].saturating_sub(1));
        b.b(h.model.saturating_sub(1)).i(h.qp - pps.qp);
        b.b(h.filter as usize);
        b.i(h.offsets[0] / 2).i(h.offsets[1] / 2).align(4);
        for list in &t.work.refs {
            for r in &list[..list.len().min(32)] {
                self.entry(r, frame, before, |f, side| picture(b, f, side, kind(f)))
            }
            for _ in list.len()..32 {
                none(b)
            }
        }
        Self::va_weights(b, t);
    }
    fn va(&self, frame: &Frame, tasks: &[Task], before: &Before) -> Vec<Buffer> {
        let (sps, h) = (&*self.sps, &tasks[0].work.h);
        let pps = &*tasks[0].work.pps;
        let mut b = Bytes::default();
        Self::va_references(&mut b, h, frame, before);
        Self::va_sequence(&mut b, sps);
        Self::va_parameters(&mut b, h, pps);
        let mut out = vec![Buffer::one(0, b.done(672))];
        let (small, large) = self.scales(pps, false);
        b.many(&small).many(&large).skip(16);
        out.push(Buffer::one(1, b.done(240)));
        for t in tasks {
            self.va_slice(&mut b, t, frame, before);
            out.push(Buffer::one(4, b.done(3128)));
            out.push(Buffer::one(5, t.raw.clone()))
        }
        out
    }
    /// Find the frame of an entry of a reference list.
    fn entry(&self, r: &Ref, now: &Frame, before: &Before, mut f: impl FnMut(&Frame, u8)) {
        let id = r.code >> 2;
        let found = before.frames.iter().find(|f| f.id == id);
        f(found.unwrap_or(now), r.side)
    }
    /// Scaling lists of the picture, by rows or in the order of the scan.
    fn scales(&self, pps: &super::Pps, scan: bool) -> (Vec<u8>, Vec<u8>) {
        let (small, large) = &*pps.lists;
        let mut a = vec![0; 96];
        for (list, out) in small.iter().zip(a.as_chunks_mut::<16>().0.iter_mut()) {
            for (i, &v) in list.iter().enumerate() {
                out[if scan { i } else { ZIGZAG4[i] as usize }] = v
            }
        }
        let mut b = vec![0; 128];
        for (list, out) in large.iter().zip(b.as_chunks_mut::<64>().0.iter_mut()) {
            for (i, &v) in list.iter().enumerate() {
                out[if scan { i } else { ZIGZAG8[i] as usize }] = v
            }
        }
        (a, b)
    }
    fn dxva_header(&self, b: &mut Bytes, frame: &Frame, tasks: &[Task]) {
        let (sps, h) = (&*self.sps, &tasks[0].work.h);
        let pps = &*tasks[0].work.pps;
        b.w(sps.cols as i32 - 1).w(sps.rows as i32 - 1);
        b.b(frame.surface() as usize | ((h.side == 2) as usize) << 7);
        b.b(sps.refs);
        let intra = tasks.iter().all(|t| t.work.h.kind.intra());
        b.w(pack(&[
            (h.field() as usize, 1),
            ((sps.mbaff && !h.field()) as usize, 1),
            (0, 2),
            (sps.format, 2),
            ((h.reference != 0) as usize, 1),
            (pps.constrained as usize, 1),
            (pps.weighted as usize, 1),
            (pps.bipred as usize, 2),
            (1, 1),
            (sps.frame_only as usize, 1),
            (pps.transform8 as usize, 1),
            ((sps.level >= 31) as usize, 1),
            (intra as usize, 1),
        ]) as i32);
        b.b(0).b(0).w(3).d(crate::hardware::report());
    }
    fn dxva_references(b: &mut Bytes, frame: &Frame, before: &Before, t: &Task) {
        let (h, pps) = (&t.work.h, &t.work.pps);
        let frame_at = |i: usize| before.frames.get(i);
        for i in 0..16 {
            let long = |f: &Frame| ((f.long != 0) as usize) << 7;
            b.b(frame_at(i).map_or(255, |f| f.surface() as usize | long(f)));
        }
        for (k, poc) in frame.poc.into_iter().enumerate() {
            b.d(if h.side >> k & 1 != 0 { known(poc) } else { 0 });
        }
        let mut fields = 0;
        for i in 0..16 {
            for k in 0..2 {
                let f = frame_at(i).filter(|f| (f.short | f.long) >> k & 1 != 0);
                fields |= (f.is_some() as u32) << (2 * i + k);
                b.d(f.map_or(0, |f| known(f.poc[k])));
            }
        }
        b.i(pps.qs - 26).i(pps.chroma[0]).i(pps.chroma[1]);
        b.b(1).i(pps.qp - 26);
        b.b(pps.active[0] - 1).b(pps.active[1] - 1).b(0);
        (0..16).for_each(|i| {
            b.w(frame_at(i).map_or(0, Frame::index));
        });
        b.d(fields).w(0).w(h.number);
    }
    fn dxva(&self, frame: &Frame, tasks: &[Task], before: &Before) -> Option<Vec<Buffer>> {
        let sps = &*self.sps;
        let pps = &*tasks[0].work.pps;
        if before.frames.len() > 16 {
            return None;
        }
        let mut b = Bytes::default();
        self.dxva_header(&mut b, frame, tasks);
        Self::dxva_references(&mut b, frame, before, &tasks[0]);
        b.b(sps.frame_bits - 4).b(sps.poc_type as usize);
        b.b(sps.poc_bits.max(4) - 4);
        b.b((sps.poc_type == 1 && sps.delta_always_zero) as usize);
        b.b(sps.direct8 as usize).b(pps.cabac as usize);
        b.b(pps.bottom_delta as usize).b(0).b(0);
        b.b(pps.filter as usize).b(pps.redundant as usize).b(0);
        b.w(0).skip(810);
        let mut out = vec![Buffer::one(0, b.align(4).done(1040))];
        let (small, large) = self.scales(pps, true);
        out.push(Buffer::one(4, b.many(&small).many(&large).done(224)));
        let mut slices = Slices::default();
        for t in tasks {
            slices.push(&[0, 0, 1], &t.raw)
        }
        out.extend(slices.done());
        Some(out)
    }
}

#[test]
fn va_luma_and_chroma_weights_use_separate_aligned_tables() {
    let mut b = Bytes::default();
    Current::va_table(&mut b, &[[(2, -7), (4, 0), (8, 1)]], [2, 4]);
    let data = b.done(388);
    assert_eq!(&data[..4], &[1, 0, 2, 0]);
    assert_eq!(&data[66..68], &(-7i16).to_le_bytes());
    assert_eq!(&data[130..136], &[1, 0, 4, 0, 8, 0]);
    assert_eq!(&data[260..264], &[0, 0, 1, 0]);
}
