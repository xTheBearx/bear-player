// Start a picture and bind slice references before direct or queued decoding.
use super::*;
impl Decoder {
    pub(super) fn slice(&mut self, m: &mut Media, ty: usize, layer: u8, body: &[u8]) -> Option<()> {
        let leading = body.first()? & 128 != 0;
        if leading {
            self.finish(m)?;
        } else if self.current.is_none() && (self.hidden || !m.recovery) {
            // The rest of a skipped picture.
            return self.hidden.then_some(());
        }
        let key = ty >= 16;
        let fresh = key && (self.fresh || ty < 21);
        let prev = if self.current.is_some() || !fresh {
            self.prev
        } else {
            0
        };
        let mut bits = Bits::new(body);
        let h = Slice::parse(
            &mut bits,
            ty,
            |id| self.active(id),
            prev,
            self.current.as_ref().map(|c| &c.h),
            false,
        );
        let Some(h) = h else {
            if let Some(c) = &mut self.current {
                c.broken = true
            }
            self.refuse();
            return None;
        };
        if self.current.is_none() {
            self.start_slice(m, ty, layer, body, &h, fresh)?;
            if self.hidden {
                return Some(());
            }
        }
        self.schedule_slice(body, h, bits.pos / 8)
    }

    fn start_slice(
        &mut self,
        m: &mut Media,
        ty: usize,
        layer: u8,
        body: &[u8],
        h: &Slice,
        fresh: bool,
    ) -> Option<()> {
        let key = ty >= 16;
        let id = {
            let mut r = Bits::new(body);
            r.skip(1 + key as usize)?;
            r.ue()?
        };
        let p = self.parameters[id].as_ref()?.1.clone();
        let s = self.sequences[p.sequence].as_ref()?.1.clone();
        self.poc = h.poc;
        self.damaged = false;
        if key {
            self.skip = fresh && !matches!(ty, 19 | 20)
        }
        self.hidden = self.skip && matches!(ty, 8 | 9);
        if self.hidden {
            return Some(());
        }
        if fresh {
            self.fresh = false;
            self.refs.clear()
        } else if self.fresh {
            // Playback begins between random access points.
            self.fresh = false;
            self.damaged = true
        }
        if layer == 1 && !(6..=9).contains(&ty) && (key || ty % 2 == 1) {
            self.prev = h.poc
        }
        self.begin(m, ty, s, p, h.clone())?;
        Some(())
    }

