// Decode HEVC coding tree blocks and publish finished rows to consumers.
use super::*;
impl Current {
    /// Decode, filter and convert a picture whose slices were collected.
    /// Rows are published as soon as they are finished.
    pub(super) fn run(
        mut self,
        mut m: Media,
        shop: &Shop,
        stop: &AtomicBool,
        wanted: bool,
    ) -> Option<Shot> {
        let fine = self.run_tasks(shop, stop);
        let mut shot = Shot::default();
        if fine && self.shown && m.capture_info {
            shot.info = Some(self.info())
        }
        let image = self.pic.image.clone();
        shop.tools.give(Box::new(self.pic.close()));
        if !fine {
            return None;
        }
        if self.shown {
            let s = self.s;
            shot.show(wanted, move || {
                output(&s, &image.planes, |p| p.data.read(0..p.data.len()), &mut m)?;
                Some(m)
            })?
        }
        Some(shot)
    }
    fn run_tasks(&mut self, shop: &Shop, stop: &AtomicBool) -> bool {
        let mut buffers = shop.tools.take::<Buffers>();
        self.pic.equip(*shop.tools.take());
        let mut trail = std::mem::take(&mut buffers.trail);
        let tasks = std::mem::take(&mut self.tasks);
        trail.start(&self.pic, tasks.iter().any(|t| t.h.sao.contains(&true)));
        let mut fine = true;
        for t in tasks {
            self.h = t.h;
            if let Some(refs) = t.refs {
                self.refs = refs
            }
            let trail = Some((&mut trail, stop));
            fine = self.decode(&t.data, t.slice, &mut buffers, trail).is_some();
            if !fine {
                buffers.block.fill(0);
                break;
            }
        }
        fine &= trail.complete();
        buffers.trail = trail;
        shop.tools.give(buffers);
        fine
    }
    /// Decode a slice segment. Returns the number of bytes used.
    pub(super) fn decode(
        &mut self,
        data: &[u8],
        slice: usize,
        buffers: &mut Buffers,
        trail: Option<(&mut filter::Trail, &AtomicBool)>,
    ) -> Option<usize> {
        let (s, p, h) = (&*self.s, &*self.p, &self.h);
        let clean = context::initial(h.init, h.qp);
        let mut w = Worker {
            r: Cabac::new(data, clean, [0; 4]),
            s,
            p,
            h,
            refs: &self.refs,
            table: self.pic.slices[slice].refs,
            forward: self.refs.iter().flatten().all(|r| r.pic.poc <= h.poc),
            pic: &mut self.pic,
            slice: slice as u16,
            tile: 0,
            qp: h.qp,
            predicted: &mut buffers.predicted,
            block: &mut buffers.block,
            luma: &mut buffers.luma,
            state: Default::default(),
        };
        let state = (&mut self.saved, &mut self.above);
        w.segment(&self.order, clean, state, trail)
    }
    /// Fill blocks no slice covered from the nearest reference picture.
    pub(super) fn conceal(&mut self, refs: &[Reference]) {
        let pic = &mut self.pic;
        let poc = pic.image.poc;
        let near = refs
            .iter()
            .filter(|r| {
                r.pic.planes.len() == pic.planes.len()
                    && r.pic.planes[0].data.len() == pic.planes[0].data.rows().len()
            })
            .min_by_key(|r| r.pic.poc.abs_diff(poc));
        if let Some(r) = near {
            r.pic.lines.wait(self.s.h)
        }
        pic.conceal_blocks(&self.s, near);
    }
    /// Describe the picture for the frame inspector, by 16x16 blocks.
    pub(super) fn info(&self) -> Arc<crate::inspection::FrameInfo> {
        let pic = &self.pic;
        let cols = self.s.w.div_ceil(16);
        let rows = self.s.h.div_ceil(16);
        // A card tells nothing about the blocks.
        let known = if pic.qp.is_empty() { 0 } else { cols * rows };
        let blocks = (0..known).map(|i| self.block_info(i, cols)).collect();
        let kind = pic.slices.iter().map(|s| s.kind).min().unwrap_or(2);
        Arc::new(crate::inspection::FrameInfo {
            kind: match kind {
                0 => "B",
                1 => "P",
                _ if matches!(self.ty, 19 | 20) => "IDR",
                _ => "I",
            },
            bytes: 0,
            depth: self.s.depth[0],
            cols,
            crop: [self.s.window[0], self.s.window[1]],
            blocks,
        })
    }
    fn block_info(&self, i: usize, cols: usize) -> crate::inspection::BlockInfo {
        let pic = &self.pic;
        let (x, y) = (i % cols * 16, i / cols * 16);
        let at = pic.cell((x + 8).min(self.s.w - 1), (y + 8).min(self.s.h - 1));
        let m = pic.motion.all()[at];
        crate::inspection::BlockInfo {
            qp: pic.qp[at] as i16,
            motion: std::array::from_fn(|k| {
                (m.refs[k] >= 0).then(|| [m.v[k].x as i32, m.v[k].y as i32])
            }),
            large: pic.depth[at] == 0,
        }
    }
}
impl Canvas {
    fn conceal_blocks(&mut self, s: &Sequence, near: Option<&Reference>) {
        self.slices.push(SliceInfo {
            first: usize::MAX,
            disabled: true,
            across: false,
            beta: 0,
            tc: 0,
            kind: 2,
            refs: [[(0, false); 16]; 2],
        });
        let index = self.slices.len() - 1;
        let n = 1 << s.ctb;
        for k in 0..self.slice.rows().len() {
            if self.slice.all()[k] != Canvas::NONE {
                continue;
            }
            self.slice.from(k)[0] = index as u16;
            let (x, y) = (k % self.ctbs * n, k / self.ctbs * n);
            self.fill_gap(s, (x, y, n), near)
        }
    }
    fn fill_gap(
        &mut self,
        s: &Sequence,
        (x, y, n): (usize, usize, usize),
        near: Option<&Reference>,
    ) {
        for j in y / 4..((y + n) / 4).min(self.info.len() / self.cols) {
            let range = j * self.cols + x / 4..j * self.cols + ((x + n) / 4).min(self.cols);
            self.info[range.clone()].fill(Canvas::INTRA);
            self.qp[range.clone()].fill(0);
            self.depth[range.clone()].fill(0);
            self.motion.from(range.start)[..range.len()].fill(Motion::INTRA)
        }
        let (dx, dy) = s.sub();
        for (c, plane) in self.planes.iter_mut().enumerate() {
            let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
            let (x0, x1) = (x / dx, ((x + n) / dx).min(plane.w));
            for j in y / dy..((y + n) / dy).min(plane.h) {
                let range = j * plane.stride + x0..j * plane.stride + x1;
                let out = &mut plane.data.from(range.start)[..range.len()];
                match near {
                    Some(r) => out.copy_from_slice(r.pic.planes[c].data.read(range)),
                    None => out.fill(1 << (s.depth[c.min(1)] - 1)),
                }
            }
        }
    }
}
struct Place {
    address: usize,
    tile: u16,
    col: usize,
    row: usize,
    left: usize,
    right: usize,
    enters: bool,
}
impl Order {
    fn place(&self, at: usize, cols: usize) -> Place {
        let (address, tile) = self.blocks[at];
        let address = address as usize;
        let (col, row) = (address % cols, address / cols);
        let [left, right, _, _] = self.tiles[tile as usize];
        let enters = at == 0 || self.blocks[at - 1].1 != tile;
        Place {
            address,
            tile,
            col,
            row,
            left,
            right,
            enters,
        }
    }
}
impl Worker<'_> {
    fn segment(
        &mut self,
        order: &Order,
        clean: [u8; context::COUNT],
        (saved, previous): (&mut Option<Saved>, &mut Option<Saved>),
        mut trail: Option<(&mut filter::Trail, &AtomicBool)>,
    ) -> Option<usize> {
        let start = order.position[self.h.segment] as usize;
        let cols = self.pic.ctbs;
        self.resume_state(saved.as_ref())?;
        let mut above = previous.take();
        for at in start..order.blocks.len() {
            let place = order.place(at, cols);
            self.prepare_block(&place, at != start, clean, above.as_ref());
            let done = self.decode_block(&place, &mut above, trail.is_some())?;
            self.publish_block(place.row, &mut trail)?;
            if done {
                let used = self.r.position();
                *saved = Some(self.snapshot(self.qp));
                *previous = above;
                return Some(used);
            }
            if order.ends_substream(at, place.tile, self.p.sync, cols)? && !self.r.terminate() {
                return None;
            }
        }
        None
    }
    fn resume_state(&mut self, saved: Option<&Saved>) -> Option<()> {
        if self.h.dependent {
            let last = saved?;
            self.r.contexts = last.contexts;
            self.r.rice = last.rice;
            self.qp = last.qp
        }
        Some(())
    }
    fn snapshot(&self, qp: i32) -> Saved {
        Saved {
            contexts: self.r.contexts,
            rice: self.r.rice,
            qp,
        }
    }
    fn prepare_block(
        &mut self,
        place: &Place,
        restart: bool,
        clean: [u8; context::COUNT],
        above: Option<&Saved>,
    ) {
        let Place {
            col,
            row,
            left,
            right,
            address,
            tile,
            enters,
        } = *place;
        self.tile = tile;
        if enters || self.p.sync && col == left {
            let inherit = self.inherits_row(enters, (col, row), right, address);
            self.enter_row(restart, clean, if inherit { above } else { None });
        }
    }
    fn decode_block(
        &mut self,
        place: &Place,
        above: &mut Option<Saved>,
        publishing: bool,
    ) -> Option<bool> {
        let (address, col, row) = (place.address, place.col, place.row);
        let l = self.s.ctb;
        if publishing && self.pic.slice.all()[address] != Canvas::NONE {
            return None;
        }
        self.pic.slice.from(address)[0] = self.slice;
        self.pic.tile[address] = place.tile;
        self.offsets(col, row);
        self.tree(col << l, row << l, l)?;
        if self.p.sync && col == place.left + 1 {
            *above = Some(self.snapshot(0));
        }
        let done = self.r.terminate();
        if self.r.exhausted() {
            self.pic.slice.from(address)[0] = Canvas::NONE;
            return None;
        }

        Some(done)
    }
    fn publish_block(
        &mut self,
        row: usize,
        trail: &mut Option<(&mut filter::Trail, &AtomicBool)>,
    ) -> Option<()> {
        if let Some((trail, stop)) = trail
            && trail.step(row)
        {
            trail.advance(self.s, self.p, self.pic);
            if stop.load(Ordering::Relaxed) {
                return None;
            }
        }
        Some(())
    }
    fn enter_row(&mut self, restart: bool, clean: [u8; context::COUNT], above: Option<&Saved>) {
        if restart {
            self.r.restart(self.r.position())
        }
        self.qp = self.h.qp;
        if let Some(row) = above {
            self.r.contexts = row.contexts;
            self.r.rice = row.rice;
        } else {
            self.r.contexts = clean;
            self.r.rice = [0; 4];
        }
    }
}

