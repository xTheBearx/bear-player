// Sequence and picture parameter sets and slice segment headers, H.265 7.3.
// Layers above the base layer are skipped by the caller, so only the
// range extensions of the parameter sets matter here.
use super::*;
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Delta {
    pub poc: i32,
    pub used: bool,
}
#[derive(Default, Clone)]
pub struct Sequence {
    pub scaling: Option<Box<Scaling>>,
    pub w: usize,
    pub h: usize,
    /// Conformance window: left, top, width and height in luma samples.
    pub window: [usize; 4],
    pub profile: usize,
    pub level: usize,
    pub format: usize,
    pub ctb: usize,
    pub min: usize,
    pub depth: [usize; 2],
    pub bits: usize,
    /// Most pictures in memory at a time.
    pub buffers: usize,
    pub min_t: usize,
    pub max_t: usize,
    /// Maximum transform hierarchy depth for inter and intra blocks.
    pub max_split: [usize; 2],
    pub sao: bool,
    pub amp: bool,
    pub pcm: Option<Pcm>,
    pub temporal: bool,
    pub smoothing: bool,
    pub sets: Vec<Vec<Delta>>,
    pub long: Option<Vec<(i32, bool)>>,
    pub fps: Option<f64>,
    pub signal: Option<crate::color::Signal>,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub range: Range,
}
#[derive(Clone, Copy)]
pub struct Pcm {
    pub depth: [usize; 2],
    pub min: usize,
    pub max: usize,
    pub unfiltered: bool,
}
/// Tools from the range extensions, H.265 7.3.2.2.2.
#[derive(Default, Clone, Copy, PartialEq)]
pub struct Range {
    pub rotation: bool,
    pub context: bool,
    pub implicit: bool,
    pub explicit: bool,
    pub extended: bool,
    pub unsmoothed: bool,
    pub offsets: bool,
    pub rice: bool,
    pub align: bool,
}
fn short(r: &mut Bits, sets: &[Vec<Delta>], slice: bool) -> Option<Vec<Delta>> {
    let mut v = Vec::new();
    if !sets.is_empty() && r.flag()? {
        let offset = if slice { r.ue()? } else { 0 };
        let prev = sets.get(sets.len().checked_sub(offset.checked_add(1)?)?)?;
        let sign = if r.flag()? { -1 } else { 1 };
        let size = r.ue()?;
        if size >= 1 << 15 {
            return None;
        }
        let delta = sign * (1 + size as i32);
        let last = Delta {
            poc: 0,
            used: false,
        };
        for d in prev.iter().chain(&[last]) {
            let used = r.flag()?;
            if (used || r.flag()?) && d.poc + delta != 0 {
                v.push(Delta {
                    poc: d.poc + delta,
                    used,
                })
            }
        }
        v.sort_by_key(|p| (p.poc > 0, p.poc.abs()))
    } else {
        let neg = r.ue()?;
        let pos = r.ue()?;
        if neg > 16 || pos > 16 || neg + pos > 16 {
            return None;
        }
        for (count, d) in [(neg, -1), (pos, 1)] {
            let mut n = 0;
            for _ in 0..count {
                let step = r.ue()?;
                if step >= 1 << 15 {
                    return None;
                }
                n += d * (1 + step as i32);
                v.push(Delta {
                    poc: n,
                    used: r.flag()?,
                })
            }
        }
    }
    (v.len() <= 16).then_some(v)
}
// Hypothetical reference decoder timing is only skipped, H.265 E.2.2.
fn hrd(r: &mut Bits, common: bool, layers: usize) -> Option<()> {
    let (mut nal, mut vcl, mut sub) = (false, false, false);
    if common {
        nal = r.flag()?;
        vcl = r.flag()?;
        if nal || vcl {
            sub = r.flag()?;
            if sub {
                r.skip(19)?
            }
            r.skip(8)?;
            if sub {
                r.skip(4)?
            }
            r.skip(15)?
        }
    }
    for _ in 0..=layers {
        let fixed = r.flag()? || r.flag()?;
        let mut low = false;
        if fixed {
            r.ue()?;
        } else {
            low = r.flag()?
        }
        let count = if low { 1 } else { 1 + r.ue()? };
        if count > 32 {
            return None;
        }
        for _ in 0..(nal as usize + vcl as usize) * count {
            for _ in 0..if sub { 4 } else { 2 } {
                r.ue()?;
            }
            r.skip(1)?
        }
    }
    Some(())
}
impl Sequence {
    pub fn parse(r: &mut Bits) -> Option<(usize, Self)> {
        r.skip(4)?;
        let layers = r.get(3)?;
        r.skip(1)?;
        r.skip(2)?;
        let mut s = Self {
            profile: {
                r.skip(1)?;
                r.get(5)?
            },
            ..Self::default()
        };
        r.skip(80)?;
        s.level = r.get(8)?;
        let mut flags = vec![];
        for _ in 0..layers {
            flags.push(r.get(2)?)
        }
        if layers != 0 {
            r.skip(2 * (8 - layers))?
        }
        for f in flags {
            if f & 2 != 0 {
                r.skip(88)?
            }
            if f & 1 != 0 {
                r.skip(8)?
            }
        }
        let id = r.ue()?;
        s.format = r.ue()?;
        if id > 15 || s.format > 3 || s.format == 3 && r.flag()? {
            return None;
        }
        s.w = r.ue()?;
        s.h = r.ue()?;
        if s.w == 0 || s.h == 0 || s.w.max(s.h) > 16888 || s.w * s.h > 1 << 26 {
            return None;
        }
        s.window = [0, 0, s.w, s.h];
        if r.flag()? {
            let (dx, dy) = s.sub();
            let [a, b, c, d] = [r.ue()?, r.ue()?, r.ue()?, r.ue()?];
            if a > s.w || b > s.w || c > s.h || d > s.h {
                return None;
            }
            s.window = [
                a * dx,
                c * dy,
                s.w.checked_sub((a + b) * dx)?,
                s.h.checked_sub((c + d) * dy)?,
            ];
            if s.window[2] == 0 || s.window[3] == 0 {
                return None;
            }
        }
        s.depth = [8 + r.ue()?, 8 + r.ue()?];
        s.bits = 4 + r.ue()?;
        if s.depth.iter().any(|&d| d > 16) || s.bits > 16 {
            return None;
        }
        for _ in if r.flag()? { 0 } else { layers }..=layers {
            s.buffers = 1 + r.ue()?;
            r.ue()?;
            r.ue()?;
        }
        s.min = 3 + r.ue()?;
        s.ctb = s.min.checked_add(r.ue()?)?;
        s.min_t = 2 + r.ue()?;
        s.max_t = s.min_t.checked_add(r.ue()?)?;
        if !(4..=6).contains(&s.ctb)
            || s.min_t >= s.min
            || s.max_t > 5
            || s.max_t > s.ctb
            || !s.w.is_multiple_of(1 << s.min)
            || !s.h.is_multiple_of(1 << s.min)
        {
            return None;
        }
        s.max_split = [r.ue()?, r.ue()?];
        if r.flag()? {
            s.scaling = Some(Box::new(if r.flag()? {
                Scaling::parse(r, s.format)?
            } else {
                Scaling::default()
            }))
        }
        s.amp = r.flag()?;
        s.sao = r.flag()?;
        if r.flag()? {
            let depth = [1 + r.get(4)?, 1 + r.get(4)?];
            let min = 3 + r.ue()?;
            let max = min.checked_add(r.ue()?)?;
            if max > 5 || depth[0] > s.depth[0] || depth[1] > s.depth[1] {
                return None;
            }
            s.pcm = Some(Pcm {
                depth,
                min,
                max,
                unfiltered: r.flag()?,
            })
        }
        let count = r.ue()?;
        if count > 64 {
            return None;
        }
        for _ in 0..count {
            s.sets.push(short(r, &s.sets, false)?)
        }
        if r.flag()? {
            let mut list = vec![];
            for _ in 0..r.ue()?.min(33) {
                list.push((r.get(s.bits)? as i32, r.flag()?))
            }
            s.long = Some(list)
        }
        s.temporal = r.flag()?;
        s.smoothing = r.flag()?;
        // Damaged usability information does not prevent decoding.
        let vui = r.flag()?;
        if vui && s.usability(r, layers).is_none() {
            return Some((id, s));
        }
        if r.flag().unwrap_or(false) {
            let range = r.flag()?;
            r.skip(2)?;
            // The screen content extension changes the block syntax.
            let screen = r.flag()?;
            r.skip(4)?;
            if range && s.extends() {
                s.range = Range {
                    rotation: r.flag()?,
                    context: r.flag()?,
                    implicit: r.flag()?,
                    explicit: r.flag()?,
                    extended: r.flag()?,
                    unsmoothed: r.flag()?,
                    offsets: r.flag()?,
                    rice: r.flag()?,
                    align: r.flag()?,
                }
            }
            if screen && s.extends() {
                return None;
            }
        }
        Some((id, s))
    }
    /// Whether extension flags have a meaning. Streams of the first profiles
    /// may carry data there that decoders have to skip.
    pub fn extends(&self) -> bool {
        !(1..4).contains(&self.profile)
    }
    /// Chroma subsampling factors. Pictures without chroma report one.
    pub fn sub(&self) -> (usize, usize) {
        match self.format {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        }
    }
    fn usability(&mut self, r: &mut Bits, layers: usize) -> Option<()> {
        if r.flag()? {
            let kind = r.get(8)?;
            let mut own = (0, 0);
            if kind == 255 {
                own = (r.get(16)?, r.get(16)?)
            }
            self.shape = crate::shape::listed(kind, own)
        }
        if r.flag()? {
            r.skip(1)?
        }
        if r.flag()? {
            r.skip(3)?;
            let mut signal = crate::color::Signal {
                full: r.flag()?,
                ..Default::default()
            };
            if r.flag()? {
                signal.primaries = r.get(8)?;
                signal.transfer = r.get(8)?;
                signal.matrix = r.get(8)?;
                // Matrix zero means GBR planes, but only with full chroma.
                if signal.matrix == 0 && self.format == 3 {
                    signal.matrix = usize::MAX
                }
            }
            self.signal = Some(signal)
        }
        if r.flag()? {
            r.ue()?;
            r.ue()?;
        }
        r.skip(3)?;
        if r.flag()? {
            for _ in 0..4 {
                r.ue()?;
            }
        }
        if r.flag()? {
            let units = r.get(32)?;
            let scale = r.get(32)?;
            let fps = scale as f64 / units as f64;
            if (0.001..=1000.).contains(&fps) {
                self.fps = Some(fps)
            }
            if r.flag()? {
                r.ue()?;
            }
            if r.flag()? {
                hrd(r, true, layers)?
            }
        }
        if r.flag()? {
            r.skip(3)?;
            for _ in 0..5 {
                r.ue()?;
            }
        }
        Some(())
    }
}
#[derive(Default, Clone)]
pub struct Parameters {
    pub sequence: usize,
    pub tiles: Option<Tiles>,
    pub dependent: bool,
    pub scaling: Option<Box<Scaling>>,
    pub output: bool,
    pub extra: usize,
    pub hide: bool,
    pub init: bool,
    pub refs: [usize; 2],
    pub qp: i32,
    pub constrained: bool,
    pub skip: bool,
    pub qdepth: Option<usize>,
    pub chroma: [i32; 2],
    pub offset: bool,
    pub weight: [bool; 2],
    pub loss: bool,
    pub sync: bool,
    pub across: bool,
    pub override_filter: bool,
    pub disable: bool,
    pub beta: i32,
    pub tc: i32,
    pub lists: bool,
    pub parallel: usize,
    pub extension: bool,
    /// Largest transform skip block, as a power of two.
    pub skip_size: usize,
    pub cross: bool,
    pub chroma_depth: usize,
    pub chroma_list: Vec<[i32; 2]>,
    pub sao_shift: [usize; 2],
}
impl Parameters {
    /// Syntax up to the extensions does not depend on the sequence. Scaling
    /// lists need its chroma format only for 32x32 chroma, which is sent
    /// exactly like the other sizes.
    pub fn parse(r: &mut Bits, known: impl Fn(usize) -> (usize, bool)) -> Option<(usize, Self)> {
        let id = r.ue()?;
        let sequence = r.ue()?;
        if id > 63 || sequence > 15 {
            return None;
        }
        let (format, extends) = known(sequence);
        let mut p = Self {
            sequence,
            dependent: r.flag()?,
            output: r.flag()?,
            extra: r.get(3)?,
            hide: r.flag()?,
            init: r.flag()?,
            refs: [1 + r.ue()?, 1 + r.ue()?],
            qp: 26 + r.se()?,
            constrained: r.flag()?,
            skip: r.flag()?,
            skip_size: 2,
            ..Default::default()
        };
        if p.refs.iter().any(|&n| n > 16) {
            return None;
        }
        if r.flag()? {
            p.qdepth = Some(r.ue()?)
        }
        p.chroma = [r.se()?, r.se()?];
        p.offset = r.flag()?;
        p.weight = [r.flag()?, r.flag()?];
        p.loss = r.flag()?;
        let tiled = r.flag()?;
        p.sync = r.flag()?;
        if tiled {
            p.tiles = Some(Tiles::parse(r)?)
        }
        p.across = r.flag()?;
        if r.flag()? {
            p.override_filter = r.flag()?;
            p.disable = r.flag()?;
            if !p.disable {
                p.beta = 2 * r.se()?;
                p.tc = 2 * r.se()?
            }
        }
        if r.flag()? {
            p.scaling = Some(Box::new(Scaling::parse(r, format)?))
        }
        p.lists = r.flag()?;
        p.parallel = 2 + r.ue()?;
        p.extension = r.flag()?;
        if r.flag()? {
            let range = r.flag()?;
            r.skip(2)?;
            let screen = r.flag()?;
            r.skip(4)?;
            if range && extends {
                if p.skip {
                    p.skip_size = 2 + r.ue()?
                }
                p.cross = r.flag()?;
                if r.flag()? {
                    p.chroma_depth = r.ue()?;
                    let n = r.ue()?;
                    if n > 5 {
                        return None;
                    }
                    for _ in 0..=n {
                        p.chroma_list.push([r.se()?, r.se()?])
                    }
                }
                p.sao_shift = [r.ue()?, r.ue()?];
                if p.sao_shift.iter().any(|&n| n > 8) {
                    return None;
                }
            }
            if screen && extends {
                return None;
            }
        }
        Some((id, p))
    }
}
/// A reference picture named by a slice header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Named {
    pub poc: i32,
    /// Compare only this many low bits of the count, if set.
    pub mask: Option<i32>,
    pub used: bool,
    pub long: bool,
}
#[derive(Default, Clone)]
pub struct Slice {
    /// First block of this segment and of the slice it belongs to.
    pub segment: usize,
    pub first: usize,
    pub dependent: bool,
    pub shown: bool,
    pub across: bool,
    pub kind: usize,
    pub poc: i32,
    pub qp: i32,
    pub chroma: [i32; 2],
    pub chroma_offsets: bool,
    pub sao: [bool; 2],
    pub init: usize,
    pub disabled: bool,
    pub beta: i32,
    pub tc: i32,
    pub offsets: Vec<usize>,
    pub named: Vec<Named>,
    /// Bits of the set of short references, and the length of the one it is
    /// derived from.
    pub set_bits: usize,
    pub set_base: usize,
    pub count: [usize; 2],
    pub order: [Option<Vec<usize>>; 2],
    pub temporal: bool,
    pub merge: usize,
    pub mvd_zero: bool,
    pub weighted: bool,
    pub denom: [usize; 2],
    pub weights: [Vec<[(i32, i32); 3]>; 2],
    pub col: Option<(usize, usize)>,
    /// The end of the header was marked as it must be.
    pub aligned: bool,
}
impl Slice {
    /// Read the picture order count, leaving out everything after it.
    pub fn poc(lsb: i32, bits: usize, prev: i32) -> Option<i32> {
        let size = 1 << bits;
        let mut diff = lsb - (prev & (size - 1));
        if diff <= -size / 2 {
            diff += size
        } else if diff > size / 2 {
            diff -= size
        }
        prev.checked_add(diff)
    }
    /// `sets` finds the parameter sets once the header names them. `prev` is
    /// the previous reference count and `last` the header a dependent
    /// segment continues.
    pub fn parse<'a>(
        r: &mut Bits,
        ty: usize,
        sets: impl FnOnce(usize) -> Option<(&'a Sequence, &'a Parameters)>,
        prev: i32,
        last: Option<&Slice>,
        brief: bool,
    ) -> Option<Self> {
        let leading = r.flag()?;
        if (16..=23).contains(&ty) {
            r.skip(1)?
        }
        let (s, p) = sets(r.ue()?)?;
        let count = s.w.div_ceil(1 << s.ctb) * s.h.div_ceil(1 << s.ctb);
        let mut dependent = false;
        let mut segment = 0;
        if !leading {
            dependent = p.dependent && r.flag()?;
            segment = r.get(count.next_power_of_two().ilog2() as usize)?;
            if segment == 0 || segment >= count {
                return None;
            }
        }
        let mut h = if dependent {
            Self {
                segment,
                dependent,
                offsets: vec![],
                ..last?.clone()
            }
        } else {
            let mut h = Self {
                segment,
                first: segment,
                shown: true,
                ..Self::default()
            };
            h.independent(r, ty, s, p, prev, brief)?;
            h
        };
        if brief {
            return Some(h);
        }
        if p.sync || p.tiles.is_some() {
            let n = r.ue()?;
            if n > 0 {
                if n >= count {
                    return None;
                }
                let bits = r.ue()? + 1;
                for _ in 0..n {
                    h.offsets.push(1 + r.get(bits)?)
                }
            }
        }
        if p.extension {
            let n = r.ue()?;
            r.skip(n * 8)?
        }
        // byte_alignment(): a one followed by zeros.
        let one = r.flag()?;
        h.aligned = one && r.get(r.pos.wrapping_neg() % 8)? == 0;
        Some(h)
    }
    fn independent(
        &mut self,
        r: &mut Bits,
        ty: usize,
        s: &Sequence,
        p: &Parameters,
        prev: i32,
        brief: bool,
    ) -> Option<()> {
        let h = self;
        r.skip(p.extra)?;
        h.kind = r.ue()?;
        h.qp = p.qp;
        h.chroma = p.chroma;
        h.disabled = p.disable;
        h.beta = p.beta;
        h.tc = p.tc;
        if h.kind > 2 {
            return None;
        }
        if p.output {
            h.shown = r.flag()?
        }
        if !matches!(ty, 19 | 20) {
            h.poc = Self::poc(r.get(s.bits)? as i32, s.bits, prev)?;
            if brief {
                return Some(());
            }
            let set = if !r.flag()? {
                let from = r.pos;
                if !s.sets.is_empty() {
                    let mut r = Bits::new(r.data);
                    r.pos = from;
                    if r.flag()? {
                        let offset = r.ue()?;
                        let base = s.sets.len().checked_sub(offset + 1)?;
                        h.set_base = s.sets[base].len()
                    }
                }
                let set = short(r, &s.sets, true)?;
                h.set_bits = r.pos - from;
                set
            } else {
                let i = if s.sets.len() < 2 {
                    0
                } else {
                    r.get(s.sets.len().next_power_of_two().ilog2() as usize)?
                };
                s.sets.get(i)?.clone()
            };
            for d in set {
                h.named.push(Named {
                    poc: h.poc.checked_add(d.poc)?,
                    mask: None,
                    used: d.used,
                    long: false,
                })
            }
            if let Some(list) = &s.long {
                let known = if list.is_empty() { 0 } else { r.ue()? };
                let extra = r.ue()?;
                if known > 32 || extra > 32 {
                    return None;
                }
                let mut cycle = 0i32;
                for i in 0..known + extra {
                    let (lsb, used) = if i < known {
                        *list.get(if list.len() > 1 {
                            r.get(list.len().next_power_of_two().ilog2() as usize)?
                        } else {
                            0
                        })?
                    } else {
                        (r.get(s.bits)? as i32, r.flag()?)
                    };
                    if i == 0 || i == known {
                        cycle = 0
                    }
                    let full = r.flag()?;
                    if full {
                        cycle = cycle.checked_add(i32::try_from(r.ue()?).ok()?)?;
                    }
                    let size = 1i32 << s.bits;
                    h.named.push(if full {
                        Named {
                            poc: h
                                .poc
                                .checked_sub(cycle.checked_mul(size)?)?
                                .checked_sub((h.poc & (size - 1)) - lsb)?,
                            mask: None,
                            used,
                            long: true,
                        }
                    } else {
                        Named {
                            poc: lsb,
                            mask: Some(size - 1),
                            used,
                            long: true,
                        }
                    })
                }
            }
            h.temporal = s.temporal && r.flag()?;
        }
        if brief {
            return Some(());
        }
        if s.sao {
            h.sao[0] = r.flag()?;
            h.sao[1] = s.format != 0 && r.flag()?
        }
        let mut swap = false;
        if h.kind < 2 {
            h.count = p.refs;
            if r.flag()? {
                h.count[0] = 1 + r.ue()?;
                if h.kind == 0 {
                    h.count[1] = 1 + r.ue()?
                }
            }
            if h.kind == 1 {
                h.count[1] = 0
            }
            if h.count.iter().any(|&n| n > 16) {
                return None;
            }
            let used = h.named.iter().filter(|e| e.used).count();
            if p.lists && used > 1 {
                for i in 0..2 - h.kind {
                    if r.flag()? {
                        let bits = used.next_power_of_two().ilog2() as usize;
                        let list = (0..h.count[i])
                            .map(|_| r.get(bits))
                            .collect::<Option<Vec<_>>>()?;
                        h.order[i] = Some(list)
                    }
                }
            }
            h.mvd_zero = h.kind == 0 && r.flag()?;
            swap = p.init && r.flag()?;
            if h.temporal {
                let i = if h.kind == 0 && !r.flag()? { 1 } else { 0 };
                let idx = if h.count[i] > 1 { r.ue()? } else { 0 };
                if idx >= h.count[i] {
                    return None;
                }
                h.col = Some((i, idx));
            }
            if p.weight[1 - h.kind] {
                h.weigh(r, s)?
            }
            h.merge = 5usize.checked_sub(r.ue()?)?;
            if h.merge == 0 {
                return None;
            }
        }
        h.init = if h.kind == 2 {
            0
        } else if swap {
            1 + h.kind
        } else {
            2 - h.kind
        };
        h.qp += r.se()?;
        if !(-6 * (s.depth[0] as i32 - 8)..=51).contains(&h.qp) {
            return None;
        }
        if p.offset {
            for v in &mut h.chroma {
                *v += r.se()?
            }
        }
        h.chroma_offsets = !p.chroma_list.is_empty() && r.flag()?;
        if p.override_filter && r.flag()? {
            h.disabled = r.flag()?;
            if !h.disabled {
                h.beta = 2 * r.se()?;
                h.tc = 2 * r.se()?
            }
        }
        h.across = p.across;
        if p.across && (!h.disabled || h.sao.contains(&true)) {
            h.across = r.flag()?
        }
        Some(())
    }
    fn weigh(&mut self, r: &mut Bits, s: &Sequence) -> Option<()> {
        let y = r.ue()?;
        let uv = if s.format == 0 {
            y
        } else {
            usize::try_from(i32::try_from(y).ok()?.checked_add(r.se()?)?).ok()?
        };
        if y > 7 || uv > 7 {
            return None;
        }
        self.weighted = true;
        self.denom = [y, uv];
        for i in 0..2 - self.kind {
            let n = self.count[i];
            let flags = [r.get(n)?, if s.format == 0 { 0 } else { r.get(n)? }];
            for j in 0..n {
                let mut weights = [(0, 0); 3];
                let half = |c: usize| {
                    if s.range.offsets {
                        1 << (s.depth[c] - 1)
                    } else {
                        128
                    }
                };
                for (c, out) in weights.iter_mut().enumerate() {
                    let k = c.min(1);
                    let shift = self.denom[k];
                    let mut w = 1 << shift;
                    let mut off = 0;
                    if flags[k] & (1 << (n - 1 - j)) != 0 {
                        let half = half(k);
                        let delta = r.se()?;
                        off = r.se()?;
                        if !(-128..128).contains(&delta) || !(-4 * half..4 * half).contains(&off) {
                            return None;
                        }
                        w += delta;
                        if c > 0 {
                            off = (off + half - ((half * w) >> shift)).clamp(-half, half - 1)
                        }
                    }
                    let scale = if s.range.offsets { 0 } else { s.depth[k] - 8 };
                    *out = (w, off << scale);
                }
                self.weights[i].push(weights)
            }
        }
        Some(())
    }
}

