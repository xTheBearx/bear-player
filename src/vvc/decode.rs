//! Set up VVC slice decoding and retain the active reference pictures.
use super::*;

impl Decoder {
    pub(super) fn slice(&mut self, m: &mut Media, ty: usize, layer: u8, body: &[u8]) -> Option<()> {
        let mut r = Bits::new(body);
        let own = r.flag()?;
        let mut first = None;
        if own {
            self.finish(m)?;
            self.header = None;
            first = Some(Arc::new(self.picture(&mut r)?))
        } else if let Some(h) = self.header.take() {
            self.finish(m)?;
            first = Some(h)
        }
        let Some(h) = first else {
            if self.current.is_none() {
                // The rest of a skipped picture.
                return (self.hidden || m.recovery).then_some(());
            }
            let result = self.part(m, &mut r, ty, false);
            if result.is_none()
                && let Some(c) = &mut self.current
            {
                c.broken = true
            }
            return result;
        };
        let place = self.place(ty, &h)?;
        self.poc = place.poc;
        self.damaged = false;
        self.hidden = place.lost;
        if place.lost {
            return Some(());
        }
        if place.fresh {
            recycle(&mut self.refs, &mut self.spare, |_| false)
        } else if self.fresh {
            // Playback begins between random access points.
            self.damaged = true
        }
        self.fresh = false;
        self.passed(ty, layer, &h, place.poc);
        self.begin(m, ty, h)?;
        let result = self.part(m, &mut r, ty, own);
        if result.is_none()
            && let Some(c) = &mut self.current
        {
            c.broken = true
        }
        result
    }
    fn begin(&mut self, m: &mut Media, ty: usize, h: Arc<Picture>) -> Option<()> {
        let (s, p) = self.active(h.parameters)?;
        let (s, p) = (s.clone(), p.clone());
        let [_, _, w, height] = p.crop(&s)?;
        if m.w == 0 {
            let fps = if m.fps == 1. {
                s.fps.unwrap_or(25.)
            } else {
                m.fps
            };
            m.dimensions(w, height, fps)?;
        }
        if (self.refs.len() + 2) * s.w * s.h * 12 > 2 * crate::LIMIT {
            return None;
        }
        let layout = Layout::new(&s, &p)?;
        let curve = match h.lmcs {
            Some(i) => Some(Arc::new(Curve::new(self.mappings[i].as_ref()?, s.depth)?)),
            None => None,
        };
        let scaling = match h.scaling {
            Some(i) => Some(self.scalings[i].clone()?),
            None => None,
        };
        let mut pic = Canvas::new(&s, &p, self.spare.pop());
        pic.poc = self.poc;
        self.side.begin(p.w, p.h, pic.slice.len());
        let early = self.recovery.is_some_and(|n| self.poc < n);
        self.current = Some(Current {
            pic,
            layout,
            curve,
            scaling,
            shown: h.shown && !early,
            h,
            s,
            p,
            broken: false,
            ty,
        });
        Some(())
    }
    /// Decode one slice of the current picture.
    fn part(&mut self, m: &Media, r: &mut Bits, ty: usize, own: bool) -> Option<()> {
        let c = self.current.as_mut()?;
        let sh = Slice::parse(r, ty, &c.s, &c.p, &c.layout, &c.h, own)?;
        if c.pic.slices.is_empty() {
            // Pictures that no list names are not needed any more.
            let named: Vec<_> = (0..2)
                .flat_map(|i| sh.lists.named(i, &c.s, c.pic.poc))
                .collect();
            recycle(&mut self.refs, &mut self.spare, |r| {
                named.iter().any(|n| n.is(r))
            });
            for r in &mut self.refs {
                r.long |= named.iter().any(|n| n.is(r) && n.long)
            }
        }
        let data = r.data.get(r.pos.div_ceil(8)..)?;
        let index = c.pic.slices.len() as u16;
        let (info, damaged) = slice_info(&self.filters, &sh, m.recovery)?;
        self.damaged |= damaged;
        let (dx, dy) = c.s.sub();
        let refs = targets(&mut self.refs, c, &sh, m.recovery, &mut self.damaged)?;
        let mut info = info;
        for (list, table) in refs.list.iter().zip(&mut info.refs) {
            for (t, r) in list.iter().zip(table) {
                *r = (t.poc, t.long)
            }
        }
        let area = slice_area(c, &sh)?;
        let wrap = c.p.wrap.filter(|_| c.s.wrap).map_or(0, |n| {
            let unit = 1 << c.s.min;
            (c.p.w / unit).saturating_sub(n) * unit
        });
        let buffers = self.buffers.take().unwrap_or_default();
        let mut w = unit::Worker {
            c: cabac::Cabac::new(data, [Default::default(); context::COUNT]),
            s: &c.s,
            p: &c.p,
            h: &c.h,
            sh: &sh,
            l: &c.layout,
            side: &mut self.side,
            curve: c.curve.as_deref().filter(|_| sh.lmcs),
            refs,
            reader: samples::Reader {
                depth: c.s.depth,
                sub: (dx, dy),
                wrap: wrap as i32,
                collocated: c.s.collocated,
                origin: [c.pic.window[0], c.pic.window[1]],
            },
            room: buffers.room,
            plan: inter::Plan::Blocks,
            area,
            scaling: c.scaling.as_deref(),
            index,
            dx,
            dy,
            place: (0, 0),
            near: [[false; 3]; 2],
            first_row: true,
            alternatives: info.chroma.as_ref().map_or(0, |f| f.chroma.len()),
            crosses: std::array::from_fn(|i| {
                info.cross[i].as_ref().map_or(0, |f| f.cross[i].len())
            }),
            saved: None,
            palette: Default::default(),
            history: [0; 3],
            recent: vec![],
            copies: vec![],
            last_qp: sh.qp,
            pred_qp: sh.qp,
            delta: 0,
            delta_known: false,
            chroma_offset: [0; 3],
            chroma_known: false,
            linear: false,
            levels: buffers.levels,
            used: 0,
            pieces: buffers.pieces,
            work: buffers.work,
            factor: None,
            pic: &mut c.pic,
        };
        w.pic.slices.push(info);
        let result = w.slice();
        if result.is_none() {
            w.levels.fill(0)
        }
        self.buffers = Some(unit::Buffers {
            room: w.room,
            levels: w.levels,
            work: w.work,
            pieces: w.pieces,
        });
        result
    }
}