impl Worker<'_> {
    fn inherits_row(
        &self,
        enters: bool,
        (col, row): (usize, usize),
        right: usize,
        address: usize,
    ) -> bool {
        !enters && row > 0 && col + 1 < right && self.reaches(address - self.pic.ctbs + 1)
    }
}
impl Order {
    fn ends_substream(&self, at: usize, tile: u16, sync: bool, cols: usize) -> Option<bool> {
        let &(next, other) = self.blocks.get(at + 1)?;
        Some(other != tile || sync && next as usize % cols == self.tiles[other as usize][0])
    }
}

#[test]
fn wavefront_and_tile_substreams_use_distinct_restart_rules() {
    let order = Order {
        blocks: vec![(0, 0), (1, 0), (4, 0), (2, 1)],
        position: vec![],
        tiles: vec![[0, 2, 0, 2], [2, 4, 0, 2]],
    };
    assert_eq!(order.ends_substream(0, 0, true, 4), Some(false));
    assert_eq!(order.ends_substream(1, 0, true, 4), Some(true));
    assert_eq!(order.ends_substream(1, 0, false, 4), Some(false));
    assert_eq!(order.ends_substream(2, 0, false, 4), Some(true));
    assert_eq!(order.ends_substream(3, 1, false, 4), None);
    assert!(!order.place(2, 4).enters);
    assert!(order.place(3, 4).enters);
}
