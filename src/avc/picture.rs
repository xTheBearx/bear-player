//! Picture lifecycle, including field pairing, gap recovery and filtering.
use super::*;

impl Decoder {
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
    pub(super) fn gray(&mut self, sps: &Sps) -> Frame {
        let (mut frame, mut canvas) = self.frame(sps);
        canvas.samples.fill(levels(sps));
        frame.missing = true;
        frame
    }
    /// Prepare for a new picture.
    pub(super) fn begin(&mut self, m: &mut Media, h: &Header, sps: &Arc<Sps>) -> Option<()> {
        self.damaged = false;
        let mut fine = Some(());
        if let Some(c) = self.first.take() {
            if Arc::ptr_eq(&c.sps, sps) && h.completes(&c.h) {
                self.second_field(c, h, sps);
                return fine;
            }
            fine = self.complete(m, c)
        }
        if !self.active.as_ref().is_some_and(|a| Arc::ptr_eq(a, sps)) {
            self.activate(m, sps)?
        }

        let (size, point) = self.recovery_point(h, sps);
        self.start_picture(m, h, sps, (size, point));
        fine
    }
    fn second_field(&mut self, mut c: Current, h: &Header, sps: &Sps) {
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
    }
    fn recovery_point(&mut self, h: &Header, sps: &Sps) -> (i32, Option<i32>) {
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
        (size, point)
    }
    fn start_picture(&mut self, m: &Media, h: &Header, sps: &Arc<Sps>, gate: (i32, Option<i32>)) {
        let (size, point) = gate;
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
            let mut f = self.gap_frame(sps);
            f.poc = poc;
            f.number = number;
            f.short = 3;
            f.coded = 3;
            f.missing = true;
            f.damaged = !sps.gaps;
            self.store.frames.push(f)
        }
    }

    fn gap_frame(&mut self, sps: &Sps) -> Frame {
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
        match last.filter(|_| self.card.is_none()) {
            Some(last) => Frame::new(last.pic, self.id()),
            None => self.gray(sps),
        }
    }
}