#[derive(Clone)]
pub struct Tiles {
    cols: usize,
    rows: usize,
    widths: Vec<usize>,
    heights: Vec<usize>,
    pub across: bool,
}
impl Tiles {
    fn parse(r: &mut Bits) -> Option<Self> {
        let (cols, rows) = (1 + r.ue()?, 1 + r.ue()?);
        if cols > 64 || rows > 64 {
            return None;
        }
        let mut t = Self {
            cols,
            rows,
            widths: vec![],
            heights: vec![],
            across: true,
        };
        if !r.flag()? {
            for _ in 1..cols {
                t.widths.push(1 + r.ue()?)
            }
            for _ in 1..rows {
                t.heights.push(1 + r.ue()?)
            }
        }
        t.across = r.flag()?;
        Some(t)
    }
    /// Whether the sizes follow from the numbers.
    pub fn uniform(&self) -> bool {
        self.widths.is_empty() && self.heights.is_empty()
    }
    /// Widths and heights in tree blocks.
    pub fn sizes(&self, w: usize, h: usize) -> Option<[Vec<usize>; 2]> {
        let steps = |v: Vec<usize>| v.windows(2).map(|v| v[1] - v[0]).collect();
        Some([
            steps(Self::bounds(w, self.cols, &self.widths)?),
            steps(Self::bounds(h, self.rows, &self.heights)?),
        ])
    }
    fn bounds(len: usize, n: usize, sizes: &[usize]) -> Option<Vec<usize>> {
        if n > len {
            return None;
        }
        let mut v = vec![0];
        if sizes.is_empty() {
            for i in 1..n {
                v.push(i * len / n)
            }
        } else {
            for &size in sizes {
                v.push(v.last()?.checked_add(size)?)
            }
        }
        if *v.last()? >= len {
            return None;
        }
        v.push(len);
        Some(v)
    }
    /// Left, right, top and bottom of every tile in decoding order.
    pub fn layout(&self, w: usize, h: usize) -> Option<Vec<[usize; 4]>> {
        let xs = Self::bounds(w, self.cols, &self.widths)?;
        let ys = Self::bounds(h, self.rows, &self.heights)?;
        Some(
            ys.windows(2)
                .flat_map(|y| {
                    xs.windows(2)
                        .map(move |x| [x[0], x[1], y[0], y[1]])
                        .collect::<Vec<_>>()
                })
                .collect(),
        )
    }
}
#[test]
fn nonuniform_tiles() {
    let t = Tiles {
        cols: 3,
        rows: 2,
        widths: vec![2, 1],
        heights: vec![3],
        across: true,
    };
    assert_eq!(
        t.layout(7, 5).unwrap(),
        [
            [0, 2, 0, 3],
            [2, 3, 0, 3],
            [3, 7, 0, 3],
            [0, 2, 3, 5],
            [2, 3, 3, 5],
            [3, 7, 3, 5]
        ]
    );
    assert!(t.layout(3, 5).is_none());
}

