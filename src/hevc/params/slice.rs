// Keep slice references and independent header syntax in bitstream order.
use super::*;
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
        (ty, prev, brief): (usize, i32, bool),
        sets: impl FnOnce(usize) -> Option<(&'a Sequence, &'a Parameters)>,
        last: Option<&Slice>,
    ) -> Option<Self> {
        let leading = r.flag()?;
        if (16..=23).contains(&ty) {
            r.skip(1)?
        }
        let (s, p) = sets(r.ue()?)?;
        let count = s.w.div_ceil(1 << s.ctb) * s.h.div_ceil(1 << s.ctb);

        let (segment, dependent) = Self::segment(r, leading, count, p.dependent)?;
        let mut h = Self::start(segment, dependent, last)?;
        if !dependent {
            h.independent(r, (ty, prev, brief), s, p)?;
        }
        if !brief {
            h.finish_header(r, p, count)?;
        }
        Some(h)
    }
    fn start(segment: usize, dependent: bool, last: Option<&Self>) -> Option<Self> {
        Some(if dependent {
            Self {
                segment,
                dependent,
                offsets: vec![],
                ..last?.clone()
            }
        } else {
            Self {
                segment,
                first: segment,
                shown: true,
                ..Self::default()
            }
        })
    }
    fn segment(r: &mut Bits, leading: bool, count: usize, allowed: bool) -> Option<(usize, bool)> {
        let mut dependent = false;
        let mut segment = 0;
        if !leading {
            dependent = allowed && r.flag()?;
            segment = r.get(count.next_power_of_two().ilog2() as usize)?;
            if segment == 0 || segment >= count {
                return None;
            }
        }
        Some((segment, dependent))
    }
    fn finish_header(&mut self, r: &mut Bits, p: &Parameters, count: usize) -> Option<()> {
        if p.sync || p.tiles.is_some() {
            let n = r.ue()?;
            if n > 0 {
                if n >= count {
                    return None;
                }
                let bits = r.ue()? + 1;
                for _ in 0..n {
                    self.offsets.push(1 + r.get(bits)?)
                }
            }
        }
        if p.extension {
            let n = r.ue()?;
            r.skip(n * 8)?
        }
        // byte_alignment(): a one followed by zeros.
        let one = r.flag()?;
        self.aligned = one && r.get(r.pos.wrapping_neg() % 8)? == 0;
        Some(())
    }
    fn independent(
        &mut self,
        r: &mut Bits,
        (ty, prev, brief): (usize, i32, bool),
        s: &Sequence,
        p: &Parameters,
    ) -> Option<()> {
        self.prefix(r, p)?;
        if !matches!(ty, 19 | 20) {
            self.poc = Self::poc(r.get(s.bits)? as i32, s.bits, prev)?;
            if brief {
                return Some(());
            }
            self.short_term(r, s)?;
            self.long_term(r, s)?;
            self.temporal = s.temporal && r.flag()?;
        }
        if brief {
            return Some(());
        }
        if s.sao {
            self.sao[0] = r.flag()?;
            self.sao[1] = s.format != 0 && r.flag()?
        }
        self.prediction(r, s, p)?;
        self.filters(r, s, p)
    }
    fn prefix(&mut self, r: &mut Bits, p: &Parameters) -> Option<()> {
        r.skip(p.extra)?;
        self.kind = r.ue()?;
        self.qp = p.qp;
        self.chroma = p.chroma;
        self.disabled = p.disable;
        self.beta = p.beta;
        self.tc = p.tc;
        if self.kind > 2 {
            return None;
        }
        if p.output {
            self.shown = r.flag()?
        }
        Some(())
    }
    fn prediction(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        let mut swap = false;
        if self.kind < 2 {
            self.active_lists(r, p)?;
            self.mvd_zero = self.kind == 0 && r.flag()?;
            swap = p.init && r.flag()?;

            self.collocated_reference(r)?;
            if p.weight[1 - self.kind] {
                self.weigh(r, s)?
            }
            self.merge = 5usize.checked_sub(r.ue()?)?;
            if self.merge == 0 {
                return None;
            }
        }
        self.init = if self.kind == 2 {
            0
        } else if swap {
            1 + self.kind
        } else {
            2 - self.kind
        };
        Some(())
    }
}

