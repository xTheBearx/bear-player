//! Route slice partitions to immediate decoding or a queued picture.
use super::*;

type Unit<'a> = (u8, Reader<'a>);
type Residuals<'a> = [Option<Reader<'a>>; 2];
/// A partition must describe the same slice and its primary representation.
fn partition_readers<'a>(
    r: Reader<'a>,
    rest: Residuals<'a>,
    partitioned: bool,
    (sps, pps): (&Sps, &Pps),
) -> ([Reader<'a>; 3], [bool; 2]) {
    let mut readers = [r; 3];
    let mut lost = [false; 2];
    if !partitioned {
        return (readers, lost);
    }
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
    (readers, lost)
}

impl Decoder {
    fn slice_header(&mut self, r: &mut Reader, head: u8) -> Option<(Header, sets::Pair)> {
        let id = Header::set(r);
        let known = self.sets.known(id);
        let known = known.or_else(|| Arc::make_mut(&mut self.sets).get(id));

        let (sps, pps) = known?;
        let h = Header::parse(r, head, (&sps, &pps), false)?;
        Some((h, (sps, pps)))
    }
    fn start_slice(&mut self, m: &mut Media, h: &Header, sps: &Arc<Sps>) -> Option<()> {
        let mut fine = Some(());
        if self.current.as_ref().is_some_and(|c| h.starts(&c.h)) {
            fine = self.end(m)
        }
        if self.current.is_none() {
            fine = fine.and(self.begin(m, h, sps))
        }

        fine
    }
    fn missing_reference(&mut self, h: &Header, sps: &Sps) {
        let Some(c) = &self.current else {
            return;
        };
        if h.active[0] > 0 && self.store.frames.is_empty() && !(c.second && c.frame.used()) {
            // Decoding started in the middle of a stream.
            let mut gray = self.gray(sps);
            gray.damaged = true;
            gray.number = h.number;
            gray.coded = 3;
            gray.poc = [0; 2];
            self.store.frames.push(gray)
        }
    }
    pub(super) fn slice(&mut self, m: &mut Media, unit: Unit, rest: Residuals) -> Option<()> {
        let (head, mut r) = unit;
        // A job takes only what is certainly fine.
        let lenient = (m.recovery && self.direct()).then_some(());
        let Some((h, (sps, pps))) = self.slice_header(&mut r, head) else {
            self.refuse();
            return lenient;
        };
        if h.redundant > 0 {
            return Some(());
        }
        let (readers, lost) = partition_readers(r, rest, h.partitioned, (&sps, &pps));
        let fine = self.start_slice(m, &h, &sps);
        let Some(c) = &self.current else {
            return fine.and(lenient);
        };
        if !Arc::ptr_eq(&c.sps, &sps) || h.first >= c.total {
            self.refuse();
            return lenient;
        }
        self.missing_reference(&h, &sps);
        if !self.direct() {
            self.queue_slice((&sps, pps), h, readers[0])?;
            return fine;
        }
        let work = self.prepare(&sps, pps, h)?;
        let good = self.direct_slice(work, &sps, (readers, lost))?;
        self.finish_slice(m, good, fine, lenient)
    }
    fn queue_slice(&mut self, (sps, pps): (&Sps, Arc<Pps>), h: Header, r: Reader) -> Option<()> {
        if sps.separate {
            self.refuse();
            return None;
        }
        let (data, pos) = (r.data.to_vec(), r.pos);
        let work = self.prepare(sps, pps, h)?;
        let raw = std::mem::take(&mut self.raw);
        let c = self.current.as_mut()?;
        c.passes.last_mut()?.push(Task {
            work,
            data,
            pos,
            raw,
        });

        Some(())
    }
    fn direct_slice(
        &mut self,
        work: Work,
        sps: &Sps,
        data: ([Reader; 3], [bool; 2]),
    ) -> Option<bool> {
        let mut bench = self.shop.tools.take::<Bench>();
        let c = self.current.as_mut()?;
        let (done, good, exact) = work.decode(sps, data, (&mut c.canvas, &mut bench.scratch), None);
        self.shop.tools.give(bench);
        self.slices[0] += 1;
        self.slices[1] += (good && exact) as usize;
        c.frame.damaged |= !good;
        c.done += done;

        Some(good)
    }
    fn finish_slice(
        &mut self,
        m: &mut Media,
        good: bool,
        mut fine: Option<()>,
        lenient: Option<()>,
    ) -> Option<()> {
        let c = self.current.as_mut()?;
        c.good &= good;
        if c.done >= c.total {
            fine = fine.and(self.end(m))
        } else if !good {
            fine = None
        }
        fine.or(lenient)
    }

    fn references(&self, c: &Current, h: &Header, sps: &Sps) -> ([Vec<Ref>; 2], bool) {
        let order = c.frame.side(h.side);
        let near = (c.second && c.frame.used()).then_some(&c.frame);
        let mut lists = self.store.lists(h, sps, near, order);
        let mut hurt = false;
        for (k, list) in lists.iter_mut().enumerate() {
            hurt |= !self.store.modify(h, sps, near, (list, k)) && h.active[k] > 0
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
        (refs, hurt)
    }
    /// Find the references of a slice.
    fn prepare(&mut self, sps: &Sps, pps: Arc<Pps>, h: Header) -> Option<Work> {
        let (refs, hurt) = self.references(self.current.as_ref()?, &h, sps);
        let c = self.current.as_mut()?;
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
}

impl Work {
    fn filter_rule(&self) -> Rule {
        let h = &self.h;
        Rule {
            mode: h.filter,
            offsets: h.offsets,
            chroma: self.pps.chroma,
            strong: matches!(h.kind, Kind::Sp | Kind::Si),
        }
    }
    /// Decode the macroblocks of a slice. Returns their number, whether they
    /// are fine and whether they used all of the data.
    pub(super) fn decode(
        &self,
        sps: &Sps,
        data: ([Reader; 3], [bool; 2]),
        destination: (&mut Canvas, &mut Scratch),
        follow: Option<Follow>,
    ) -> (usize, bool, bool) {
        let (canvas, scratch) = destination;
        let (readers, lost) = data;
        canvas.grids[self.plane].rules.push(self.filter_rule());
        let groups = self
            .pps
            .groups
            .as_ref()
            .map(|g| g.map(sps, self.h.field(), self.h.cycle));
        let input = Input {
            sps,
            pps: &self.pps,
            header: &self.h,
            readers,
            lost,
            refs: &self.refs,
            groups: groups.as_deref(),
            poc: self.poc,
            legacy: self.legacy,
        };

        self.decode_input(&input, canvas, scratch, follow)
    }
    fn decode_input(
        &self,
        input: &Input,
        canvas: &mut Canvas,
        scratch: &mut Scratch,
        follow: Option<Follow>,
    ) -> (usize, bool, bool) {
        // The slice may need the samples of the first field and writes the
        // second one, so the frame stays in one piece.
        let motion = &mut canvas.motion[self.plane];
        let grid = &mut canvas.grids[self.plane];
        let own = self.own;
        match &mut canvas.samples {
            Samples::Narrow(p) => {
                let mut s = Slice::new(input, (p, motion, grid, scratch), (own, follow));
                let (done, good) = s.run();
                (done, good, s.exact())
            }
            Samples::Wide(p) => {
                let mut s = Slice::new(input, (p, motion, grid, scratch), (own, follow));
                let (done, good) = s.run();
                (done, good, s.exact())
            }
        }
    }
}
