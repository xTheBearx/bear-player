//! VVC slice header syntax, entry points and byte alignment.
use super::*;

#[derive(Clone, Default)]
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
        (ty, own): (usize, bool),
        (s, p): (&Sequence, &Parameters),
        (l, h): (&Layout, &Picture),
    ) -> Option<Self> {
        let mut v = Self::address(r, s, p, l)?;
        v.kind = if h.inter { r.ue()? } else { I };
        if v.kind > 2 {
            return None;
        }
        if (7..=10).contains(&ty) {
            r.skip(1)?
        }
        v.filters(r, (s, p), h, own)?;
        v.references(r, (s, p), h, ty)?;
        if v.kind != I {
            v.inter(r, s, p, h)?;
        }
        v.quantizers(r, s, p, h)?;
        v.offsets(r, s, p)?;
        v.transform(r, s, p)?;
        v.entry_points(r, s, l)?;
        Some(v)
    }
    fn sub_id(r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<usize> {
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
        Some(subpicture)
    }
    fn address(r: &mut Bits, s: &Sequence, p: &Parameters, l: &Layout) -> Option<Self> {
        let subpicture = Self::sub_id(r, s, p)?;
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
        Some(Self {
            subpicture,
            blocks,
            collocated: (true, 0),
            skip_rice: 1,
            ..Self::default()
        })
    }
    fn filters(
        &mut self,
        r: &mut Bits,
        (s, p): (&Sequence, &Parameters),
        h: &Picture,
        own: bool,
    ) -> Option<()> {
        self.alf = if s.alf && !p.alf_in_picture {
            Alf::parse(r, s)?
        } else {
            h.alf.clone()
        };
        self.lmcs = h.lmcs.is_some() && (own || r.flag()?);
        self.scaling = h.scaling.is_some() && (own || r.flag()?);
        self.sao = h.sao;
        self.deblock = h.deblock;
        Some(())
    }
    fn references(
        &mut self,
        r: &mut Bits,
        (s, p): (&Sequence, &Parameters),
        h: &Picture,
        ty: usize,
    ) -> Option<()> {
        let kind = self.kind;
        let lists = if p.lists_in_picture {
            h.lists.clone()
        } else if !IDR.contains(&ty) || s.idr_lists {
            Lists::parse(r, s, p)?
        } else {
            Lists::default()
        };
        let count = [lists.len(0), lists.len(1)];
        let active = Self::active_count(r, p, kind, count)?;
        self.lists = lists;
        self.active = active;
        Some(())
    }
    fn active_count(
        r: &mut Bits,
        p: &Parameters,
        kind: usize,
        count: [usize; 2],
    ) -> Option<[usize; 2]> {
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
            if !(1..=count[i].min(15)).contains(&active[i]) {
                return None;
            }
        }
        Some(active)
    }
    fn inter(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters, h: &Picture) -> Option<()> {
        let kind = self.kind;
        let active = self.active;
        self.init = p.init && r.flag()?;
        if h.temporal {
            if p.lists_in_picture {
                self.collocated = h.collocated;
                self.collocated.0 |= kind != B
            } else {
                self.collocated.0 = kind != B || r.flag()?;
                if active[usize::from(!self.collocated.0)] > 1 {
                    self.collocated.1 = r.ue()?
                }
            }
            if self.collocated.1 >= active[usize::from(!self.collocated.0)] {
                return None;
            }
        }
        if p.weight[usize::from(kind == B)] {
            self.weights = if p.weights_in_picture {
                h.weights.clone()
            } else {
                Some(Weights::parse(r, (s, p), active, false)?)
            }
        }
        Some(())
    }
    fn quantizers(
        &mut self,
        r: &mut Bits,
        s: &Sequence,
        p: &Parameters,
        h: &Picture,
    ) -> Option<()> {
        self.qp = p.qp
            + if p.qp_in_picture {
                h.qp
            } else {
                r.se()?.clamp(-128, 128)
            };
        if !(-s.low()..=63).contains(&self.qp) {
            return None;
        }
        if p.slice_offsets {
            self.offset[0] = r.se()?;
            self.offset[1] = r.se()?;
            if s.joint {
                self.offset[2] = r.se()?
            }
            if self.offset.iter().any(|v| v.abs() > 12) {
                return None;
            }
        }
        self.chroma_qp = !p.offsets.is_empty() && r.flag()?;
        Some(())
    }
    fn offsets(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        if s.sao && !p.sao_in_picture {
            self.sao = [r.flag()?, s.format != 0 && r.flag()?]
        }
        if p.override_filter && !p.filter_in_picture && r.flag()? {
            self.deblock.off = !p.deblock.off && r.flag()?;
            if !self.deblock.off {
                self.deblock.offsets(r, p.chroma_offsets)?
            }
        }
        Some(())
    }
    fn transform(&mut self, r: &mut Bits, s: &Sequence, p: &Parameters) -> Option<()> {
        self.dependent = s.dependent && r.flag()?;
        self.hide = s.hide && !self.dependent && r.flag()?;
        self.plain_skip = s.skip && !self.dependent && !self.hide && r.flag()?;
        self.transform_skip(r, s)?;
        self.reverse_last = s.reverse_last && r.flag()?;
        if p.slice_extension {
            extension(r)?
        }
        Some(())
    }
    fn transform_skip(&mut self, r: &mut Bits, s: &Sequence) -> Option<()> {
        if s.skip_rice && !self.plain_skip {
            self.skip_rice = r.get(3)? + 1
        }
        Some(())
    }
    fn entry_points(&mut self, r: &mut Bits, s: &Sequence, l: &Layout) -> Option<()> {
        if s.entries {
            let count = self.starts(l, s.sync).count();
            if count > 0 {
                let bits = r.ue()?.checked_add(1)?;
                if bits > 32 {
                    return None;
                }
                for _ in 0..count {
                    self.parts.push(r.get(bits)?.checked_add(1)?)
                }
            }
        }
        // The slice data starts at the next whole byte.
        r.skip(1)?;
        r.skip(r.pos.wrapping_neg() % 8)?;
        Some(())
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
