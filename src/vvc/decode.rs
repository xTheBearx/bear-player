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
            return self.decode_part(m, &mut r, ty, false);
        };
        self.first_slice(m, (ty, layer), h, (&mut r, own))
    }
    fn first_slice(
        &mut self,
        m: &mut Media,
        (ty, layer): (usize, u8),
        h: Arc<Picture>,
        (r, own): (&mut Bits, bool),
    ) -> Option<()> {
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
        self.decode_part(m, r, ty, own)
    }
    fn decode_part(&mut self, m: &Media, r: &mut Bits, ty: usize, own: bool) -> Option<()> {
        let result = self.part(m, r, ty, own);
        if result.is_none()
            && let Some(c) = &mut self.current
        {
            c.broken = true
        }
        result
    }
    fn layout(&self, m: &mut Media, s: &Sequence, p: &Parameters) -> Option<Layout> {
        let [_, _, w, height] = p.crop(s)?;
        if m.w == 0 {
            let fps = if m.fps == 1. {
                s.fps.unwrap_or(25.)
            } else {
                m.fps
            };
            m.dimensions(w, height, fps)?;
        }
        if (self.refs.len() + 2) * s.w * s.h * 12 > 2 * crate::binary::LIMIT {
            return None;
        }
        Layout::new(s, p)
    }
    fn begin(&mut self, m: &mut Media, ty: usize, h: Arc<Picture>) -> Option<()> {
        let (s, p) = self.active(h.parameters)?;
        let (s, p) = (s.clone(), p.clone());
        let layout = self.layout(m, &s, &p)?;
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
        let sh = Slice::parse(r, (ty, own), (&c.s, &c.p), (&c.layout, &c.h))?;
        if c.pic.slices.is_empty() {
            retain(c, &sh, &mut self.refs, &mut self.spare);
        }
        let data = r.data.get(r.pos.div_ceil(8)..)?;
        let index = c.pic.slices.len() as u16;
        let (mut info, damaged) = slice_info(&self.filters, &sh, m.recovery)?;
        self.damaged |= damaged;
        let refs = targets(&mut self.refs, c, &sh, (m.recovery, &mut self.damaged))?;
        record_targets(&mut info, &refs);
        let area = slice_area(c, &sh)?;

        let state = slice_state(&sh, &info);
        let task = Task {
            data,
            sh: &sh,
            refs,
            index,
            area,
            state,
        };
        let buffers = self.buffers.take().unwrap_or_default();
        let mut w = task.worker(c, &mut self.side, buffers);
        w.pic.slices.push(info);
        let result = w.slice();
        self.buffers = Some(reclaim(w, result.is_none()));
        result
    }
}
fn retain(c: &Current, sh: &Slice, refs: &mut Vec<Reference>, spare: &mut Vec<Canvas>) {
    // Pictures that no list names are not needed any more.
    let named: Vec<_> = (0..2)
        .flat_map(|i| sh.lists.named(i, &c.s, c.pic.poc))
        .collect();
    recycle(refs, spare, |r| named.iter().any(|n| n.is(r)));
    for r in refs {
        r.long |= named.iter().any(|n| n.is(r) && n.long)
    }
}
fn record_targets(info: &mut SliceInfo, refs: &Targets) {
    for (list, table) in refs.list.iter().zip(&mut info.refs) {
        for (t, r) in list.iter().zip(table) {
            *r = (t.poc, t.long)
        }
    }
}
fn reader(c: &Current) -> samples::Reader {
    let wrap = c.p.wrap.filter(|_| c.s.wrap).map_or(0, |n| {
        let unit = 1 << c.s.min;
        (c.p.w / unit).saturating_sub(n) * unit
    });
    samples::Reader {
        depth: c.s.depth,
        sub: c.s.sub(),
        wrap: wrap as i32,
        collocated: c.s.collocated,
        origin: [c.pic.window[0], c.pic.window[1]],
    }
}
fn slice_state(sh: &Slice, info: &SliceInfo) -> unit::SliceState {
    unit::SliceState {
        first_row: true,
        alternatives: info.chroma.as_ref().map_or(0, |f| f.chroma.len()),
        crosses: std::array::from_fn(|i| info.cross[i].as_ref().map_or(0, |f| f.cross[i].len())),
        last_qp: sh.qp,
        pred_qp: sh.qp,
        ..Default::default()
    }
}
struct Task<'a> {
    data: &'a [u8],
    sh: &'a Slice,
    refs: Targets,
    index: u16,
    area: [usize; 4],
    state: unit::SliceState,
}
impl<'a> Task<'a> {
    fn worker(self, c: &'a mut Current, side: &'a mut Side, b: unit::Buffers) -> unit::Worker<'a> {
        let reader = reader(c);
        let (dx, dy) = reader.sub;
        unit::Worker {
            c: cabac::Cabac::new(self.data, [Default::default(); context::COUNT]),
            s: &c.s,
            p: &c.p,
            h: &c.h,
            sh: self.sh,
            l: &c.layout,
            side,
            curve: c.curve.as_deref().filter(|_| self.sh.lmcs),
            refs: self.refs,
            reader,
            state: self.state,
            room: b.room,
            plan: inter::Plan::Blocks,
            area: self.area,
            scaling: c.scaling.as_deref(),
            index: self.index,
            dx,
            dy,
            levels: b.levels,
            used: 0,
            pieces: b.pieces,
            work: b.work,
            pic: &mut c.pic,
        }
    }
}
fn reclaim(mut w: unit::Worker, broken: bool) -> unit::Buffers {
    if broken {
        w.levels.fill(0)
    }
    unit::Buffers {
        room: w.room,
        levels: w.levels,
        work: w.work,
        pieces: w.pieces,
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

fn reference(
    refs: &mut Vec<Reference>,
    c: &Current,
    n: &Named,
    (recovery, damaged): (bool, &mut bool),
) -> Arc<Canvas> {
    let s = &c.s;
    let known = refs
        .iter()
        .find(|r| n.is(r) && r.pic.planes.len() == c.pic.planes.len() && r.pic.depth == s.depth);
    match known {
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
    }
}
fn limited(c: &Current, pic: &Canvas, part: Option<&Subpicture>) -> Option<[i32; 4]> {
    let luma = &pic.planes[0];
    let limits = match part {
        Some(q) if pic.subpictures.len() > 1 => {
            let [x, y, right, bottom] = edges(q, &c.s, &c.p);
            if x >= luma.w || y >= luma.h {
                return None;
            }
            [x, y, right.min(luma.w), bottom.min(luma.h)]
        }
        _ => [0, 0, luma.w, luma.h],
    };
    Some(limits.map(|v| v as i32))
}
fn target(c: &Current, pic: Arc<Canvas>, part: Option<&Subpicture>, long: bool) -> Option<Target> {
    let size = |i: usize| {
        let (a, b) = (pic.window[i + 2] as i64, c.pic.window[i + 2] as i64);
        ((a << 14) + b / 2) / b
    };
    let scale = [size(0), size(1)];
    if scale.iter().any(|v| !(1 << 11..=1 << 15).contains(v)) {
        return None;
    }
    let limits = limited(c, &pic, part)?;
    let other = !pic.fits(&c.pic)
        || pic.window != c.pic.window
        || pic.subpictures.len() != c.pic.subpictures.len();
    Some(Target {
        poc: pic.poc,
        long,
        other,
        scale: scale.map(|v| v as i32),
        limits,
        pic,
    })
}
/// Find the active reference pictures of a slice, H.266 8.3.2, and stand in
/// for those that are missing.
fn targets(
    refs: &mut Vec<Reference>,
    c: &Current,
    sh: &Slice,
    (recovery, damaged): (bool, &mut bool),
) -> Option<Targets> {
    let mut out = Targets::default();
    if sh.kind == I {
        return Some(out);
    }
    let s = &c.s;
    let part = s.subpictures.get(sh.subpicture).filter(|p| p.alone);
    for i in 0..2 {
        for n in sh.lists.named(i, s, c.pic.poc).iter().take(sh.active[i]) {
            let pic = reference(refs, c, n, (recovery, damaged));
            out.list[i].push(target(c, pic, part, n.long)?);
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

#[test]
fn slice_state_resets_predictors_and_history() {
    let sh = Slice {
        qp: 37,
        ..Default::default()
    };
    let state = slice_state(&sh, &SliceInfo::default());
    assert!(state.first_row);
    assert_eq!((state.pred_qp, state.last_qp), (37, 37));
    assert_eq!(state.history, [0; 3]);
    assert!(state.recent.is_empty() && state.saved.is_none());
    assert!(!state.delta_known && !state.chroma_known);
}
