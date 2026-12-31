//! Route slice partitions to immediate decoding or a queued picture.
use super::*;

/// A partition must describe the same slice and its primary representation.
fn partition_readers<'a>(
    r: Reader<'a>,
    rest: [Option<Reader<'a>>; 2],
    partitioned: bool,
    (sps, pps): (&Sps, &Pps),
) -> ([Reader<'a>; 3], [bool; 2]) {
    let mut readers = [r; 3];
    let mut lost = [false; 2];
    if partitioned {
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
    (readers, lost)
}

impl Decoder {
    pub(super) fn slice(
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
        let Some(h) = Header::parse(&mut r, head, (&sps, &pps), false) else {
            self.refuse();
            return lenient;
        };
        if h.redundant > 0 {
            return Some(());
        }
        let (readers, lost) = partition_readers(r, rest, h.partitioned, (&sps, &pps));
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
            hurt |= !self.store.modify(&h, sps, near, (list, k)) && h.active[k] > 0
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
}

impl Work {
    /// Decode the macroblocks of a slice. Returns their number, whether they
    /// are fine and whether they used all of the data.
    pub(super) fn decode(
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
