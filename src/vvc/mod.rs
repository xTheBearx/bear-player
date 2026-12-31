// H.266 / VVC base layer: Main 10 and Main 10 4:4:4 with up to 12 bits.
// The base layer of multilayer streams plays; other layers are skipped.
mod affine;
mod alf;
mod aps;
mod cabac;
mod context;
mod deblock;
mod decode;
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
    fn part_ids(&self) -> Vec<u16> {
        let mut parts = vec![];
        if self.s.subpictures.len() <= 1 {
            return parts;
        }
        parts.resize(self.pic.slice.len(), 0);
        for (i, p) in self.s.subpictures.iter().enumerate() {
            let [x, y, w, h] = p.area;
            for row in parts.chunks_mut(self.pic.ctbs).skip(y).take(h) {
                if let Some(row) = row.get_mut(x..x + w) {
                    row.fill(i as u16)
                }
            }
        }
        parts
    }
    /// Run the loop filters over the finished picture.
    fn filter(&mut self, side: &Side, strips: &mut filter::Strips) {
        let parts = self.part_ids();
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

    fn access_point(&self, ty: usize, mixed: bool) -> (bool, bool) {
        let entry = (7..=10).contains(&ty) && !mixed;
        let key = entry && ty != GDR || ty == GDR && self.fresh;
        let fresh = IDR.contains(&ty) && entry || key && self.fresh;
        (key, fresh)
    }
    /// Count of a picture and what its type means at this point.
    fn place(&mut self, ty: usize, h: &Picture) -> Option<Place> {
        let (s, p) = self.active(h.parameters)?;
        let (key, fresh) = self.access_point(ty, p.mixed);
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

    fn scan_other(&mut self, ty: usize, b: &[u8]) {
        let mut body = vec![];
        match ty {
            SPS | PPS => {
                unescape(&b[2..], &mut body);
                self.set(ty, &body);
            }
            PH => {
                unescape(&b[2..], &mut body);
                let h = self.picture(&mut Bits::new(&body));
                self.header = h.map(Arc::new);
            }

            _ => self.fresh |= END.contains(&ty),
        }
    }
    fn scan_picture(&mut self, ty: usize, layer: u8, h: &Picture) -> Option<Position> {
        let place = self.place(ty, h)?;
        self.fresh = false;
        self.poc = place.poc;
        self.passed(ty, layer, h, place.poc);
        Some(Position {
            start: true,
            key: place.key,
            fresh: place.fresh,
            poc: place.poc,
            hidden: !h.shown || place.lost || self.recovery.is_some_and(|n| place.poc < n),
        })
    }
    /// Follow parameter sets and picture counts without decoding samples.
    pub fn scan(&mut self, b: &[u8]) -> Option<Position> {
        if b.len() < 2 || b[0] & 191 != 0 {
            return None;
        }
        let (ty, layer) = ((b[1] >> 3) as usize, b[1] & 7);
        if ty > 10 {
            self.scan_other(ty, b);
            return None;
        }
        let mut body = vec![];
        let h = if b.get(2)? & 128 == 0 {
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
        };
        self.scan_picture(ty, layer, &h)
    }

    fn parameter_unit(&mut self, m: &mut Media, ty: usize, body: &[u8]) -> Option<()> {
        match ty {
            SPS | PPS => {
                let result = self.finish(m);
                self.set(ty, body);
                result
            }
            17..=18 => {
                debug_assert!(APS.contains(&ty));
                self.set(ty, body);
                Some(())
            }
            _ => {
                debug_assert_eq!(ty, PH);
                let result = self.finish(m);
                let h = self.picture(&mut Bits::new(body));
                let result = result.and(h.is_some().then_some(()));
                self.header = h.map(Arc::new);
                result
            }
        }
    }
    fn decode_nal(&mut self, m: &mut Media, ty: usize, b: &[u8], body: &mut Vec<u8>) -> Option<()> {
        let mut result = Some(());
        match ty {
            SPS..=PH => {
                unescape(&b[2..], body);
                result = self.parameter_unit(m, ty, body)
            }
            21..=22 => {
                result = self.finish(m);
                self.fresh = true
            }
            0..=10 => {
                unescape(&b[2..], body);
                result = self.slice(m, ty, b[1] & 7, body)
            }
            #[cfg(test)]
            24 => {
                unescape(&b[2..], body);
                self.checksum = hash::Checksum::parse(body).or(self.checksum.take())
            }
            _ => (),
        }
        result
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
        let result = self.decode_nal(m, ty, b, &mut body);
        self.unescaped = body;
        result
    }

    fn remember(&mut self, mut c: Current) {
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
    }
    fn output_picture(&mut self, m: &mut Media, c: &Current, broken: bool) -> Option<()> {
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
        let result = self.output_picture(m, &c, broken);
        self.remember(c);
        result
    }
}
/// Split a byte stream at its start codes.
pub(crate) fn units(b: &[u8]) -> impl Iterator<Item = &[u8]> {
    crate::hevc::units(b)
}
