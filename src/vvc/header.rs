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

impl Weight {
    fn parse(r: &mut Bits, denom: [i32; 2], flags: (bool, bool)) -> Option<Self> {
        let [luma, chroma] = denom;
        let (use_luma, use_chroma) = flags;
        let mut v = Weight {
            scale: [1 << luma, 1 << chroma, 1 << chroma],
            offset: [0; 3],
            luma: use_luma,
            chroma: use_chroma,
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
                v.offset[c] = (128 + offset - ((128 * v.scale[c]) >> chroma)).clamp(-128, 127)
            }
        }
        Some(v)
    }
}
impl Weights {
    fn flags(r: &mut Bits, count: usize, s: &Sequence) -> Option<[[bool; 15]; 2]> {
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
        Some(flags)
    }
    fn denominators(r: &mut Bits, s: &Sequence) -> Option<[i32; 2]> {
        let luma = r.ue()? as i32;
        let chroma = if s.format != 0 {
            luma.checked_add(r.se()?)?
        } else {
            0
        };
        if !(0..8).contains(&luma) || !(0..8).contains(&chroma) {
            return None;
        }
        Some([luma, chroma])
    }
    fn parse(
        r: &mut Bits,
        (s, p): (&Sequence, &Parameters),
        // Entries of the lists for a picture, or active entries for a slice.
        counts: [usize; 2],
        picture: bool,
    ) -> Option<Self> {
        let mut w = Self {
            denom: Self::denominators(r, s)?,
            list: [vec![], vec![]],
        };
        for (i, &have) in counts.iter().enumerate() {
            let count = match (i, picture) {
                (1, _) if !p.weight[1] => 0,
                (1, true) if have == 0 => 0,
                (_, true) => r.ue()?,
                _ => have,
            };
            let [luma, chroma] = Self::flags(r, count, s)?;
            for flags in luma.into_iter().zip(chroma).take(count) {
                let v = Weight::parse(r, w.denom, flags)?;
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
            l.read_cycles(r, s, i)?;
        }
        Some(l)
    }
    fn read_cycles(&mut self, r: &mut Bits, s: &Sequence, i: usize) -> Option<()> {
        let mut cycle = 0i32;
        for e in &self.list[i].entries {
            let Entry::Long(low) = e else { continue };
            let low = match low {
                Some(v) if !self.list[i].header => *v,
                _ => r.get(s.bits)? as i32,
            };
            let full = r.flag()?;
            if full {
                cycle = cycle.checked_add(i32::try_from(r.ue()?).ok()?)?
            }
            self.far[i].push((low, full.then_some(cycle)))
        }
        Some(())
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
                    Self::long_term(poc, cycle, low, full)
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
    fn long_term(poc: i32, cycle: i32, low: i32, full: Option<i32>) -> Named {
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
        h.order(r, s)?;
        h.filters(r, s, p)?;
        h.shown = !(p.output && !h.unused) || r.flag()?;
        if p.lists_in_picture {
            h.lists = Lists::parse(r, s, p)?
        }
        h.splits(r, s, p, intra)?;
        h.finish(r, s, p)?;
        Some(h)
    }
    fn order(&mut self, r: &mut Bits, s: &Sequence) -> Option<()> {
        self.low = r.get(s.bits)? as i32;
        if self.gradual {
            self.recovery = r.ue()?
        }
        r.skip(s.extra_picture)?;
        if let Some(n) = s.cycle
            && r.flag()?
        {
            self.cycle = Some(r.get(n)? as i32)
        }
        Some(())
    }
    fn filters(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        if s.alf && p.alf_in_picture {
            self.alf = Alf::parse(r, s)?
        }
        if s.lmcs && r.flag()? {
            self.lmcs = Some(r.get(2)?);
            self.chroma_scale = s.format != 0 && r.flag()?
        }
        if s.scaling && r.flag()? {
            self.scaling = Some(r.get(3)?)
        }
        self.read_boundaries(r, s, p)
    }
    fn read_boundaries(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        if let Some(b) = &s.boundary {
            self.boundary = b.clone()
        } else if s.boundaries && r.flag()? {
            self.boundary = [boundaries(r, p.w)?, boundaries(r, p.h)?]
        }
        Some(())
    }
    fn splits(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters, intra: bool) -> Option<()> {
        let replace = s.override_splits && r.flag()?;
        self.intra_splits = s.intra;
        self.chroma_splits = s.chroma.unwrap_or_default();
        self.inter_splits = s.inter;
        if intra {
            if replace {
                self.intra_splits = Splits::parse(r, s)?;
                if s.chroma.is_some() {
                    self.chroma_splits = Splits::parse(r, s)?
                }
            }
            self.depths(r, p, 0)?
        }
        if self.inter {
            if replace {
                self.inter_splits = Splits::parse(r, s)?
            }
            self.depths(r, p, 1)?;
            self.motion(r, s, p)?
        }
        Some(())
    }
    fn finish(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        if p.qp_in_picture {
            self.qp = r.se()?
        }
        self.joint_sign = s.joint && r.flag()?;
        if s.sao && p.sao_in_picture {
            self.sao = [r.flag()?, s.format != 0 && r.flag()?]
        }
        self.loop_filter(r, p)?;
        if p.picture_extension {
            extension(r)?
        }
        Some(())
    }
    fn loop_filter(&mut self, r: &mut Bits, p: &Parameters) -> Option<()> {
        self.deblock = p.deblock;
        if p.filter_in_picture && r.flag()? {
            self.deblock.off = !p.deblock.off && r.flag()?;
            if !self.deblock.off {
                self.deblock.offsets(r, p.chroma_offsets)?
            }
        }
        Some(())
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
        self.temporal_reference(r, s, p, count)?;
        self.mmvd_whole = s.mmvd_whole && r.flag()?;
        let present = !p.lists_in_picture || count[1] > 0;
        self.no_second_mvd = !present || r.flag()?;
        self.motion_tools(r, s, present)?;
        if p.weights_in_picture {
            self.weights = Some(Weights::parse(r, (s, p), count, true)?)
        }
        Some(())
    }
    fn temporal_reference(
        &mut self,
        r: &mut Bits,
        s: &Sequence,
        p: &Parameters,
        count: [usize; 2],
    ) -> Option<()> {
        self.collocated = (true, 0);
        self.temporal = s.temporal && r.flag()?;
        if self.temporal && p.lists_in_picture {
            let first = count[1] == 0 || r.flag()?;
            self.collocated.0 = first;
            if count[usize::from(!first)] > 1 {
                self.collocated.1 = r.ue()?
            }
        }
        Some(())
    }
    fn motion_tools(&mut self, r: &mut Bits, s: &Sequence, present: bool) -> Option<()> {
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
        Some(())
    }
}
mod slice;
pub use slice::Slice;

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

#[test]
fn weight_flags_precede_deltas_and_leave_the_next_field_intact() {
    let mut r = Bits::new(&[0xfa]);
    let (s, p) = (Sequence::default(), Parameters::default());
    let table = Weights::parse(&mut r, (&s, &p), [1, 0], false).unwrap();
    assert_eq!(table.denom, [0, 0]);
    let weight = table.list[0][0];
    assert!(weight.luma && !weight.chroma);
    assert_eq!(weight.scale, [1; 3]);
    assert_eq!(r.get(4), Some(10));
}