fn slice_info(
    filters: &[Option<Arc<Filters>>],
    sh: &Slice,
    recovery: bool,
) -> Option<(SliceInfo, bool)> {
    let set = |i: u8| filters[i as usize].clone();
    // Missing luma filters cost less than a missing picture.
    let mut damaged = false;
    let luma = sh.alf.luma.iter().map(|&i| {
        set(i).or_else(|| {
            damaged = true;
            recovery.then(Default::default)
        })
    });
    let luma = luma.collect::<Option<_>>()?;
    let info = SliceInfo {
        deblock: sh.deblock,
        mapped: sh.lmcs,
        kind: sh.kind,
        refs: Default::default(),
        luma,
        chroma: match sh.alf.cb || sh.alf.cr {
            true => Some(set(sh.alf.chroma)?),
            false => None,
        },
        cross: [sh.alf.cross[0].and_then(set), sh.alf.cross[1].and_then(set)],
    };
    Some((info, damaged))
}

fn slice_area(c: &Current, sh: &Slice) -> Option<[usize; 4]> {
    let part = &c.s.subpictures.get(sh.subpicture);
    let area = match part.filter(|p| p.alone) {
        Some(p) => edges(p, &c.s, &c.p),
        None => [0, 0, c.p.w, c.p.h],
    };
    let outside = |&b: &u32| {
        let (x, y) = (b as usize % c.layout.cols, b as usize / c.layout.cols);
        let (x, y) = (x << c.s.ctb, y << c.s.ctb);
        x < area[0] || y < area[1] || x >= area[2] || y >= area[3]
    };
    if sh.blocks.iter().any(outside) {
        return None;
    }
    Some(area)
}