    fn schedule_slice(&mut self, body: &[u8], h: Slice, offset: usize) -> Option<()> {
        let direct = matches!(self.mode, Mode::Direct);
        let c = self.current.as_mut()?;
        if h.poc != c.h.poc && !h.dependent {
            c.broken = true;
            self.refuse();
            return None;
        }
        if !h.dependent {
            c.refs = [vec![], vec![]];
            if h.kind < 2 && !select(&self.refs, &h, &mut c.refs) {
                c.broken = true;
                self.refuse();
                return None;
            }
            let mut info = SliceInfo {
                first: h.first,
                disabled: h.disabled,
                across: h.across,
                beta: h.beta,
                tc: h.tc,
                kind: h.kind,
                refs: [[(0, false); 16]; 2],
            };
            for (list, table) in c.refs.iter().zip(&mut info.refs) {
                for (r, t) in list.iter().zip(table) {
                    *t = (r.pic.poc, r.long)
                }
            }
            if c.pic.slices.len() >= Canvas::NONE as usize {
                return None;
            }
            c.pic.slices.push(info)
        } else if c.pic.slices.is_empty() {
            c.broken = true;
            self.refuse();
            return None;
        }
        let slice = c.pic.slices.len() - 1;
        if !direct {
            c.tasks.push(Task {
                refs: (!h.dependent).then(|| std::mem::take(&mut c.refs)),
                data: body.get(offset..)?.to_vec(),
                slice,
                raw: std::mem::take(&mut self.raw),
                start: 2 + offset,
                h: h.clone(),
            });
            c.h = h;
            return Some(());
        }
        c.h = h;
        let mut buffers = self.shop.tools.take::<Buffers>();
        let data = body.get(offset..)?;
        let used = c.decode(data, slice, &mut buffers, None);
        self.slices[0] += 1;
        let end = data.iter().rposition(|&v| v != 0).map_or(0, |i| i + 1);
        self.slices[1] += used.is_some_and(|n| n == end) as usize;
        let result = used.map(drop);
        if result.is_none() {
            buffers.block.fill(0);
            c.broken = true
        }
        self.shop.tools.give(buffers);
        result
    }
    fn begin(
        &mut self,
        m: &mut Media,
        ty: usize,
        s: Arc<Sequence>,
        p: Arc<Parameters>,
        h: Slice,
    ) -> Option<()> {
        let [_, _, w, height] = s.window;
        if m.w == 0 {
            m.dimensions(
                w,
                height,
                if m.fps == 1. {
                    s.fps.unwrap_or(25.)
                } else {
                    m.fps
                },
            )?;
        }
        if (self.refs.len() + 2) * s.w * s.h * 12 > 2 * crate::LIMIT {
            return None;
        }
        // Keep what the reference picture set names and stand in for the rest.
        let size = (s.w, s.h, if s.format == 0 { 1 } else { 3 });
        let fits = |c: &Image| (c.planes[0].w, c.planes[0].h, c.planes.len()) == size;
        let matches = |r: &Reference, n: &Named| {
            fits(&r.pic) && n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc
        };
        self.refs.retain(|r| h.named.iter().any(|n| matches(r, n)));
        for n in &h.named {
            if let Some(r) = self.refs.iter_mut().find(|r| matches(r, n)) {
                r.long = n.long;
                continue;
            }
            if !n.used {
                continue;
            }
            self.damaged = true;
            if !matches!(self.mode, Mode::Direct) {
                self.mode = Mode::Refuse;
                return None;
            }
            let mut pic = Canvas::new(&s, n.poc, &self.shop);
            pic.equip(Side::default());
            // The nearest known picture hides a gap better than plain grey.
            let near = self
                .refs
                .iter()
                .filter(|r| fits(&r.pic))
                .min_by_key(|r| r.pic.poc.abs_diff(n.poc));
            for (i, plane) in pic.planes.iter_mut().enumerate() {
                let out = plane.data.from(0);
                match near {
                    Some(r) if m.recovery => {
                        r.pic.lines.wait(s.h);
                        out.copy_from_slice(r.pic.planes[i].data.read(0..out.len()))
                    }
                    _ => out.fill(1 << (s.depth[i.min(1)] - 1)),
                }
            }
            pic.motion.from(0).fill(Motion::INTRA);
            self.refs.push(Reference {
                pic: pic.image.clone(),
                long: n.long,
            });
            pic.close();
        }
        let mut pic = Canvas::new(&s, h.poc, &self.shop);
        if matches!(self.mode, Mode::Direct) {
            pic.equip(*self.shop.tools.take())
        }
        let order = Order::new(&s, &p)?;
        self.current = Some(Current {
            pic,
            order,
            shown: h.shown,
            h,
            s,
            p,
            refs: [vec![], vec![]],
            saved: None,
            above: None,
            broken: false,
            tasks: vec![],
            before: if self.card.is_some() {
                self.refs.clone()
            } else {
                vec![]
            },
            ty,
        });
        Some(())
    }
}

/// Build the reference lists of a slice, H.265 8.3.4.
fn select(refs: &[Reference], h: &Slice, out: &mut [Vec<Reference>; 2]) -> bool {
    let find = |n: &Named| {
        refs.iter()
            .find(|r| n.mask.map_or(r.pic.poc, |k| r.pic.poc & k) == n.poc)
            .cloned()
    };
    let part = |f: &dyn Fn(&Named) -> bool| {
        h.named
            .iter()
            .filter(|n| n.used && f(n))
            .filter_map(find)
            .collect::<Vec<_>>()
    };
    let before = part(&|n| !n.long && n.poc < h.poc);
    let after = part(&|n| !n.long && n.poc > h.poc);
    let long = part(&|n| n.long);
    for i in 0..2 - h.kind {
        let (a, b) = if i == 0 {
            (&before, &after)
        } else {
            (&after, &before)
        };
        let all: Vec<_> = a.iter().chain(b).chain(&long).collect();
        if all.is_empty() {
            return false;
        }
        for k in 0..h.count[i] {
            let at = match &h.order[i] {
                Some(order) => order[k],
                None => k % all.len(),
            };
            let Some(&r) = all.get(at) else {
                return false;
            };
            out[i].push(r.clone())
        }
    }
    true
}