impl Decoder {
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
    pub(super) fn end(&mut self, m: &mut Media) -> Option<()> {
        let Some(mut c) = self.current.take() else {
            return Some(());
        };
        if self.direct() {
            self.filter_picture(&mut c)
        }
        let h = &c.h;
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

    fn filter_picture(&self, c: &mut Current) {
        let (h, sps) = (&c.h, &c.sps);
        if c.done < c.total {
            c.good = false;
            c.frame.damaged = true;
            let last = self.store.frames.iter().max_by_key(|f| f.id);
            conceal(&mut c.canvas, h.side, sps, last)
        }
        let canvas = &mut c.canvas;
        for (k, grid) in canvas.grids.iter().enumerate() {
            match &mut canvas.samples {
                Samples::Narrow(p) => filter(p, (&canvas.motion[k], grid), (h, sps), k),
                Samples::Wide(p) => filter(p, (&canvas.motion[k], grid), (h, sps), k),
            }
        }
    }
    fn reset_order(&mut self, frame: &mut Frame, h: &Header) {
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
    }
    /// Reference marking for a decoded picture, section 8.2.5.
    fn mark(&mut self, c: &mut Current) {
        let (h, sps, frame) = (&c.h, &c.sps, &mut c.frame);
        let size = 1 << sps.frame_bits;
        let mut number = h.number;
        // The second field of a reference frame needs no further room.
        let partner = c.second && frame.used();
        if h.idr {
            Self::mark_idr(frame, h)
        } else if let Some(marks) = &h.marks {
            // Pictures that are unknown here were lost before.
            self.store.mark(marks, h, sps, frame);
            if frame.long & h.side == 0 {
                frame.short |= h.side
            }
            if h.resets() {
                self.reset_order(frame, h);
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
    fn mark_idr(frame: &mut Frame, h: &Header) {
        if h.long {
            frame.long |= h.side;
            frame.long_index = 0
        } else {
            frame.short |= h.side
        }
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
        let done = output::draw((&c.sps, c.frame.coded), self.size, view, (&mut planar, m));
        self.shop.tools.give(planar);
        done
    }
}

fn filter<P: Sample>(
    planes: &mut [Writer<P>; 3],
    (motion, grid): (&frame::Motion, &Grid),
    (h, sps): (&Header, &Sps),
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
    if let Some(f) = last {
        f.pic.lines.wait(sps.rows * 16)
    }
    let last = last.map(|f| &f.pic.samples);
    let count = if sps.format == 0 { 1 } else { 3 };
    for p in 0..count {
        conceal_plane(canvas, (side, sps), last, p);
    }
}
fn conceal_plane(
    canvas: &mut Canvas,
    (side, sps): (u8, &Sps),
    last: Option<&sample::Planes>,
    p: usize,
) {
    let (sx, sy) = sps.shifts();
    let sheet = if sps.separate { p } else { 0 };
    let motion = &canvas.motion[sheet];
    let size = if p == 0 {
        (16, 16)
    } else {
        (16 >> sx, 16 >> sy)
    };
    let stride = sps.cols * size.0;
    for mb in 0..sps.cols * sps.rows {
        let y = mb / sps.cols;
        if motion.slice[mb] != 0 || side != 3 && y % 2 != side as usize - 1 {
            continue;
        }
        canvas.grids[sheet].qp[mb] = 0;

        let field = side != 3 || sps.mbaff && partner_field(motion, mb, sps.cols);
        let place = block_place((mb % sps.cols, y), size, stride, field);
        let level = levels(sps)[p];
        let block = Block { place, size, level };
        restore_block(&mut canvas.samples, last, p, block);
    }
}
fn partner_field(motion: &frame::Motion, mb: usize, cols: usize) -> bool {
    // Follow the other macroblock of a pair.
    let other = if mb / cols % 2 == 0 {
        mb + cols
    } else {
        mb - cols
    };
    motion.slice[other] != 0 && motion.kind[other] & frame::FIELD != 0
}
fn block_place(
    (x, y): (usize, usize),
    (w, h): (usize, usize),
    stride: usize,
    field: bool,
) -> (usize, usize) {
    if field {
        ((y & !1) * h * stride + y % 2 * stride + x * w, stride * 2)
    } else {
        (y * h * stride + x * w, stride)
    }
}
struct Block {
    place: (usize, usize),
    size: (usize, usize),
    level: usize,
}
fn restore_block(samples: &mut Samples, last: Option<&sample::Planes>, p: usize, block: Block) {
    match samples {
        Samples::Narrow(out) => {
            let from = last.map(|f| u8::planes(f)[p].ready());
            copy(out[p].from(0), from, block)
        }
        Samples::Wide(out) => {
            let from = last.map(|f| u16::planes(f)[p].ready());
            copy(out[p].from(0), from, block)
        }
    }
}
fn copy<P: Sample>(out: &mut [P], from: Option<&[P]>, block: Block) {
    let Block {
        place: (at, step),
        size: (w, h),
        level,
    } = block;
    for y in 0..h {
        let line = at + y * step..at + y * step + w;
        match from {
            Some(p) => out[line.clone()].copy_from_slice(&p[line]),
            None => out[line].fill(P::clip(level as i32, i32::MAX)),
        }
    }
}

#[test]
fn concealment_only_fills_the_missing_field() {
    let mut out = [1u8; 8];
    let block = Block {
        place: block_place((0, 1), (2, 2), 2, true),
        size: (2, 2),
        level: 128,
    };
    copy(&mut out, None, block);
    assert_eq!(out, [1, 1, 128, 128, 1, 1, 128, 128]);
    let block = Block {
        place: block_place((0, 0), (2, 2), 2, true),
        size: (2, 2),
        level: 128,
    };
    copy(&mut out, Some(&[2, 3, 4, 5, 6, 7, 8, 9]), block);
    assert_eq!(out, [2, 3, 128, 128, 6, 7, 128, 128]);
}
