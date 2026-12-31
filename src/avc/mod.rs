// ITU-T H.264 video. Slices are parsed and reconstructed macroblock by
// macroblock, the loop filter runs once a picture is complete, or some rows
// behind when a job decodes all of it. Frames stay in planar form until they
// are shown.
mod arith;
#[allow(unsafe_code)]
mod deblock;
mod frame;
mod hardware;
mod header;
#[allow(unsafe_code)]
mod inter;
mod intra;
mod motion;
mod params;
pub(crate) mod probe;
mod read;
mod recon;
mod sample;
mod scan;
mod sets;
mod slice;
mod switching;
mod tables;
#[cfg(test)]
mod tests;
mod transform;
mod vlc;
use super::{Media, bits::Bits, color::Chroma};
use crate::{
    codec::Shot,
    hardware::Session,
    pool::{Crew, Ticket, Writer},
};
use deblock::Trail;
use frame::{Canvas, Frame, INTRA, Order, Shop, Store};
use header::{Header, Kind};
use params::{Pps, Sps};
use read::{Reader, unescape};
use sample::{Sample, Samples, View};
use slice::{Follow, Grid, Input, Ref, Rule, Scratch, Slice};
use std::sync::{Arc, atomic::AtomicBool};
/// Shape of the pixels in a sequence parameter set.
pub(crate) fn shape(nal: &[u8]) -> Option<f64> {
    if nal.first()? & 31 != 7 {
        return None;
    }
    let mut data = vec![];
    unescape(&nal[1..], &mut data);
    Sps::parse(&mut Reader::new(&data))?.1.shape
}

impl Bits<'_> {
    pub(crate) fn ue(&mut self) -> Option<usize> {
        let mut n = 0;
        while !self.flag()? {
            n += 1;
            if n > 24 {
                return None;
            }
        }
        Some((1 << n) - 1 + self.get(n)?)
    }
    pub(crate) fn se(&mut self) -> Option<i32> {
        let n = self.ue()? as i32;
        Some(if n % 2 == 0 { -n / 2 } else { (n + 1) / 2 })
    }
}

