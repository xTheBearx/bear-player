// H.266 / VVC base layer: Main 10 and Main 10 4:4:4 with up to 12 bits.
// The base layer of multilayer streams plays; other layers are skipped.
mod affine;
mod alf;
mod aps;
mod cabac;
mod context;
mod deblock;
mod filter;
#[cfg(test)]
mod hash;
mod header;
mod inter;
mod intra;
mod motion;
mod palette;
mod params;
mod picture;
mod predict;
mod residual;
mod samples;
mod sao;
mod show;
mod tables;
mod taps;
#[cfg(test)]
mod tests;
mod texture;
mod transform;
mod tree;
mod unit;
use super::{Media, bits::Bits};
use aps::*;
use header::*;
use motion::*;
use params::*;
use picture::*;
pub(crate) use show::record;
use std::sync::Arc;
#[derive(Clone)]
struct Reference {
    pic: Arc<Canvas>,
    long: bool,
}
/// Everything the slices of a picture share.
struct Current {
    pic: Canvas,
    s: Arc<Sequence>,
    p: Arc<Parameters>,
    h: Arc<Picture>,
    layout: Layout,
    curve: Option<Arc<Curve>>,
    scaling: Option<Arc<Scaling>>,
    /// Some slice data was missing or damaged.
    broken: bool,
    shown: bool,
    ty: usize,
}
impl Current {
    /// Run the loop filters over the finished picture.
    fn filter(&mut self, side: &Side, strips: &mut filter::Strips) {
        let mut parts = vec![];
        if self.s.subpictures.len() > 1 {
            parts.resize(self.pic.slice.len(), 0);
            for (i, p) in self.s.subpictures.iter().enumerate() {
                let [x, y, w, h] = p.area;
                for row in parts.chunks_mut(self.pic.ctbs).skip(y).take(h) {
                    if let Some(row) = row.get_mut(x..x + w) {
                        row.fill(i as u16)
                    }
                }
            }
        }
        let (dx, dy) = self.s.sub();
        filter::Frame {
            s: &self.s,
            p: &self.p,
            curve: self.curve.as_deref(),
            pic: &mut self.pic,
            side,
            bounds: &self.h.boundary,
            parts: &parts,
            dx,
            dy,
        }
        .run(strips)
    }
}
/// Stored parameter sets with the bytes they were read from.
type Stored<T> = Option<(Vec<u8>, Arc<T>)>;
pub(crate) struct Decoder {
    sequences: [Stored<Sequence>; 16],
    parameters: [Stored<Parameters>; 64],
    filters: [Option<Arc<Filters>>; 8],
    mappings: [Option<Arc<Mapping>>; 4],
    scalings: [Option<Arc<Scaling>>; 8],
    /// Picture header of its own unit, until the first slice.
    header: Option<Arc<Picture>>,
    current: Option<Current>,
    refs: Vec<Reference>,
    spare: Vec<Canvas>,
    side: Side,
    strips: filter::Strips,
    buffers: Option<unit::Buffers>,
    /// Count of the previous picture that others may depend on.
    prev: i32,
    /// The next random access point starts a new sequence.
    fresh: bool,
    /// Leading pictures refer to pictures before the starting point.
    skip: bool,
    /// Pictures before this count are incomplete after a gradual start.
    recovery: Option<i32>,
    unescaped: Vec<u8>,
    pub poc: i32,
    /// The last packet had a picture that is not meant to be shown.
    pub hidden: bool,
    /// The last picture lacks slices or references.
    pub damaged: bool,
    /// Checksum of the current picture and the results of all so far.
    #[cfg(test)]
    checksum: Option<hash::Checksum>,
    #[cfg(test)]
    results: Vec<hash::Outcome>,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            sequences: [const { None }; 16],
            parameters: [const { None }; 64],
            filters: [const { None }; 8],
            mappings: [const { None }; 4],
            scalings: [const { None }; 8],
            header: None,
            current: None,
            refs: vec![],
            spare: vec![],
            side: Side::default(),
            strips: Default::default(),
            buffers: None,
            prev: 0,
            fresh: true,
            skip: false,
            recovery: None,
            unescaped: vec![],
            poc: 0,
            hidden: false,
            damaged: false,
            #[cfg(test)]
            checksum: None,
            #[cfg(test)]
            results: vec![],
        }
    }
}
fn unescape(b: &[u8], out: &mut Vec<u8>) {
    out.clear();
    let mut start = 0;
    let mut i = 2;
    while i < b.len() {
        // A three after two zeros only separates them from the next byte.
        if b[i] == 3 && b[i - 1] == 0 && b[i - 2] == 0 && i >= start + 2 {
            out.extend_from_slice(&b[start..i]);
            start = i + 1;
            i += 3
        } else {
            i += if b[i] > 3 { 3 } else { 1 };
        }
    }
    out.extend_from_slice(&b[start.min(b.len())..])
}
/// Position of a picture found without decoding it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Position {
    /// First slice of a picture.
    pub start: bool,
    /// Decoding can begin here.
    pub key: bool,
    /// Counts restart at this picture.
    pub fresh: bool,
    pub poc: i32,
    pub hidden: bool,
}
/// How a picture relates to those before it.
struct Place {
    key: bool,
    fresh: bool,
    poc: i32,
    /// Leading picture of a random access point that began decoding.
    lost: bool,
}
const SPS: usize = 15;
/// Shape of the pixels in a sequence parameter set of the lowest layer.
pub(crate) fn shape(nal: &[u8]) -> Option<f64> {
    if nal.len() < 3 || nal[0] & 63 != 0 || nal[1] as usize >> 3 != SPS {
        return None;
    }
    let mut data = vec![];
    unescape(&nal[2..], &mut data);
    Sequence::parse(&mut Bits::new(&data))?.shape
}
const PPS: usize = 16;
const APS: std::ops::RangeInclusive<usize> = 17..=18;
const PH: usize = 19;
const END: std::ops::RangeInclusive<usize> = 21..=22;
impl Decoder {
    /// Forget pictures but keep parameter sets, before a jump.
    pub fn reset(&mut self) {
        self.current = None;
        self.header = None;
        self.refs.clear();
        self.fresh = true;
        self.skip = false;
        self.recovery = None;
        self.prev = 0
    }
    /// Picture size and rate, once a sequence is known.
    pub fn shape(&self) -> Option<([usize; 2], Option<f64>)> {
        let p = &self.parameters.iter().flatten().next()?.1;
        let s = &self.sequences[p.sequence].as_ref()?.1;
        let [_, _, w, h] = p.crop(s)?;
        Some(([w, h], s.fps))
    }
    /// Take a parameter set. Unused sets may be unreadable.
    fn set(&mut self, ty: usize, body: &[u8]) -> Option<()> {
        let mut r = Bits::new(body);
        match ty {
            SPS => {
                let s = Sequence::parse(&mut r)?;
                let slot = &mut self.sequences[s.id];
                if !matches!(slot, Some((old, _)) if old == body) {
                    *slot = Some((body.to_vec(), Arc::new(s)))
                }
            }
            PPS => {
                let p = Parameters::parse(&mut r)?;
                let slot = &mut self.parameters[p.id];
                if !matches!(slot, Some((old, _)) if old == body) {
                    *slot = Some((body.to_vec(), Arc::new(p)))
                }
            }
            _ => {
                let (id, set) = aps::parse(&mut r)?;
                match set {
                    // A set may add to an earlier one of the same number.
                    Adaptation::Filters(f) => *self.filters.get_mut(id)? = Some(Arc::new(f)),
                    Adaptation::Mapping(m) => *self.mappings.get_mut(id)? = Some(Arc::new(m)),
                    Adaptation::Scaling(l) => *self.scalings.get_mut(id)? = Some(Arc::from(l)),
                }
            }
        }
        Some(())
    }
    fn active(&self, id: usize) -> Option<(&Arc<Sequence>, &Arc<Parameters>)> {
        let p = &self.parameters.get(id)?.as_ref()?.1;
        let s = &self.sequences[p.sequence].as_ref()?.1;
        // Smaller pictures need a sequence that allows them.
        let unit = 1 << s.min.max(3);
        let fits = p.w <= s.w
            && p.h <= s.h
            && p.w.is_multiple_of(unit)
            && p.h.is_multiple_of(unit)
            && (s.resampling || (p.w, p.h) == (s.w, s.h));
        fits.then_some((s, p))
    }
    fn picture(&self, r: &mut Bits) -> Option<Picture> {
        Picture::parse(r, |id| self.active(id).map(|(s, p)| (&**s, &**p)))
    }
    /// Count of a picture and what its type means at this point.
    fn place(&mut self, ty: usize, h: &Picture) -> Option<Place> {
        let (s, p) = self.active(h.parameters)?;
        let entry = (7..=10).contains(&ty) && !p.mixed;
        let key = entry && ty != GDR || ty == GDR && self.fresh;
        let fresh = IDR.contains(&ty) && entry || key && self.fresh;
        let poc = match h.cycle {
            Some(n) => n.wrapping_shl(s.bits as u32) + h.low,
            None if fresh => h.low,
            None => count(h.low, s.bits, self.prev),
        };
        if key {
            self.skip = fresh && ty == CRA;
        }
        if fresh {
            self.recovery = (ty == GDR).then(|| poc.saturating_add(h.recovery as i32))
        }
        Some(Place {
            key,
            fresh,
            poc,
            lost: self.skip && ty == RASL,
        })
    }
    /// Remember a picture for the counts of later ones.
    fn passed(&mut self, ty: usize, layer: u8, h: &Picture, poc: i32) {
        if layer == 1 && !h.unused && ty != RADL && ty != RASL {
            self.prev = poc
        }
    }
    /// Follow parameter sets and picture counts without decoding samples.
    pub fn scan(&mut self, b: &[u8]) -> Option<Position> {
        if b.len() < 2 || b[0] & 191 != 0 {
            return None;
        }
        let ty = (b[1] >> 3) as usize;
        let layer = b[1] & 7;
        let mut body = vec![];
        let h = match ty {
            SPS | PPS => {
                unescape(&b[2..], &mut body);
                self.set(ty, &body);
                return None;
            }
            PH => {
                unescape(&b[2..], &mut body);
                let h = self.picture(&mut Bits::new(&body));
                self.header = h.map(Arc::new);
                return None;
            }
            0..=10 => {
                if b.get(2)? & 128 == 0 {
                    // The picture starts with the first slice after its header.
                    let Some(h) = self.header.take() else {
                        return Some(Position {
                            start: false,
                            key: false,
                            fresh: false,
                            poc: self.poc,
                            hidden: false,
                        });
                    };
                    h
                } else {
                    unescape(&b[2..b.len().min(1024)], &mut body);
                    let mut r = Bits::new(&body);
                    r.skip(1)?;
                    Arc::new(self.picture(&mut r)?)
                }
            }
            _ => {
                self.fresh |= END.contains(&ty);
                return None;
            }
        };
        let place = self.place(ty, &h)?;
        self.fresh = false;
        self.poc = place.poc;
        self.passed(ty, layer, &h, place.poc);
        Some(Position {
            start: true,
            key: place.key,
            fresh: place.fresh,
            poc: place.poc,
            hidden: !h.shown || place.lost || self.recovery.is_some_and(|n| place.poc < n),
        })
    }
    /// Take one NAL unit without its start code. Pictures end with `finish`.
    pub fn nal(&mut self, m: &mut Media, b: &[u8]) -> Option<()> {
        // Tolerate empty units and skip layers above the base layer.
        if b.len() < 2 || b[0] & 63 != 0 {
            return Some(());
        }
        if b[0] & 128 != 0 {
            return None;
        }
        let ty = (b[1] >> 3) as usize;
        let mut body = std::mem::take(&mut self.unescaped);
        let mut result = Some(());
        match ty {
            SPS | PPS => {
                unescape(&b[2..], &mut body);
                result = self.finish(m);
                self.set(ty, &body);
            }
            17..=18 => {
                debug_assert!(APS.contains(&ty));
                unescape(&b[2..], &mut body);
                self.set(ty, &body);
            }
            PH => {
                unescape(&b[2..], &mut body);
                result = self.finish(m);
                let h = self.picture(&mut Bits::new(&body));
                result = result.and(h.is_some().then_some(()));
                self.header = h.map(Arc::new)
            }
            21..=22 => {
                result = self.finish(m);
                self.fresh = true
            }
            0..=10 => {
                unescape(&b[2..], &mut body);
                result = self.slice(m, ty, b[1] & 7, &body)
            }
            #[cfg(test)]
            24 => {
                unescape(&b[2..], &mut body);
                self.checksum = hash::Checksum::parse(&body).or(self.checksum.take())
            }
            _ => (),
        }
        self.unescaped = body;
        result
    }
    fn slice(&mut self, m: &mut Media, ty: usize, layer: u8, body: &[u8]) -> Option<()> {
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
        let set = |i: u8| self.filters[i as usize].clone();
        // Missing luma filters cost less than a missing picture.
        let mut damaged = false;
        let luma = sh.alf.luma.iter().map(|&i| {
            set(i).or_else(|| {
                damaged = true;
                m.recovery.then(Default::default)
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
        self.damaged |= damaged;
        let (dx, dy) = c.s.sub();
        let refs = targets(&mut self.refs, c, &sh, m.recovery, &mut self.damaged)?;
        let mut info = info;
        for (list, table) in refs.list.iter().zip(&mut info.refs) {
            for (t, r) in list.iter().zip(table) {
                *r = (t.poc, t.long)
            }
        }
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
    /// Filter, show and store the picture being decoded, if any. In strict
    /// mode a picture with missing blocks is an error.
    pub fn finish(&mut self, m: &mut Media) -> Option<()> {
        let Some(mut c) = self.current.take() else {
            return Some(());
        };
        let missing = c.pic.slice.contains(&Canvas::NONE);
        let broken = c.broken || missing;
        self.damaged |= broken;
        if missing {
            c.conceal(&mut self.side, &self.refs)
        }
        c.filter(&self.side, &mut self.strips);
        #[cfg(test)]
        self.results.push(hash::Outcome {
            poc: c.pic.poc,
            broken,
            equal: self.checksum.take().map(|h| h.compare(&c.pic)),
        });
        let mut result = Some(());
        if broken && !m.recovery {
            result = None
        } else if c.shown {
            if m.capture_info {
                m.info = Some(c.info(&self.side))
            }
            result = c.output(m)
        } else {
            self.hidden = true
        }
        for (area, v) in self.side.refined.drain(..) {
            let start = c.pic.cell(area[0], area[1]);
            let rows = c.pic.motion[start..].chunks_mut(c.pic.cols);
            for row in rows.take(area[3] / 4) {
                for m in &mut row[..area[2] / 4] {
                    m.v = v
                }
            }
        }
        self.refs.push(Reference {
            pic: Arc::new(c.pic),
            long: false,
        });
        result
    }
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
/// Split a byte stream at its start codes.
pub(crate) fn units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    crate::hevc::units(b)
}