/// Quantiser scaling matrices, H.265 7.3.4 and 7.4.5, by transform size and
/// then by matrix. Matrices 0 to 2 are for intra blocks.
#[derive(Clone)]
pub struct Scaling(pub [[Vec<u8>; 6]; 4]);
const INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];
const INTER: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20,
    20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];
type List = ([u8; 64], u8);
fn standard(size: usize, matrix: usize) -> List {
    (
        match (size, matrix) {
            (0, _) => [16; 64],
            (_, 0..=2) => INTRA,
            _ => INTER,
        },
        16,
    )
}
impl Default for Scaling {
    fn default() -> Self {
        Self::expand(&std::array::from_fn(|i| {
            std::array::from_fn(|j| standard(i, j))
        }))
    }
}
impl Scaling {
    pub fn parse(r: &mut Bits, format: usize) -> Option<Self> {
        let mut lists: [[List; 6]; 4] =
            std::array::from_fn(|i| std::array::from_fn(|j| standard(i, j)));
        for size in 0..4 {
            let step = if size == 3 { 3 } else { 1 };
            for matrix in (0..6).step_by(step) {
                if !r.flag()? {
                    let delta = r.ue()?.checked_mul(step)?;
                    lists[size][matrix] = if delta == 0 {
                        standard(size, matrix)
                    } else {
                        lists[size][matrix.checked_sub(delta)?]
                    };
                    continue;
                }
                let mut next = 8;
                let mut dc = 16;
                if size > 1 {
                    next = 8 + r.se()?;
                    if !(1..=255).contains(&next) {
                        return None;
                    }
                    dc = next as u8
                }
                let mut list = [16; 64];
                for v in &mut list[..if size == 0 { 16 } else { 64 }] {
                    next = (next + r.se()?).rem_euclid(256);
                    *v = next as u8
                }
                lists[size][matrix] = (list, dc)
            }
        }
        // Full resolution chroma reaches 32x32 and reuses the 16x16 lists.
        if format == 3 {
            for matrix in [1, 2, 4, 5] {
                lists[3][matrix] = lists[2][matrix]
            }
        }
        Some(Self::expand(&lists))
    }
    fn expand(lists: &[[List; 6]; 4]) -> Self {
        Self(std::array::from_fn(|size| {
            std::array::from_fn(|matrix| {
                let (list, dc) = &lists[size][matrix];
                let n = 4 << size;
                let side = if size == 0 { 4 } else { 8 };
                let mut grid = [0; 64];
                for (i, (x, y)) in diagonal(side).into_iter().enumerate() {
                    grid[y * side + x] = list[i]
                }
                let mut out: Vec<u8> = (0..n * n)
                    .map(|i| grid[i / n * side / n * side + i % n * side / n])
                    .collect();
                if size > 1 {
                    out[0] = *dc
                }
                out
            })
        }))
    }
}
/// Up-right diagonal scan, H.265 6.5.3.
pub fn diagonal(n: usize) -> Vec<(usize, usize)> {
    let mut v = Vec::with_capacity(n * n);
    for sum in 0..2 * n - 1 {
        for x in 0..=sum {
            if x < n && sum - x < n {
                v.push((x, sum - x))
            }
        }
    }
    v
}
#[test]
fn custom_and_predicted_scaling() {
    // First matrix at each size uses explicit deltas. Each remaining
    // matrix predicts from the immediately preceding one (ue(1)).
    let mut bits = String::new();
    let mut count = 0;
    for size in 0..4 {
        for matrix in 0..if size == 3 { 2 } else { 6 } {
            if matrix == 0 {
                bits.push('1');
                // se(v) of 12 brings both the DC value and the list to 20.
                if size > 1 {
                    bits.push_str("000011000");
                    bits.push('1');
                } else {
                    bits.push_str("000011000");
                }
                let n = if size == 0 { 16 } else { 64 };
                bits.push_str(&"1".repeat(n - 1));
            } else {
                bits.push_str("0010");
            }
            count += 1;
        }
    }
    assert_eq!(count, 20);
    while !bits.len().is_multiple_of(8) {
        bits.push('0')
    }
    let bytes: Vec<u8> = bits
        .as_bytes()
        .chunks(8)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).unwrap(), 2).unwrap())
        .collect();
    let s = Scaling::parse(&mut Bits::new(&bytes), 3).unwrap();
    for size in &s.0 {
        for matrix in size {
            assert!(matrix.iter().all(|&v| v == 20))
        }
    }
    let s = Scaling::default();
    assert_eq!(s.0[1][0][63], 115);
    assert_eq!(s.0[3][3][1023], 91);
    assert_eq!(s.0[0][5], [16; 16]);
}