/// Drop pictures and keep the memory of some.
fn recycle(refs: &mut Vec<Reference>, spare: &mut Vec<Canvas>, keep: impl Fn(&Reference) -> bool) {
    for r in std::mem::take(refs) {
        if keep(&r) {
            refs.push(r)
        } else if let Ok(c) = Arc::try_unwrap(r.pic)
            && spare.len() < 4
        {
            spare.push(c)
        }
    }
}
impl Named {
    fn is(&self, r: &Reference) -> bool {
        !self.layer && r.pic.poc & self.mask == self.poc
    }
}
/// Edges of a subpicture in luma samples: left, top, right and bottom.
fn edges(p: &Subpicture, s: &Sequence, q: &Parameters) -> [usize; 4] {
    let [x, y, w, h] = p.area.map(|v| v << s.ctb);
    [x, y, (x + w).min(q.w), (y + h).min(q.h)]
}
/// Find the active reference pictures of a slice, H.266 8.3.2, and stand in
/// for those that are missing.
fn targets(
    refs: &mut Vec<Reference>,
    c: &Current,
    sh: &Slice,
    recovery: bool,
    damaged: &mut bool,
) -> Option<Targets> {
    let mut out = Targets::default();
    if sh.kind == I {
        return Some(out);
    }
    let (s, p) = (&c.s, &c.p);
    let part = s.subpictures.get(sh.subpicture).filter(|p| p.alone);
    for i in 0..2 {
        for n in sh.lists.named(i, s, c.pic.poc).iter().take(sh.active[i]) {
            let known = refs.iter().find(|r| {
                n.is(r) && r.pic.planes.len() == c.pic.planes.len() && r.pic.depth == s.depth
            });
            let pic = match known {
                Some(r) => r.pic.clone(),
                None => {
                    *damaged |= c.shown;
                    let pic = stand_in(refs, c, n.poc, recovery);
                    refs.push(Reference {
                        pic: pic.clone(),
                        long: n.long,
                    });
                    pic
                }
            };
            let size = |i: usize| {
                let (a, b) = (pic.window[i + 2] as i64, c.pic.window[i + 2] as i64);
                ((a << 14) + b / 2) / b
            };
            let scale = [size(0), size(1)];
            if scale.iter().any(|v| !(1 << 11..=1 << 15).contains(v)) {
                return None;
            }
            let luma = &pic.planes[0];
            let limits = match part {
                Some(q) if pic.subpictures.len() > 1 => {
                    let [x, y, right, bottom] = edges(q, s, p);
                    if x >= luma.w || y >= luma.h {
                        return None;
                    }
                    [x, y, right.min(luma.w), bottom.min(luma.h)]
                }
                _ => [0, 0, luma.w, luma.h],
            };
            let other = !pic.fits(&c.pic)
                || pic.window != c.pic.window
                || pic.subpictures.len() != c.pic.subpictures.len();
            out.list[i].push(Target {
                poc: pic.poc,
                long: n.long,
                other,
                scale: scale.map(|v| v as i32),
                limits: limits.map(|v| v as i32),
                pic,
            })
        }
    }
    out.arrange(c.pic.poc);
    if c.h.temporal {
        let list = &out.list[!sh.collocated.0 as usize];
        let t = list.get(sh.collocated.1)?;
        out.collocated = Some(t.pic.clone()).filter(|p| p.fits(&c.pic))
    }
    Some(out)
}
/// A picture in place of one that is missing. The nearest known picture hides
/// a gap better than plain grey.
fn stand_in(refs: &[Reference], c: &Current, poc: i32, recovery: bool) -> Arc<Canvas> {
    let mut pic = Canvas::new(&c.s, &c.p, None);
    let near = refs
        .iter()
        .filter(|r| r.pic.fits(&pic))
        .min_by_key(|r| r.pic.poc.abs_diff(poc));
    for (i, plane) in pic.planes.iter_mut().enumerate() {
        match near {
            Some(r) if recovery => plane.data.copy_from_slice(&r.pic.planes[i].data),
            _ => plane.data.fill(1 << (c.s.depth - 1)),
        }
    }
    pic.poc = poc;
    Arc::new(pic)
}
