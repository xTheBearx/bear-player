// Picture and slice headers, H.266 7.3.2.8, 7.3.7 and 7.3.8.
use super::params::*;
use super::*;
pub const B: usize = 0;
pub const I: usize = 2;
/// Unit types that matter by name.
pub const RADL: usize = 2;
pub const RASL: usize = 3;
pub const IDR: std::ops::RangeInclusive<usize> = 7..=8;
pub const CRA: usize = 9;
pub const GDR: usize = 10;
/// Adaptive loop filters a picture or slice uses, by parameter set.
#[derive(Default, Clone, Debug)]
pub struct Alf {
    pub on: bool,
    pub luma: Vec<u8>,
    pub cb: bool,
    pub cr: bool,
    pub chroma: u8,
    pub cross: [Option<u8>; 2],
}
impl Alf {
    fn parse(r: &mut Bits, s: &Sequence) -> Option<Self> {
        let mut a = Self {
            on: r.flag()?,
            ..Self::default()
        };
        if !a.on {
            return Some(a);
        }
        for _ in 0..r.get(3)? {
            a.luma.push(r.get(3)? as u8)
        }
        if s.format != 0 {
            a.cb = r.flag()?;
            a.cr = r.flag()?
        }
        if a.cb || a.cr {
            a.chroma = r.get(3)? as u8
        }
        if s.ccalf {
            for c in &mut a.cross {
                if r.flag()? {
                    *c = Some(r.get(3)? as u8)
                }
            }
        }
        Some(a)
    }
}
/// Weight and offset of a prediction, for luma, Cb and Cr.
#[derive(Clone, Copy, Debug)]
pub struct Weight {
    pub scale: [i32; 3],
    pub offset: [i32; 3],
    pub luma: bool,
    pub chroma: bool,
}
#[derive(Clone, Debug)]
pub struct Weights {
    /// Binary logarithms of the denominators of luma and chroma.
    pub denom: [i32; 2],
    pub list: [Vec<Weight>; 2],
}
impl Weights {
    fn parse(
        r: &mut Bits,
        s: &Sequence,
        p: &Parameters,
        // Entries of the lists for a picture, or active entries for a slice.
        counts: [usize; 2],
        picture: bool,
    ) -> Option<Self> {
        let luma = r.ue()? as i32;
        let chroma = if s.format != 0 {
            luma.checked_add(r.se()?)?
        } else {
            0
        };
        if !(0..8).contains(&luma) || !(0..8).contains(&chroma) {
            return None;
        }
        let mut w = Self {
            denom: [luma, chroma],
            list: [vec![], vec![]],
        };
        for (i, &have) in counts.iter().enumerate() {
            let count = match (i, picture) {
                (1, _) if !p.weight[1] => 0,
                (1, true) if have == 0 => 0,
                (_, true) => r.ue()?,
                _ => have,
            };
            if count > 15 {
                return None;
            }
            let mut flags = [(); 2].map(|_| [false; 15]);
            for v in &mut flags[0][..count] {
                *v = r.flag()?
            }
            if s.format != 0 {
                for v in &mut flags[1][..count] {
                    *v = r.flag()?
                }
            }
            for k in 0..count {
                let mut v = Weight {
                    scale: [1 << luma, 1 << chroma, 1 << chroma],
                    offset: [0; 3],
                    luma: flags[0][k],
                    chroma: flags[1][k],
                };
                if v.luma {
                    let (scale, offset) = (r.se()?, r.se()?);
                    if !(-128..128).contains(&scale) || !(-128..128).contains(&offset) {
                        return None;
                    }
                    v.scale[0] += scale;
                    v.offset[0] = offset
                }
                if v.chroma {
                    for c in 1..3 {
                        let (scale, offset) = (r.se()?, r.se()?);
                        if !(-128..128).contains(&scale) || !(-512..512).contains(&offset) {
                            return None;
                        }
                        v.scale[c] += scale;
                        v.offset[c] =
                            (128 + offset - ((128 * v.scale[c]) >> chroma)).clamp(-128, 127)
                    }
                }
                w.list[i].push(v)
            }
        }
        Some(w)
    }
}
/// Reference picture lists of a picture or slice, before they are resolved.
#[derive(Clone, Debug, Default)]
pub struct Lists {
    pub list: [List; 2],
    /// Low bits and distance in cycles of long-term pictures.
    far: [Vec<(i32, Option<i32>)>; 2],
}
/// A picture that a list names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Named {
    pub poc: i32,
    /// Only these bits of the count matter.
    pub mask: i32,
    pub long: bool,
    pub layer: bool,
}
impl Lists {
    fn parse(r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<Self> {
        let mut l = Self::default();
        let mut chosen = (false, 0);
        for i in 0..2 {
            let count = s.lists[i].len();
            let coded = i == 0 || p.second_index;
            if count == 0 {
                chosen.0 = false
            } else if coded {
                chosen.0 = r.flag()?
            }
            l.list[i] = if chosen.0 {
                if count == 1 {
                    chosen.1 = 0
                } else if coded {
                    chosen.1 = r.get(width(count))?
                }
                s.lists[i].get(chosen.1)?.clone()
            } else {
                List::parse(r, s, false)?
            };
            let mut cycle = 0i32;
            for e in &l.list[i].entries {
                let Entry::Long(low) = e else { continue };
                let low = match low {
                    Some(v) if !l.list[i].header => *v,
                    _ => r.get(s.bits)? as i32,
                };
                let full = r.flag()?;
                if full {
                    cycle = cycle.checked_add(i32::try_from(r.ue()?).ok()?)?
                }
                l.far[i].push((low, full.then_some(cycle)))
            }
        }
        Some(l)
    }
    pub fn len(&self, i: usize) -> usize {
        self.list[i].entries.len()
    }
    /// Pictures named by a list, given the count of the current picture.
    pub fn named(&self, i: usize, s: &Sequence, poc: i32) -> Vec<Named> {
        let mut base = poc;
        let mut far = self.far[i].iter();
        let cycle = 1i32 << s.bits;
        self.list[i]
            .entries
            .iter()
            .map(|e| match e {
                Entry::Short(d) => {
                    base = base.wrapping_add(*d);
                    Named {
                        poc: base,
                        mask: -1,
                        long: false,
                        layer: false,
                    }
                }
                Entry::Long(_) => {
                    let (low, full) = far.next().copied().unwrap_or_default();
                    let (poc, mask) = match full {
                        Some(n) => (
                            (poc & !(cycle - 1)).wrapping_sub(n.wrapping_mul(cycle)) + low,
                            -1,
                        ),
                        None => (low, cycle - 1),
                    };
                    Named {
                        poc,
                        mask,
                        long: true,
                        layer: false,
                    }
                }
                Entry::Layer => Named {
                    poc,
                    mask: -1,
                    long: true,
                    layer: true,
                },
            })
            .collect()
    }
}
#[derive(Default, Clone, Debug)]
pub struct Picture {
    /// Decoding may begin here, at once or gradually.
    pub entry: bool,
    pub gradual: bool,
    pub unused: bool,
    pub inter: bool,
    pub parameters: usize,
    pub low: i32,
    pub recovery: usize,
    pub cycle: Option<i32>,
    pub alf: Alf,
    pub lmcs: Option<usize>,
    pub chroma_scale: bool,
    pub scaling: Option<usize>,
    pub boundary: [Vec<usize>; 2],
    pub shown: bool,
    pub lists: Lists,
    pub intra_splits: Splits,
    pub chroma_splits: Splits,
    pub inter_splits: Splits,
    /// Deepest subdivision with its own quantiser, for intra and inter slices.
    pub qp_depth: [usize; 2],
    pub chroma_qp_depth: [usize; 2],
    pub temporal: bool,
    pub collocated: (bool, usize),
    pub mmvd_whole: bool,
    pub no_second_mvd: bool,
    pub bdof: bool,
    pub dmvr: bool,
    pub prof: bool,
    pub weights: Option<Weights>,
    pub qp: i32,
    pub joint_sign: bool,
    pub sao: [bool; 2],
    pub deblock: Deblock,
}
fn extension(r: &mut Bits) -> Option<()> {
    let n = r.ue()?;
    r.skip(n.checked_mul(8)?)
}
impl Picture {
    /// Parameter sets are looked up when the header names them.
    pub fn parse<'a>(
        r: &mut Bits,
        sets: impl FnOnce(usize) -> Option<(&'a Sequence, &'a Parameters)>,
    ) -> Option<Self> {
        let mut h = Self {
            entry: r.flag()?,
            unused: r.flag()?,
            ..Self::default()
        };
        h.gradual = h.entry && r.flag()?;
        h.inter = r.flag()?;
        let intra = !h.inter || r.flag()?;
        h.parameters = r.ue()?;
        let (s, p) = sets(h.parameters)?;
        h.low = r.get(s.bits)? as i32;
        if h.gradual {
            h.recovery = r.ue()?
        }
        r.skip(s.extra_picture)?;
        if let Some(n) = s.cycle
            && r.flag()?
        {
            h.cycle = Some(r.get(n)? as i32)
        }
        if s.alf && p.alf_in_picture {
            h.alf = Alf::parse(r, s)?
        }
        if s.lmcs && r.flag()? {
            h.lmcs = Some(r.get(2)?);
            h.chroma_scale = s.format != 0 && r.flag()?
        }
        if s.scaling && r.flag()? {
            h.scaling = Some(r.get(3)?)
        }
        if let Some(b) = &s.boundary {
            h.boundary = b.clone()
        } else if s.boundaries && r.flag()? {
            h.boundary = [boundaries(r, p.w)?, boundaries(r, p.h)?]
        }
        h.shown = !(p.output && !h.unused) || r.flag()?;
        if p.lists_in_picture {
            h.lists = Lists::parse(r, s, p)?
        }
        let replace = s.override_splits && r.flag()?;
        h.intra_splits = s.intra;
        h.chroma_splits = s.chroma.unwrap_or_default();
        h.inter_splits = s.inter;
        if intra {
            if replace {
                h.intra_splits = Splits::parse(r, s)?;
                if s.chroma.is_some() {
                    h.chroma_splits = Splits::parse(r, s)?
                }
            }
            h.depths(r, p, 0)?
        }
        if h.inter {
            if replace {
                h.inter_splits = Splits::parse(r, s)?
            }
            h.depths(r, p, 1)?;
            h.motion(r, s, p)?
        }
        if p.qp_in_picture {
            h.qp = r.se()?
        }
        h.joint_sign = s.joint && r.flag()?;
        if s.sao && p.sao_in_picture {
            h.sao = [r.flag()?, s.format != 0 && r.flag()?]
        }
        h.deblock = p.deblock;
        if p.filter_in_picture && r.flag()? {
            h.deblock.off = !p.deblock.off && r.flag()?;
            if !h.deblock.off {
                h.deblock.offsets(r, p.chroma_offsets)?
            }
        }
        if p.picture_extension {
            extension(r)?
        }
        Some(h)
    }
    fn depths(&mut self, r: &mut Bits, p: &Parameters, i: usize) -> Option<()> {
        if p.qp_delta {
            self.qp_depth[i] = r.ue()?
        }
        if !p.offsets.is_empty() {
            self.chroma_qp_depth[i] = r.ue()?
        }
        Some(())
    }
    fn motion(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        let count = [self.lists.len(0), self.lists.len(1)];
        self.collocated = (true, 0);
        self.temporal = s.temporal && r.flag()?;
        if self.temporal && p.lists_in_picture {
            let first = count[1] == 0 || r.flag()?;
            self.collocated.0 = first;
            if count[usize::from(!first)] > 1 {
                self.collocated.1 = r.ue()?
            }
        }
        self.mmvd_whole = s.mmvd_whole && r.flag()?;
        let present = !p.lists_in_picture || count[1] > 0;
        self.no_second_mvd = !present || r.flag()?;
        let mut control =
            |on: bool, coded: bool| Some(on && if coded { present && !r.flag()? } else { true });
        if present {
            self.bdof = control(s.bdof, s.bdof_control)?;
            self.dmvr = control(s.dmvr, s.dmvr_control)?
        } else {
            self.bdof = s.bdof && !s.bdof_control;
            self.dmvr = s.dmvr && !s.dmvr_control
        }
        self.prof = s.prof && !(s.prof_control && r.flag()?);
        if p.weights_in_picture {
            self.weights = Some(Weights::parse(r, s, p, count, true)?)
        }
        Some(())
    }
}
#[derive(Clone)]
pub struct Slice {
    pub subpicture: usize,
    /// Addresses of the tree blocks in decoding order.
    pub blocks: Vec<u32>,
    pub kind: usize,
    pub alf: Alf,
    pub lmcs: bool,
    pub scaling: bool,
    pub lists: Lists,
    pub active: [usize; 2],
    pub init: bool,
    pub collocated: (bool, usize),
    pub weights: Option<Weights>,
    pub qp: i32,
    pub offset: [i32; 3],
    pub chroma_qp: bool,
    pub sao: [bool; 2],
    pub deblock: Deblock,
    pub dependent: bool,
    pub hide: bool,
    /// Transform skip blocks use the syntax of ordinary residuals.
    pub plain_skip: bool,
    pub skip_rice: usize,
    pub reverse_last: bool,
    /// Sizes of the parts of the slice data except the last.
    pub parts: Vec<usize>,
}
impl Slice {
    /// Whether a unit starts with a picture header, and that header.
    pub fn parse(
        r: &mut Bits,
        ty: usize,
        s: &Sequence,
        p: &Parameters,
        l: &Layout,
        h: &Picture,
        own: bool,
    ) -> Option<Self> {
        let mut subpicture = 0;
        if s.has_subpictures {
            let id = r.get(s.subpicture_bits)?;
            let ids = if s.explicit_ids && !p.subpicture_ids.is_empty() {
                &p.subpicture_ids
            } else {
                &s.subpicture_ids
            };
            subpicture = ids.iter().position(|&v| v == id)?
        }
        let tiles = l.tiles();
        let mut address = 0;
        let inside = l.inside.get(subpicture)?;
        if l.rectangles && inside.len() > 1 {
            address = r.get(width(inside.len()))?
        } else if !l.rectangles && tiles > 1 {
            address = r.get(width(tiles))?
        }
        r.skip(s.extra_slice)?;
        let blocks = if l.rectangles {
            l.slices.get(*inside.get(address)?)?.clone()
        } else {
            let mut count = 1;
            if tiles.checked_sub(address)? > 1 {
                count = r.ue()?.checked_add(1)?
            }
            l.raster(address, count)?
        };
        let kind = if h.inter { r.ue()? } else { I };
        if kind > 2 {
            return None;
        }
        if (7..=10).contains(&ty) {
            r.skip(1)?
        }
        let alf = if s.alf && !p.alf_in_picture {
            Alf::parse(r, s)?
        } else {
            h.alf.clone()
        };
        let lmcs = h.lmcs.is_some() && (own || r.flag()?);
        let scaling = h.scaling.is_some() && (own || r.flag()?);
        let lists = if p.lists_in_picture {
            h.lists.clone()
        } else if !IDR.contains(&ty) || s.idr_lists {
            Lists::parse(r, s, p)?
        } else {
            Lists::default()
        };
        let count = [lists.len(0), lists.len(1)];
        let mut active = [0; 2];
        let used = 2 - kind;
        let explicit = !(kind != I && count[0] > 1 || kind == B && count[1] > 1) || r.flag()?;
        for i in 0..used {
            active[i] = if !explicit {
                p.refs[i].min(count[i])
            } else if count[i] > 1 {
                r.ue()?.checked_add(1)?
            } else {
                1
            };
            if active[i] > count[i] || active[i] > 15 || active[i] == 0 {
                return None;
            }
        }
        let mut v = Self {
            subpicture,
            blocks,
            kind,
            alf,
            lmcs,
            scaling,
            lists,
            active,
            init: false,
            collocated: (true, 0),
            weights: None,
            qp: 0,
            offset: [0; 3],
            chroma_qp: false,
            sao: h.sao,
            deblock: h.deblock,
            dependent: false,
            hide: false,
            plain_skip: false,
            skip_rice: 1,
            reverse_last: false,
            parts: vec![],
        };
        if kind != I {
            v.init = p.init && r.flag()?;
            if h.temporal {
                if p.lists_in_picture {
                    v.collocated = h.collocated;
                    v.collocated.0 |= kind != B
                } else {
                    v.collocated.0 = kind != B || r.flag()?;
                    if active[usize::from(!v.collocated.0)] > 1 {
                        v.collocated.1 = r.ue()?
                    }
                }
                if v.collocated.1 >= active[usize::from(!v.collocated.0)] {
                    return None;
                }
            }
            if p.weight[usize::from(kind == B)] {
                v.weights = if p.weights_in_picture {
                    h.weights.clone()
                } else {
                    Some(Weights::parse(r, s, p, active, false)?)
                }
            }
        }
        v.qp = p.qp
            + if p.qp_in_picture {
                h.qp
            } else {
                r.se()?.clamp(-128, 128)
            };
        if !(-s.low()..=63).contains(&v.qp) {
            return None;
        }
        if p.slice_offsets {
            v.offset[0] = r.se()?;
            v.offset[1] = r.se()?;
            if s.joint {
                v.offset[2] = r.se()?
            }
            if v.offset.iter().any(|v| v.abs() > 12) {
                return None;
            }
        }
        v.chroma_qp = !p.offsets.is_empty() && r.flag()?;
        if s.sao && !p.sao_in_picture {
            v.sao = [r.flag()?, s.format != 0 && r.flag()?]
        }
        if p.override_filter && !p.filter_in_picture && r.flag()? {
            v.deblock.off = !p.deblock.off && r.flag()?;
            if !v.deblock.off {
                v.deblock.offsets(r, p.chroma_offsets)?
            }
        }
        v.dependent = s.dependent && r.flag()?;
        v.hide = s.hide && !v.dependent && r.flag()?;
        v.plain_skip = s.skip && !v.dependent && !v.hide && r.flag()?;
        if s.skip_rice && !v.plain_skip {
            v.skip_rice = r.get(3)? + 1
        }
        v.reverse_last = s.reverse_last && r.flag()?;
        if p.slice_extension {
            extension(r)?
        }
        if s.entries {
            let count = v.starts(l, s.sync).count();
            if count > 0 {
                let bits = r.ue()?.checked_add(1)?;
                if bits > 32 {
                    return None;
                }
                for _ in 0..count {
                    v.parts.push(r.get(bits)?.checked_add(1)?)
                }
            }
        }
        // The slice data starts at the next whole byte.
        r.skip(1)?;
        r.skip(r.pos.wrapping_neg() % 8)?;
        Some(v)
    }
    /// Positions in `blocks` at which the arithmetic decoder starts again.
    pub fn starts<'a>(&'a self, l: &'a Layout, sync: bool) -> impl Iterator<Item = usize> + 'a {
        (1..self.blocks.len()).filter(move |&i| {
            let place = |a: u32| (a as usize % l.cols, a as usize / l.cols);
            let ((x, y), (px, py)) = (place(self.blocks[i]), place(self.blocks[i - 1]));
            l.top[y] != l.top[py] || l.left[x] != l.left[px] || y != py && sync
        })
    }
}
/// Picture count from its low bits and that of an earlier picture.
pub fn count(low: i32, bits: usize, prev: i32) -> i32 {
    let cycle = 1i32 << bits;
    let last = prev & (cycle - 1);
    let base = prev.wrapping_sub(last);
    let high = if low < last && last - low >= cycle / 2 {
        base.wrapping_add(cycle)
    } else if low > last && low - last > cycle / 2 {
        base.wrapping_sub(cycle)
    } else {
        base
    };
    high.wrapping_add(low)
}