/// A slice that is ready to be decoded.
struct Work {
    pps: Arc<Pps>,
    h: Header,
    refs: [Vec<Ref>; 2],
    poc: [i32; 2],
    /// Which motion and grid it uses.
    plane: usize,
    /// One plus its index among the slices of the frame.
    own: u32,
    legacy: bool,
}
/// A slice for later, with its data and the position after the header.
struct Task {
    work: Work,
    data: Vec<u8>,
    pos: usize,
    /// The unit as it was stored, for a card.
    raw: Vec<u8>,
}
/// How packets are treated.
#[derive(Default)]
enum Mode {
    /// Decode every slice at once.
    #[default]
    Direct,
    /// Only collect the slices of one picture, for a job.
    Collect(Option<Box<Current>>),
    /// The packet is not for a job.
    Refuse,
}
/// Working memory of a job.
#[derive(Default)]
struct Bench {
    scratch: Scratch,
    trail: Trail,
}
/// The frame or field being decoded.
struct Current {
    frame: Frame,
    canvas: Canvas,
    sps: Arc<Sps>,
    /// Collected slices of each field, or of the frame.
    passes: Vec<Vec<Task>>,
    /// The references each of them began with, for a card.
    before: Vec<hardware::Before>,
    /// Header of the first slice.
    h: Header,
    /// Decoded and expected macroblocks.
    done: usize,
    total: usize,
    /// Second field of a frame.
    second: bool,
    /// Slice types present: P and B.
    kinds: [bool; 2],
    /// The data was valid.
    good: bool,
    /// Already delivered as a single field.
    shown: bool,
    hidden: bool,
}
/// Slice data split into three units, section 7.3.2.9.
#[derive(Default)]
struct Parts {
    head: u8,
    data: [Option<Vec<u8>>; 3],
}
#[derive(Default)]
pub struct Decoder {
    /// Display order of the latest picture since the counts restarted.
    pub poc: i32,
    /// The latest picture is not meant for output.
    pub hidden: bool,
    /// The latest picture used missing references or misses data.
    pub damaged: bool,
    sets: Arc<sets::Sets>,
    scan: scan::Scan,
    active: Option<Arc<Sps>>,
    size: (usize, usize),
    shown: bool,
    store: Store,
    order: Order,
    current: Option<Current>,
    /// First field of a frame waiting for the other one.
    first: Option<Current>,
    shop: Arc<Shop>,
    mode: Mode,
    parts: Parts,
    ids: u32,
    /// Frame number of the previous reference picture.
    number: Option<i32>,
    /// A recovery point was announced with this distance.
    recovery: Option<i32>,
    /// Frame number from which pictures are correct again.
    ready: Option<i32>,
    gate: scan::Gate,
    /// Decoding continued elsewhere at least once.
    moved: bool,
    legacy: bool,
    buffer: Vec<u8>,
    /// Decodes in place of the processor.
    pub card: Option<Session>,
    /// The unit being read, for the card.
    raw: Vec<u8>,
    /// Slices decoded at once, and those of them that ended exactly with their
    /// data. Wrong parameters or damage hardly ever do.
    pub slices: [usize; 2],
}
impl Decoder {
    /// Picture size and rate, once a sequence is known.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        self.sets.shape()
    }
    /// The state between two packets, to go back to. None in the middle of a
    /// frame.
    pub fn save(&self) -> Option<Self> {
        let within = self.current.is_some() || self.first.is_some();
        if within || self.parts.data.iter().any(|p| p.is_some()) {
            return None;
        }
        Some(Self {
            sets: self.sets.clone(),
            scan: Default::default(),
            active: self.active.clone(),
            store: self.store.clone(),
            order: self.order.clone(),
            current: None,
            first: None,
            shop: self.shop.clone(),
            mode: Mode::Direct,
            parts: Default::default(),
            gate: self.gate.clone(),
            buffer: vec![],
            card: self.card.clone(),
            raw: vec![],
            ..*self
        })
    }
    /// Start a job that decodes an access unit. None if the unit needs
    /// `packet`, which the caller must then apply to the state before.
    pub fn start(
        &mut self,
        m: &mut Media,
        b: &[u8],
        size: usize,
        crew: &Crew,
        wanted: bool,
    ) -> Option<Ticket<Shot>> {
        self.mode = Mode::Collect(None);
        let done = self.packet(m, b, size);
        let Mode::Collect(Some(mut c)) = std::mem::take(&mut self.mode) else {
            return None;
        };
        done?;
        c.canvas.name();
        let (shop, m, size) = (self.shop.clone(), m.apart(), self.size);
        if let Some(card) = &self.card {
            return c.send(card, m, size, crew, wanted);
        }
        Some(crew.run(move |stop| c.run(m, size, &shop, stop, wanted)))
    }
    fn direct(&self) -> bool {
        matches!(self.mode, Mode::Direct)
    }
    /// Note something that a job cannot deal with.
    fn refuse(&mut self) {
        if !self.direct() {
            self.mode = Mode::Refuse
        }
    }
    /// Forget all pictures but keep parameter sets, before a jump.
    pub fn reset(&mut self) {
        self.current = None;
        self.first = None;
        self.parts = Default::default();
        self.store.frames.clear();
        self.order = Default::default();
        self.number = None;
        self.recovery = None;
        self.ready = None;
        self.gate = Default::default();
        self.moved = true
    }
    /// Take one unit without its start code. Pictures end with `finish`, or
    /// once all their macroblocks are present.
    pub fn nal(&mut self, m: &mut Media, nal: &[u8]) -> Option<()> {
        let Some(&head) = nal.first() else {
            return Some(());
        };
        if head & 128 != 0 {
            self.refuse();
            return m.recovery.then_some(());
        }
        let kind = head & 31;
        let fine = if matches!(kind, 3 | 4) {
            Some(())
        } else {
            self.partitions(m)
        };
        fine.and(match kind {
            1 | 5 => {
                let mut data = std::mem::take(&mut self.buffer);
                unescape(&nal[1..], &mut data);
                if self.card.is_some() {
                    self.raw = crate::hardware::trimmed(nal)
                }
                let done = self.slice(m, head, Reader::new(&data), [None; 2]);
                self.buffer = data;
                done
            }
            2..=4 => {
                self.refuse();
                let mut data = vec![];
                unescape(&nal[1..], &mut data);
                if kind == 2 {
                    self.parts.head = head
                }
                self.parts.data[kind as usize - 2] = Some(data);
                Some(())
            }
            6 => {
                self.message(&nal[1..]);
                Some(())
            }
            7 | 8 if self.sets.changes(nal) => {
                let done = self.end(m);
                Arc::make_mut(&mut self.sets).add(nal).and(done)
            }
            9..=11 => self.end(m),
            // Auxiliary pictures, scalable and multiview extensions.
            _ => Some(()),
        })
    }
    /// Supplemental enhancement information, annex D.
    fn message(&mut self, b: &[u8]) {
        let mut data = vec![];
        unescape(b, &mut data);
        for (kind, body) in messages(&data) {
            match kind {
                5 => {
                    let text = body.get(16..).unwrap_or_default();
                    if let Some(rest) = text.strip_prefix(b"x264 - core ") {
                        let n = rest
                            .iter()
                            .take_while(|v| v.is_ascii_digit())
                            .fold(0u32, |a, &v| {
                                a.saturating_mul(10).saturating_add(v as u32 - 48)
                            });
                        self.legacy = (1..151).contains(&n)
                    }
                }
                6 => self.recovery = recovery(body),
                _ => (),
            }
        }
    }
    /// Decode a slice whose data arrived in separate partitions.
    fn partitions(&mut self, m: &mut Media) -> Option<()> {
        let parts = std::mem::take(&mut self.parts);
        let [Some(a), b, c] = &parts.data else {
            return Some(());
        };
        let rest = [b, c].map(|p| p.as_ref().map(|p| Reader::new(p)));
        self.slice(m, parts.head, Reader::new(a), rest)
    }
    fn slice(
        &mut self,
        m: &mut Media,
        head: u8,
        mut r: Reader,
        rest: [Option<Reader>; 2],
    ) -> Option<()> {
        // A job takes only what is certainly fine.
        let lenient = (m.recovery && self.direct()).then_some(());
        let id = Header::set(&r);
        let known = self.sets.known(id);
        let known = known.or_else(|| Arc::make_mut(&mut self.sets).get(id));
        let Some((sps, pps)) = known else {
            self.refuse();
            return lenient;
        };
        let Some(h) = Header::parse(&mut r, head, &sps, &pps, false) else {
            self.refuse();
            return lenient;
        };
        if h.redundant > 0 {
            return Some(());
        }
        let mut readers = [r; 3];
        let mut lost = [false; 2];
        if h.partitioned {
            let id = readers[0].ue();
            for (k, part) in rest.into_iter().enumerate() {
                lost[k] = true;
                if let Some(mut r) = part {
                    let same = r.ue() == id;
                    if sps.separate {
                        r.get(2);
                    }
                    let primary = !pps.redundant || r.ue() == 0;
                    if same && primary {
                        readers[k + 1] = r;
                        lost[k] = false
                    }
                }
            }
        }
        let mut fine = Some(());
        if self.current.as_ref().is_some_and(|c| h.starts(&c.h)) {
            fine = self.end(m)
        }
        if self.current.is_none() {
            fine = fine.and(self.begin(m, &h, &sps))
        }
        let Some(c) = &self.current else {
            return fine.and(lenient);
        };
        if !Arc::ptr_eq(&c.sps, &sps) || h.first >= c.total {
            self.refuse();
            return lenient;
        }
        if h.active[0] > 0 && self.store.frames.is_empty() && !(c.second && c.frame.used()) {
            // Decoding started in the middle of a stream.
            let mut gray = self.gray(&sps);
            gray.damaged = true;
            gray.number = h.number;
            gray.coded = 3;
            gray.poc = [0; 2];
            self.store.frames.push(gray)
        }
        if !self.direct() {
            if sps.separate {
                self.refuse();
                return None;
            }
            let (data, pos) = (readers[0].data.to_vec(), readers[0].pos);
            let work = self.prepare(&sps, pps, h)?;
            let raw = std::mem::take(&mut self.raw);
            let c = self.current.as_mut()?;
            c.passes.last_mut()?.push(Task {
                work,
                data,
                pos,
                raw,
            });
            return fine;
        }
        let work = self.prepare(&sps, pps, h)?;
        let mut bench = self.shop.tools.take::<Bench>();
        let c = self.current.as_mut()?;
        let (done, good, exact) =
            work.decode(&sps, readers, lost, &mut c.canvas, &mut bench.scratch, None);
        self.shop.tools.give(bench);
        self.slices[0] += 1;
        self.slices[1] += (good && exact) as usize;
        c.frame.damaged |= !good;
        c.done += done;
        let c = self.current.as_mut()?;
        c.good &= good;
        if c.done >= c.total {
            fine = fine.and(self.end(m))
        } else if !good {
            fine = None
        }
        fine.or(lenient)
    }
    /// Find the references of a slice.
    fn prepare(&mut self, sps: &Sps, pps: Arc<Pps>, h: Header) -> Option<Work> {
        let c = self.current.as_mut()?;
        let order = c.frame.side(h.side);
        let near = (c.second && c.frame.used()).then_some(&c.frame);
        let mut lists = self.store.lists(&h, sps, near, order);
        let mut hurt = false;
        for (k, list) in lists.iter_mut().enumerate() {
            hurt |= !self.store.modify(&h, sps, near, list, k) && h.active[k] > 0
        }
        let refs: [Vec<Ref>; 2] = lists.each_ref().map(|list| {
            list.iter()
                .map(|e| {
                    let f = e.frame.map(|i| &self.store.frames[i]);
                    hurt |= f.is_some_and(|f| f.damaged);
                    let now = f.unwrap_or(&c.frame);
                    Ref {
                        pic: f.map(|f| f.pic.clone()),
                        side: e.side,
                        poc: now.poc,
                        long: now.long & e.side != 0,
                        code: now.id << 2 | e.side as u32,
                        paired: now.paired,
                        missing: now.missing,
                    }
                })
                .collect()
        });
        let plane = if sps.separate { h.plane.min(2) } else { 0 };
        let mut codes = [[u32::MAX; 32]; 2];
        for (codes, list) in codes.iter_mut().zip(&refs) {
            for (c, r) in codes.iter_mut().zip(list) {
                *c = r.code
            }
        }
        let lists = &mut c.canvas.motion[plane].lists;
        lists.push(codes);
        c.frame.damaged |= hurt;
        c.kinds[0] |= matches!(h.kind, Kind::P | Kind::Sp);
        c.kinds[1] |= h.kind == Kind::B;
        Some(Work {
            pps,
            refs,
            poc: c.frame.poc,
            plane,
            own: lists.len() as u32,
            legacy: self.legacy,
            h,
        })
    }
    /// A frame with the geometry of the active sequence.
    fn frame(&mut self, sps: &Sps) -> (Frame, Canvas) {
        let canvas = Canvas::new(sps, &self.shop);
        (Frame::new(canvas.pic.clone(), self.id()), canvas)
    }
    fn id(&mut self) -> u32 {
        self.ids = self.ids.wrapping_add(1) & 0x3fff_ffff;
        self.ids
    }
    /// A gray frame in place of one that is unknown.
    fn gray(&mut self, sps: &Sps) -> Frame {
        let (mut frame, mut canvas) = self.frame(sps);
        canvas.samples.fill(levels(sps));
        frame.missing = true;
        frame
    }
    /// Prepare for a new picture.
    fn begin(&mut self, m: &mut Media, h: &Header, sps: &Arc<Sps>) -> Option<()> {
        self.damaged = false;
        let mut fine = Some(());
        if let Some(mut c) = self.first.take() {
            if Arc::ptr_eq(&c.sps, sps) && h.completes(&c.h) {
                let k = h.side as usize - 1;
                c.frame.poc[k] = self.order.next(sps, h)[k];
                c.frame.coded = 3;
                c.second = true;
                c.passes.push(vec![]);
                if self.card.is_some() {
                    let before = hardware::Before::new(&self.store.frames, Some(&c.frame));
                    c.before.push(before)
                }
                c.done = 0;
                c.h = h.clone();
                self.current = Some(c);
                return fine;
            }
            fine = self.complete(m, c)
        }
        if !self.active.as_ref().is_some_and(|a| Arc::ptr_eq(a, sps)) {
            self.activate(m, sps)?
        }
        let size = 1 << sps.frame_bits;
        if h.idr {
            self.store.frames.clear();
            self.recovery = None;
            self.ready = None
        } else if let Some(old) = self.number
            && h.number != old
            && h.number != (old + 1) % size
        {
            self.gap(h, sps, old)
        }
        let point = self.recovery.take();
        if let Some(n) = point {
            self.ready = Some((h.number + n) % size)
        }
        let (mut frame, mut canvas) = self.frame(sps);
        if self.direct() {
            canvas.equip(&self.shop)
        }
        frame.poc = self.order.next(sps, h);
        let hidden = self.gate.hides(h, frame.order(), point, size) && !(m.recovery && self.moved);
        frame.number = h.number;
        frame.coded = h.side;
        frame.paired = h.field();
        let before = || hardware::Before::new(&self.store.frames, None);
        let total = sps.cols * sps.rows / if h.field() { 2 } else { 1 };
        self.current = Some(Current {
            frame,
            canvas,
            sps: sps.clone(),
            passes: vec![vec![]],
            before: self.card.iter().map(|_| before()).collect(),
            h: h.clone(),
            done: 0,
            total: total * if sps.separate { 3 } else { 1 },
            second: false,
            kinds: [false; 2],
            good: true,
            shown: false,
            hidden,
        });
        fine
    }
    /// Start using a sequence parameter set.
    fn activate(&mut self, m: &mut Media, sps: &Arc<Sps>) -> Option<()> {
        if sps.cols * sps.rows * sps.refs.max(1) > 3 << 20 {
            return None;
        }
        let same = self.active.as_ref().is_some_and(|a| {
            (a.cols, a.rows, a.format, a.depth, a.separate)
                == (sps.cols, sps.rows, sps.format, sps.depth, sps.separate)
        });
        if !same {
            self.store.frames.clear()
        }
        self.size = sps.size();
        // Containers know the visible size when the stream has no cropping.
        let near = |a: usize, b: usize| a <= b && a.next_multiple_of(16) == b;
        if !self.shown && sps.crop == [0; 4] && near(m.w, self.size.0) && near(m.h, self.size.1) {
            self.size = (m.w, m.h)
        }
        self.active = Some(sps.clone());
        Some(())
    }
    /// Infer the frames between two frame numbers, section 8.2.5.2.
    fn gap(&mut self, h: &Header, sps: &Sps, old: i32) {
        let size = 1 << sps.frame_bits;
        let count = (h.number - old - 1).rem_euclid(size);
        let keep = count.min(sps.refs.max(1) as i32);
        for k in count - keep..count {
            let number = (old + 1 + k) % size;
            let poc = self.order.gap(sps, number);
            self.store.slide(sps.refs, number, size);
            let newest = |s: &Store| s.frames.iter().max_by_key(|f| f.id).cloned();
            let before = newest(&self.store);
            self.store.sweep();
            if !sps.gaps && self.card.is_some() {
                // Something was lost.
                self.refuse()
            }
            // The frame looks like the last one. A card needs a frame of its
            // own.
            let last = newest(&self.store).or(before);
            let mut f = match last.filter(|_| self.card.is_none()) {
                Some(last) => Frame::new(last.pic, self.id()),
                None => self.gray(sps),
            };
            f.poc = poc;
            f.number = number;
            f.short = 3;
            f.coded = 3;
            f.missing = true;
            f.damaged = !sps.gaps;
            self.store.frames.push(f)
        }
    }
    /// Deliver what is in progress, also a field without its partner.
    pub fn finish(&mut self, m: &mut Media) -> Option<()> {
        let done = self.partitions(m);
        let done = self.end(m).and(done);
        let Some(mut c) = self.first.take() else {
            return done;
        };
        if !self.direct() {
            self.refuse();
            return None;
        }
        let shown = c.shown || self.show(m, &c).is_some();
        c.shown = true;
        self.first = Some(c);
        done.filter(|_| shown)
    }
    /// Filter and mark the current picture.
    fn end(&mut self, m: &mut Media) -> Option<()> {
        let Some(mut c) = self.current.take() else {
            return Some(());
        };
        let (h, sps) = (&c.h, &c.sps);
        if self.direct() {
            if c.done < c.total {
                c.good = false;
                c.frame.damaged = true;
                let last = self.store.frames.iter().max_by_key(|f| f.id);
                conceal(&mut c.canvas, h.side, sps, last)
            }
            let canvas = &mut c.canvas;
            for (k, grid) in canvas.grids.iter().enumerate() {
                match &mut canvas.samples {
                    Samples::Narrow(p) => filter(p, &canvas.motion[k], grid, h, sps, k),
                    Samples::Wide(p) => filter(p, &canvas.motion[k], grid, h, sps, k),
                }
            }
        }
        if self.ready == Some(h.number) {
            self.ready = None;
            c.frame.damaged = !c.good
        }
        if h.reference != 0 {
            self.mark(&mut c)
        }
        let good = c.good;
        let fine = if c.h.side == 3 || c.second {
            self.complete(m, c)
        } else {
            self.first = Some(c);
            Some(())
        };
        if good || m.recovery { fine } else { None }
    }
    /// Reference marking for a decoded picture, section 8.2.5.
    fn mark(&mut self, c: &mut Current) {
        let (h, sps, frame) = (&c.h, &c.sps, &mut c.frame);
        let size = 1 << sps.frame_bits;
        let mut number = h.number;
        // The second field of a reference frame needs no further room.
        let partner = c.second && frame.used();
        if h.idr {
            if h.long {
                frame.long |= h.side;
                frame.long_index = 0
            } else {
                frame.short |= h.side
            }
        } else if let Some(marks) = &h.marks {
            // Pictures that are unknown here were lost before.
            self.store.mark(marks, h, sps, frame);
            if frame.long & h.side == 0 {
                frame.short |= h.side
            }
            if h.resets() {
                let base = frame.side(h.side);
                for (k, poc) in frame.poc.iter_mut().enumerate() {
                    if h.side >> k & 1 != 0 {
                        *poc = poc.wrapping_sub(base)
                    }
                }
                let top = if h.side == 2 { 0 } else { frame.poc[0] };
                self.order.reset(top);
                self.gate.restart();
                frame.number = 0;
                number = 0
            }
            if !partner {
                self.store.slide(sps.refs, number, size)
            }
        } else {
            if !partner {
                self.store.slide(sps.refs, h.number, size)
            }
            frame.short |= h.side
        }
        self.number = Some(number);
        self.store.sweep()
    }
    /// Show a complete frame and keep it for reference.
    fn complete(&mut self, m: &mut Media, c: Current) -> Option<()> {
        if !self.direct() {
            // One packet has one picture.
            let one = matches!(self.mode, Mode::Collect(None));
            if !one || c.frame.coded != 3 || !c.good {
                self.mode = Mode::Refuse;
                return None;
            }
            self.present(m, &c)?;
            if c.frame.used() {
                self.store.frames.push(c.frame.clone())
            }
            self.mode = Mode::Collect(Some(Box::new(c)));
            return Some(());
        }
        // A lone field was shown before if a packet ended after it.
        let done = if c.shown && !c.second {
            Some(())
        } else {
            self.show(m, &c)
        };
        if c.frame.used() {
            self.store.frames.push(c.frame)
        }
        c.canvas.close(&self.shop);
        done
    }
    /// Note the properties of a picture for output.
    fn present(&mut self, m: &mut Media, c: &Current) -> Option<()> {
        self.damaged = c.frame.damaged;
        self.hidden = c.hidden;
        self.poc = c.frame.order();
        if self.hidden {
            return Some(());
        }
        let (w, h) = self.size;
        if !self.shown && m.frames.is_empty() {
            let fps = if m.fps == 1. {
                c.sps
                    .fps
                    .filter(|v| (0.001..=1000.).contains(v))
                    .unwrap_or(25.)
            } else {
                m.fps
            };
            m.dimensions(w, h, fps)?
        }
        self.shown = true;
        Some(())
    }
    fn show(&mut self, m: &mut Media, c: &Current) -> Option<()> {
        self.present(m, c)?;
        if self.hidden {
            return Some(());
        }
        m.first_field = c.first_field();
        if m.capture_info {
            m.info = Some(Arc::new(c.inspect()))
        }
        let mut planar = self.shop.tools.take();
        let view = c.canvas.samples.view();
        let done = draw(&c.sps, c.frame.coded, self.size, view, &mut planar, m);
        self.shop.tools.give(planar);
        done
    }
    /// Read the configuration record of MP4 and Matroska files. Returns the
    /// size of the length fields.
    pub fn config(&mut self, m: &mut Media, b: &[u8]) -> Option<usize> {
        if *b.first()? != 1 {
            return None;
        }
        let size = (*b.get(4)? as usize & 3) + 1;
        let mut count = (*b.get(5)? & 31) as usize;
        let mut p = 6;
        for group in 0..2 {
            if group == 1 {
                count = *b.get(p)? as usize;
                p += 1
            }
            for _ in 0..count {
                let n = u16::from_be_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize;
                p += 2;
                self.nal(m, b.get(p..p + n)?)?;
                p += n
            }
        }
        Some(size)
    }
    /// Decode one access unit: a frame or both its fields. `size` is the
    /// width of length prefixes, or zero for start codes. The picture is
    /// added to the frames in decoding order.
    pub fn packet(&mut self, m: &mut Media, mut b: &[u8], size: usize) -> Option<()> {
        let before = m.frames.len();
        self.hidden = false;
        let mut fine = Some(());
        let mut cut = false;
        if size == 0 {
            split(b, |nal| {
                // A lost unit does not spoil the others.
                let done = self.nal(m, nal);
                fine = fine.and(done)
            })
        } else {
            while !b.is_empty() {
                let Some(prefix) = b.get(..size) else {
                    cut = true;
                    break;
                };
                let n = prefix.iter().fold(0usize, |a, &x| a << 8 | x as usize);
                let rest = &b[size..];
                // Decode what there is of a truncated unit.
                cut |= n > rest.len();
                let n = n.min(rest.len());
                if cut && !m.recovery {
                    break;
                }
                let done = self.nal(m, &rest[..n]);
                fine = fine.and(done);
                b = &rest[n..]
            }
        }
        let fine = self.finish(m).and(fine);
        self.damaged |= cut;
        // Keep one picture if fields and frames were mixed in one packet.
        let n = m.frames.len();
        if n > before + 1 {
            m.frames.drain(before..n - 1);
        }
        let fine = fine.filter(|_| !cut).or(m.recovery.then_some(()));
        if cut {
            self.refuse()
        }
        fine.filter(|_| {
            let collected = matches!(self.mode, Mode::Collect(Some(_)));
            m.frames.len() == before + 1 || self.hidden || collected
        })
    }
}
impl Current {
    /// The field that is shown first, for interlaced sequences.
    fn first_field(&self) -> Option<usize> {
        (!self.sps.frame_only).then(|| {
            let [top, bottom] = self.frame.poc;
            if self.frame.paired && top == bottom {
                // The field decoded first.
                usize::from(self.h.side == 1)
            } else {
                usize::from(bottom < top)
            }
        })
    }
    /// Describe the picture for the inspector.
    fn inspect(&self) -> crate::FrameInfo {
        let (sps, motion) = (&self.sps, &self.canvas.motion[0]);
        let bias = 6 * (sps.depth[0] as i16 - 8);
        // Separate fields and mixed pairs have different spatial grids.
        // A card tells nothing about the blocks.
        let grid = self.canvas.grids.first();
        let grid = grid.filter(|_| !(self.h.field() || sps.mbaff));
        let blocks = grid.map_or(vec![], |grid| {
            (0..grid.qp.len())
                .map(|mb| crate::BlockInfo {
                    qp: grid.qp[mb] as i16 - bias,
                    // The central block stands for the macroblock.
                    motion: std::array::from_fn(|l| {
                        let inter = motion.slice[mb] != 0 && motion.kind[mb] & INTRA == 0;
                        (inter && motion.refs[l][mb][3] >= 0)
                            .then(|| motion.vectors[l][mb][10].map(|v| v as i32))
                    }),
                    large: motion.kind[mb] & frame::LARGE != 0,
                })
                .collect()
        });
        crate::FrameInfo {
            kind: match self.kinds {
                _ if self.h.idr => "IDR",
                [_, true] => "B",
                [true, _] => "P",
                _ => "I",
            },
            bytes: 0,
            depth: sps.depth[0],
            cols: sps.cols,
            crop: [sps.crop[0], sps.crop[2]],
            blocks,
        }
    }
    /// Decode, filter and convert a frame whose slices were collected. Rows
    /// are published as soon as they are finished.
    fn run(
        mut self,
        mut m: Media,
        size: (usize, usize),
        shop: &Arc<Shop>,
        stop: &AtomicBool,
        wanted: bool,
    ) -> Option<Shot> {
        let mut bench = shop.tools.take::<Bench>();
        self.canvas.equip(shop);
        let pic = self.canvas.pic.clone();
        let passes = std::mem::take(&mut self.passes);
        let count = passes.len();
        let mut fine = true;
        for (k, pass) in passes.into_iter().enumerate() {
            let trail = &mut bench.trail;
            trail.start(&self.sps, &pass.first()?.work.h, k + 1 == count);
            fine =
                fine && pass.into_iter().all(|t| {
                    let follow = Follow {
                        trail,
                        pic: &pic,
                        stop,
                    };
                    let mut r = Reader::new(&t.data);
                    r.pos = t.pos;
                    let (canvas, scratch) = (&mut self.canvas, &mut bench.scratch);
                    let follow = Some(follow);
                    let (r, lost) = ([r; 3], [false; 2]);
                    t.work.decode(&self.sps, r, lost, canvas, scratch, follow).1
                }) && trail.complete()
        }
        if !fine {
            shop.tools.give(bench);
            return None;
        }
        let mut shot = Shot::default();
        if !self.hidden {
            shot.field = self.first_field();
            if m.capture_info {
                shot.info = Some(Arc::new(self.inspect()))
            }
        }
        self.canvas.close(shop);
        shop.tools.give(bench);
        if self.hidden {
            return Some(shot);
        }
        let (sps, side) = (self.sps, self.frame.coded);
        let shop = shop.clone();
        shot.show(wanted, move || {
            let mut planar = shop.tools.take();
            let done = draw(&sps, side, size, pic.samples.view(), &mut planar, &mut m);
            shop.tools.give(planar);
            done.map(|_| m)
        })?;
        Some(shot)
    }
}
impl Work {
    /// Decode the macroblocks of a slice. Returns their number, whether they
    /// are fine and whether they used all of the data.
    fn decode(
        &self,
        sps: &Sps,
        readers: [Reader; 3],
        lost: [bool; 2],
        canvas: &mut Canvas,
        scratch: &mut Scratch,
        follow: Option<Follow>,
    ) -> (usize, bool, bool) {
        let h = &self.h;
        // The slice may need the samples of the first field and writes the
        // second one, so the frame stays in one piece.
        let motion = &mut canvas.motion[self.plane];
        let grid = &mut canvas.grids[self.plane];
        grid.rules.push(Rule {
            mode: h.filter,
            offsets: h.offsets,
            chroma: self.pps.chroma,
            strong: matches!(h.kind, Kind::Sp | Kind::Si),
        });
        let groups = self
            .pps
            .groups
            .as_ref()
            .map(|g| g.map(sps, h.field(), h.cycle));
        let input = Input {
            sps,
            pps: &self.pps,
            header: h,
            readers,
            lost,
            refs: &self.refs,
            groups: groups.as_deref(),
            poc: self.poc,
            legacy: self.legacy,
        };
        let own = self.own;
        match &mut canvas.samples {
            Samples::Narrow(p) => {
                let mut s = Slice::new(&input, p, motion, grid, scratch, own, follow);
                let (done, good) = s.run();
                (done, good, s.exact())
            }
            Samples::Wide(p) => {
                let mut s = Slice::new(&input, p, motion, grid, scratch, own, follow);
                let (done, good) = s.run();
                (done, good, s.exact())
            }
        }
    }
}
/// Queue the visible part of a frame for display. `side` tells which fields
/// are present.
fn draw(
    sps: &Sps,
    side: u8,
    (w, h): (usize, usize),
    planes: View,
    planar: &mut Vec<u8>,
    m: &mut Media,
) -> Option<()> {
    let depth = sps.depth[0].max(sps.depth[1]);
    let out = Output {
        sps,
        w,
        h,
        side,
        depth,
    };
    planar.clear();
    match planes {
        View::Narrow(p) => out.write(p, |v, _| [v], planar),
        View::Wide(p) => out.write(
            p,
            |v, k| (v << (depth - sps.depth[(k > 0) as usize])).to_le_bytes(),
            planar,
        ),
    }
    let signal = sps.signal.unwrap_or(m.signal);
    let chroma = match sps.format {
        2 => Chroma::C422,
        3 if signal.matrix == 0 && sps.signal.is_some() => Chroma::Rgb,
        3 => Chroma::C444,
        // Pictures without colour have neutral planes.
        _ => Chroma::C420,
    };
    m.sized_picture(planar, (w, h), depth, chroma, signal)
}
/// Call `f` for every unit of a byte stream.
fn split(b: &[u8], mut f: impl FnMut(&[u8])) {
    let mut start = None;
    let mut i = 2;
    while i < b.len() {
        if b[i] > 1 {
            i += 3
        } else if b[i] == 1 && b[i - 1] == 0 && b[i - 2] == 0 {
            if let Some(from) = start {
                f(&b[from..i - 2])
            }
            start = Some(i + 1);
            i += 3
        } else {
            i += 1
        }
    }
    if let Some(from) = start {
        f(&b[from..])
    }
}
/// Payload type and data of supplemental messages.
fn messages(data: &[u8]) -> Vec<(usize, &[u8])> {
    let mut out = vec![];
    let mut p = 0;
    let end = data.len() - read::PAD;
    while p + 2 < end {
        let mut values = [0; 2];
        for v in &mut values {
            while data[p] == 255 && p + 1 < end {
                *v += 255;
                p += 1
            }
            *v += data[p] as usize;
            p += 1
        }
        let [kind, n] = values;
        let Some(body) = data.get(p..p + n) else {
            break;
        };
        out.push((kind, body));
        p += n
    }
    out
}
/// Frames until pictures are correct after a recovery point.
fn recovery(body: &[u8]) -> Option<i32> {
    let mut data = body.to_vec();
    data.resize(body.len() + read::PAD, 0);
    let n = Reader::new(&data).ue();
    (n < 1 << 16).then_some(n as i32)
}
/// Middle gray for every plane.
fn levels(sps: &Sps) -> [usize; 3] {
    let [a, b] = sps.depth.map(|d| 1 << (d - 1));
    [a, b, b]
}
fn filter<P: Sample>(
    planes: &mut [Writer<P>; 3],
    motion: &frame::Motion,
    grid: &Grid,
    h: &Header,
    sps: &Sps,
    k: usize,
) {
    if grid.rules.iter().all(|r| r.mode == 1) {
        return;
    }
    deblock::Filter {
        planes,
        motion,
        grid,
        cols: sps.cols,
        rows: sps.rows,
        side: h.side,
        mbaff: sps.mbaff && !h.field(),
        format: sps.array(),
        luma: k,
        depth: sps.depth,
    }
    .run()
}
/// Fill missing macroblocks from an earlier picture.
fn conceal(canvas: &mut Canvas, side: u8, sps: &Sps, last: Option<&Frame>) {
    let (sx, sy) = sps.shifts();
    if let Some(f) = last {
        f.pic.lines.wait(sps.rows * 16)
    }
    let last = last.map(|f| &f.pic.samples);
    fn copy<P: Sample>(
        out: &mut [P],
        from: Option<&[P]>,
        (at, step): (usize, usize),
        (w, h): (usize, usize),
        level: usize,
    ) {
        for y in 0..h {
            let line = at + y * step..at + y * step + w;
            match from {
                Some(p) => out[line.clone()].copy_from_slice(&p[line]),
                None => out[line].fill(P::clip(level as i32, i32::MAX)),
            }
        }
    }
    let count = if sps.format == 0 { 1 } else { 3 };
    for p in 0..count {
        let sheet = if sps.separate { p } else { 0 };
        let motion = &canvas.motion[sheet];
        let (w, h) = if p == 0 {
            (16, 16)
        } else {
            (16 >> sx, 16 >> sy)
        };
        let stride = sps.cols * w;
        for mb in 0..sps.cols * sps.rows {
            let (x, y) = (mb % sps.cols, mb / sps.cols);
            if motion.slice[mb] != 0 || side != 3 && y % 2 != side as usize - 1 {
                continue;
            }
            canvas.grids[sheet].qp[mb] = 0;
            // Follow the other macroblock of a pair.
            let field = side != 3
                || sps.mbaff && {
                    let other = if y % 2 == 0 {
                        mb + sps.cols
                    } else {
                        mb - sps.cols
                    };
                    motion.slice[other] != 0 && motion.kind[other] & frame::FIELD != 0
                };
            let place = if field {
                ((y & !1) * h * stride + y % 2 * stride + x * w, stride * 2)
            } else {
                (y * h * stride + x * w, stride)
            };
            let level = levels(sps)[p];
            match &mut canvas.samples {
                Samples::Narrow(out) => {
                    let from = last.map(|f| u8::planes(f)[p].ready());
                    copy(out[p].from(0), from, place, (w, h), level)
                }
                Samples::Wide(out) => {
                    let from = last.map(|f| u16::planes(f)[p].ready());
                    copy(out[p].from(0), from, place, (w, h), level)
                }
            }
        }
    }
}
/// The visible part of a frame.
struct Output<'a> {
    sps: &'a Sps,
    w: usize,
    h: usize,
    /// Fields present. Lines of a missing field repeat the other one.
    side: u8,
    depth: usize,
}
impl Output<'_> {
    /// Write all planes as bytes.
    fn write<P: Copy, const N: usize>(
        &self,
        planes: [&[P]; 3],
        bytes: impl Fn(P, usize) -> [u8; N],
        out: &mut Vec<u8>,
    ) {
        let (sps, w, h) = (self.sps, self.w, self.h);
        let (sx, sy) = sps.shifts();
        let [left, _, top, _] = sps.crop;
        let count = if sps.format == 0 { 1 } else { 3 };
        for (k, p) in planes.iter().enumerate().take(count) {
            let (sx, sy) = if k == 0 { (0, 0) } else { (sx, sy) };
            let stride = (sps.cols * 16) >> sx;
            let width = w.div_ceil(1 << sx);
            for y in 0..h.div_ceil(1 << sy) {
                let y = (top >> sy) + y;
                let y = match self.side {
                    1 => y & !1,
                    2 => y | 1,
                    _ => y,
                };
                let line = &p[y * stride + (left >> sx)..][..width];
                let at = out.len();
                out.resize(at + width * N, 0);
                for (o, &v) in out[at..].as_chunks_mut::<N>().0.iter_mut().zip(line) {
                    *o = bytes(v, k)
                }
            }
        }
        if sps.format == 0 {
            let level = (1usize << (self.depth - 1)).to_le_bytes();
            for _ in 0..2 * w.div_ceil(2) * h.div_ceil(2) {
                out.extend_from_slice(&level[..N])
            }
        }
    }
}
