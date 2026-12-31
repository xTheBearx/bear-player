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
    /// Decode a slice segment. Returns the number of bytes used.
    pub(super) fn decode(
        &mut self,
        data: &[u8],
        slice: usize,
        buffers: &mut Buffers,
        mut trail: Option<(&mut filter::Trail, &AtomicBool)>,
    ) -> Option<usize> {
        let (s, p, h) = (&*self.s, &*self.p, &self.h);
        let table = self.pic.slices[slice].refs;
        let l = s.ctb;
        let cols = self.pic.ctbs;
        let start = self.order.position[h.segment] as usize;
        let clean = context::initial(h.init, h.qp);
        let mut w = Worker {
            r: Cabac::new(data, clean, [0; 4]),
            s,
            p,
            h,
            refs: &self.refs,
            table,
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
        if h.dependent {
            let last = self.saved.as_ref()?;
            w.r.contexts = last.contexts;
            w.r.rice = last.rice;
            w.qp = last.qp
        }
        // The row above may belong to an earlier segment of this slice.
        let mut above = self.above.take();
        for at in start..self.order.blocks.len() {
            let (address, tile) = self.order.blocks[at];
            let address = address as usize;
            let (col, row) = (address % cols, address / cols);
            let [left, right, _, _] = self.order.tiles[tile as usize];
            w.tile = tile;
            let enters = at == 0 || self.order.blocks[at - 1].1 != tile;
            let wraps = p.sync && col == left;
            if enters || wraps {
                let inherit = w.inherits_row(enters, (col, row), right, address, cols);
                w.enter_row(
                    at != start,
                    clean,
                    if inherit { above.as_ref() } else { None },
                );
            }
            if trail.is_some() && w.pic.slice.all()[address] != Canvas::NONE {
                return None;
            }
            w.pic.slice.from(address)[0] = w.slice;
            w.pic.tile[address] = tile;
            w.offsets(col, row);
            w.tree(col << l, row << l, l)?;
            if p.sync && col == left + 1 {
                above = Some(Saved {
                    contexts: w.r.contexts,
                    rice: w.r.rice,
                    qp: 0,
                })
            }
            let done = w.r.terminate();
            if w.r.exhausted() {
                w.pic.slice.from(address)[0] = Canvas::NONE;
                return None;
            }
            if let Some((trail, stop)) = &mut trail
                && trail.step(row)
            {
                trail.advance(s, p, w.pic);
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
            }
            if done {
                let used = w.r.position();
                self.saved = Some(Saved {
                    contexts: w.r.contexts,
                    rice: w.r.rice,
                    qp: w.qp,
                });
                self.above = above;
                return Some(used);
            }

            let edge = self.order.ends_substream(at, tile, p.sync, cols)?;
            if edge && !w.r.terminate() {
                return None;
            }
        }
        None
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
        pic.slices.push(SliceInfo {
            first: usize::MAX,
            disabled: true,
            across: false,
            beta: 0,
            tc: 0,
            kind: 2,
            refs: [[(0, false); 16]; 2],
        });
        let index = pic.slices.len() - 1;
        let n = 1 << self.s.ctb;
        for k in 0..pic.slice.rows().len() {
            if pic.slice.all()[k] != Canvas::NONE {
                continue;
            }
            pic.slice.from(k)[0] = index as u16;
            let (x, y) = (k % pic.ctbs * n, k / pic.ctbs * n);
            for j in y / 4..((y + n) / 4).min(pic.info.len() / pic.cols) {
                let range = j * pic.cols + x / 4..j * pic.cols + ((x + n) / 4).min(pic.cols);
                pic.info[range.clone()].fill(Canvas::INTRA);
                pic.qp[range.clone()].fill(0);
                pic.depth[range.clone()].fill(0);
                pic.motion.from(range.start)[..range.len()].fill(Motion::INTRA)
            }
            let (dx, dy) = self.s.sub();
            for (c, plane) in pic.planes.iter_mut().enumerate() {
                let (dx, dy) = if c == 0 { (1, 1) } else { (dx, dy) };
                let (x0, x1) = (x / dx, ((x + n) / dx).min(plane.w));
                for j in y / dy..((y + n) / dy).min(plane.h) {
                    let range = j * plane.stride + x0..j * plane.stride + x1;
                    let out = &mut plane.data.from(range.start)[..range.len()];
                    match near {
                        Some(r) => out.copy_from_slice(r.pic.planes[c].data.read(range)),
                        None => out.fill(1 << (self.s.depth[c.min(1)] - 1)),
                    }
                }
            }
        }
    }
    /// Describe the picture for the frame inspector, by 16x16 blocks.
    pub(super) fn info(&self) -> Arc<crate::FrameInfo> {
        let pic = &self.pic;
        let cols = self.s.w.div_ceil(16);
        let rows = self.s.h.div_ceil(16);
        // A card tells nothing about the blocks.
        let known = if pic.qp.is_empty() { 0 } else { cols * rows };
        let blocks = (0..known)
            .map(|i| {
                let (x, y) = (i % cols * 16, i / cols * 16);
                let at = pic.cell((x + 8).min(self.s.w - 1), (y + 8).min(self.s.h - 1));
                let m = pic.motion.all()[at];
                crate::BlockInfo {
                    qp: pic.qp[at] as i16,
                    motion: std::array::from_fn(|k| {
                        (m.refs[k] >= 0).then(|| [m.v[k].x as i32, m.v[k].y as i32])
                    }),
                    large: pic.depth[at] == 0,
                }
            })
            .collect();
        let kind = pic.slices.iter().map(|s| s.kind).min().unwrap_or(2);
        Arc::new(crate::FrameInfo {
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
}

impl Worker<'_> {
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
        cols: usize,
    ) -> bool {
        !enters && row > 0 && col + 1 < right && self.reaches(address - cols + 1)
    }
}
impl Order {
    fn ends_substream(&self, at: usize, tile: u16, sync: bool, cols: usize) -> Option<bool> {
        let &(next, other) = self.blocks.get(at + 1)?;
        Some(other != tile || sync && next as usize % cols == self.tiles[other as usize][0])
    }
}