impl Slice {
    fn collocated_reference(&mut self, r: &mut Bits) -> Option<()> {
        let h = self;
        if h.temporal {
            let i = if h.kind == 0 && !r.flag()? { 1 } else { 0 };
            let idx = if h.count[i] > 1 { r.ue()? } else { 0 };
            if idx >= h.count[i] {
                return None;
            }
            h.col = Some((i, idx));
        }

        Some(())
    }
    fn short_term(&mut self, r: &mut Bits, s: &Sequence) -> Option<()> {
        let h = self;
        let set = if !r.flag()? {
            h.explicit_set(r, s)?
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

        Some(())
    }

    fn explicit_set(&mut self, r: &mut Bits, s: &Sequence) -> Option<Vec<Delta>> {
        let from = r.pos;
        if !s.sets.is_empty() {
            let mut r = Bits::new(r.data);
            r.pos = from;
            if r.flag()? {
                let offset = r.ue()?;
                let base = s.sets.len().checked_sub(offset + 1)?;
                self.set_base = s.sets[base].len()
            }
        }
        let set = short(r, &s.sets, true)?;
        self.set_bits = r.pos - from;
        Some(set)
    }
    fn long_term(&mut self, r: &mut Bits, s: &Sequence) -> Option<()> {
        let h = self;
        let Some(list) = &s.long else { return Some(()) };
        let known = if list.is_empty() { 0 } else { r.ue()? };
        let extra = r.ue()?;
        if known > 32 || extra > 32 {
            return None;
        }
        let mut cycle = 0i32;
        for i in 0..known + extra {
            let (lsb, used) = Self::reference_lsb(r, list, s.bits, i < known)?;
            if i == 0 || i == known {
                cycle = 0
            }
            let full = r.flag()?;
            if full {
                cycle = cycle.checked_add(i32::try_from(r.ue()?).ok()?)?;
            }
            let size = 1i32 << s.bits;

            h.named
                .push(Named::long(h.poc, (lsb, used), (size, cycle), full)?);
        }
        Some(())
    }
    fn reference_lsb(
        r: &mut Bits,
        list: &[(i32, bool)],
        bits: usize,
        known: bool,
    ) -> Option<(i32, bool)> {
        Some(if known {
            *list.get(if list.len() > 1 {
                r.get(list.len().next_power_of_two().ilog2() as usize)?
            } else {
                0
            })?
        } else {
            (r.get(bits)? as i32, r.flag()?)
        })
    }
    fn active_lists(&mut self, r: &mut Bits, p: &Parameters) -> Option<()> {
        let h = self;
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

        Some(())
    }
    fn filters(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        let h = self;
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
        h.deblocking(r, p)
    }
    fn deblocking(&mut self, r: &mut Bits, p: &Parameters) -> Option<()> {
        if p.override_filter && r.flag()? {
            self.disabled = r.flag()?;
            if !self.disabled {
                self.beta = 2 * r.se()?;
                self.tc = 2 * r.se()?
            }
        }
        self.across = p.across;
        if p.across && (!self.disabled || self.sao.contains(&true)) {
            self.across = r.flag()?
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
                let mask = 1 << (n - 1 - j);
                let weights = self.reference_weights(r, s, flags, mask)?;
                self.weights[i].push(weights)
            }
        }
        Some(())
    }

    fn reference_weights(
        &self,
        r: &mut Bits,
        s: &Sequence,
        flags: [usize; 2],
        mask: usize,
    ) -> Option<[(i32, i32); 3]> {
        let mut weights = [(0, 0); 3];
        for (c, out) in weights.iter_mut().enumerate() {
            let k = c.min(1);
            let shift = self.denom[k];
            let mut w = 1 << shift;
            let mut off = 0;
            if flags[k] & mask != 0 {
                let half = Self::half(s, k);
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
        Some(weights)
    }
    fn half(s: &Sequence, c: usize) -> i32 {
        if s.range.offsets {
            1 << (s.depth[c] - 1)
        } else {
            128
        }
    }
}
impl Named {
    fn long(
        poc: i32,
        (lsb, used): (i32, bool),
        (size, cycle): (i32, i32),
        full: bool,
    ) -> Option<Self> {
        Some(if full {
            Named {
                poc: poc
                    .checked_sub(cycle.checked_mul(size)?)?
                    .checked_sub((poc & (size - 1)) - lsb)?,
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
#[test]
fn long_term_cycles_include_the_current_lsb_and_check_signed_overflow() {
    let r = Named::long(33, (15, true), (16, 1), true).unwrap();
    assert_eq!((r.poc, r.mask, r.used, r.long), (31, None, true, true));
    let masked = Named::long(33, (15, false), (16, 1), false).unwrap();
    assert_eq!((masked.poc, masked.mask), (15, Some(15)));
    assert!(Named::long(0, (0, true), (16, i32::MAX), true).is_none());
}
