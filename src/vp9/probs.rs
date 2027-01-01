//! Probabilities and their adaptation (sections 6.3 and 8.4).
use super::tables::*;
use crate::range::Reader;

/// A value for every adaptive binary decision.
#[derive(Clone)]
pub struct Nodes<T> {
    pub coeff: [T; 1728],
    pub tx: [T; 24],
    pub skip: [T; 3],
    pub mode: [T; 21],
    pub filter: [T; 8],
    pub inter: [T; 4],
    pub comp: [T; 5],
    pub single: [T; 10],
    pub comp_ref: [T; 5],
    pub y: [T; 36],
    pub uv: [T; 90],
    pub partition: [T; 48],
    pub mv: [T; 69],
}
pub type Probs = Nodes<u8>;
/// How often each decision was zero and one.
pub type Counts = Nodes<[u32; 2]>;

impl Default for Probs {
    fn default() -> Self {
        Self {
            coeff: COEFF,
            tx: TX,
            skip: [192, 128, 64],
            mode: [
                2, 173, 34, 7, 145, 85, 7, 166, 63, 7, 94, 66, 8, 64, 46, 17, 81, 31, 25, 29, 30,
            ],
            filter: [235, 162, 36, 255, 34, 3, 149, 144],
            inter: [9, 102, 187, 225],
            comp: [239, 183, 119, 96, 41],
            single: [33, 16, 77, 74, 142, 142, 172, 170, 238, 247],
            comp_ref: [50, 126, 123, 221, 226],
            y: Y,
            uv: UV,
            partition: PART,
            mv: [
                32, 64, 96, 128, 224, 144, 192, 168, 192, 176, 192, 198, 198, 245, 216, 136, 140,
                148, 160, 176, 192, 224, 234, 234, 240, 128, 216, 128, 176, 160, 176, 176, 192,
                198, 198, 208, 208, 136, 140, 148, 160, 176, 192, 224, 234, 234, 240, 128, 128, 64,
                96, 112, 64, 64, 96, 64, 128, 128, 64, 96, 112, 64, 64, 96, 64, 160, 128, 160, 128,
            ],
        }
    }
}
impl Counts {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}
impl Default for Counts {
    fn default() -> Self {
        let z = [0; 2];
        Self {
            coeff: [z; 1728],
            tx: [z; 24],
            skip: [z; 3],
            mode: [z; 21],
            filter: [z; 8],
            inter: [z; 4],
            comp: [z; 5],
            single: [z; 10],
            comp_ref: [z; 5],
            y: [z; 36],
            uv: [z; 90],
            partition: [z; 48],
            mv: [z; 69],
        }
    }
}
/// What the headers say about the modes a frame uses.
#[derive(Clone, Copy, Default)]
pub struct Modes {
    pub lossless: bool,
    pub intra: bool,
    /// Largest transform, or 4 when chosen for each block.
    pub tx: usize,
    /// Filter, or 4 when chosen for each block.
    pub filter: usize,
    pub hp: bool,
    pub compound_allowed: bool,
    /// Single, compound, or 2 when chosen for each block.
    pub references: usize,
}

fn code(r: &mut Reader) -> usize {
    if !r.flag() {
        r.take(4)
    } else if !r.flag() {
        16 + r.take(4)
    } else if !r.flag() {
        32 + r.take(5)
    } else {
        let v = r.take(7);
        if v < 65 {
            64 + v
        } else {
            2 * v - 1 + r.flag() as usize
        }
    }
}
fn update(r: &mut Reader, p: &mut u8) -> Option<()> {
    if !r.bit(252) {
        return Some(());
    }
    let code = code(r);
    let n = *MAP.get(code)? as usize;
    let old = (*p).max(1) as usize - 1;
    let m = old.min(254 - old);
    let delta = if n > 2 * m {
        n
    } else if n % 2 == 0 {
        m + n / 2
    } else {
        m - n.div_ceil(2)
    };
    *p = if old <= 127 { 1 + delta } else { 255 - delta } as u8;
    Some(())
}
fn update_all(r: &mut Reader, p: &mut [u8]) -> Option<()> {
    p.iter_mut().try_for_each(|p| update(r, p))
}
impl Probs {
    fn transform(&mut self, r: &mut Reader, m: &mut Modes) -> Option<()> {
        m.tx = 0;
        if !m.lossless {
            m.tx = r.take(2);
            if m.tx == 3 {
                m.tx += r.flag() as usize;
            }
        }
        if m.tx == 4 {
            for size in 1..4 {
                for ctx in 0..2 {
                    update_all(r, &mut self.tx[size * 6 + ctx * 3..][..size])?;
                }
            }
        }

        Some(())
    }
    fn coefficients(&mut self, r: &mut Reader, m: &Modes) -> Option<()> {
        for size in self
            .coeff
            .as_chunks_mut::<432>()
            .0
            .iter_mut()
            .take(m.tx + 1)
        {
            if r.flag() {
                for kind in size.as_chunks_mut::<108>().0 {
                    // The first band has three contexts.
                    update_all(r, &mut kind[..9])?;
                    update_all(r, &mut kind[18..])?;
                }
            }
        }

        Some(())
    }
    fn references(&mut self, r: &mut Reader, m: &mut Modes) -> Option<()> {
        m.references = 0;
        if m.compound_allowed && r.flag() {
            m.references = 1 + r.flag() as usize;
        }
        if m.references == 2 {
            update_all(r, &mut self.comp)?;
        }
        if m.references != 1 {
            update_all(r, &mut self.single)?;
        }
        if m.references != 0 {
            update_all(r, &mut self.comp_ref)?;
        }

        Some(())
    }
    /// Read the compressed header.
    pub fn read(&mut self, r: &mut Reader, m: &mut Modes) -> Option<()> {
        self.transform(r, m)?;
        self.coefficients(r, m)?;
        update_all(r, &mut self.skip)?;
        if m.intra {
            return Some(());
        }
        update_all(r, &mut self.mode)?;
        if m.filter == 4 {
            update_all(r, &mut self.filter)?;
        }
        update_all(r, &mut self.inter)?;

        self.references(r, m)?;
        update_all(r, &mut self.y)?;
        update_all(r, &mut self.partition)?;
        for p in &mut self.mv[..if m.hp { 69 } else { 65 }] {
            if r.bit(252) {
                *p = (2 * r.take(7) + 1) as u8;
            }
        }
        Some(())
    }
    /// Move from the probabilities before this frame towards what it used.
    /// Values without counts keep their earlier probability.
    pub fn adapt(&mut self, old: &Probs, c: &Counts, intra: bool, after_key: bool) {
        let factor = if !intra && after_key { 128 } else { 112 };
        merge(&mut self.coeff, &old.coeff, &c.coeff, (24, factor));
        if intra {
            return;
        }
        let go = |now: &mut [u8], old: &[u8], c: &[[u32; 2]]| merge(now, old, c, (20, 128));
        go(&mut self.tx, &old.tx, &c.tx);
        go(&mut self.skip, &old.skip, &c.skip);
        go(&mut self.mode, &old.mode, &c.mode);
        go(&mut self.filter, &old.filter, &c.filter);
        go(&mut self.inter, &old.inter, &c.inter);
        go(&mut self.comp, &old.comp, &c.comp);
        go(&mut self.single, &old.single, &c.single);
        go(&mut self.comp_ref, &old.comp_ref, &c.comp_ref);
        go(&mut self.y, &old.y, &c.y);
        go(&mut self.uv, &old.uv, &c.uv);
        go(&mut self.partition, &old.partition, &c.partition);
        go(&mut self.mv, &old.mv, &c.mv);
    }
}
fn merge(now: &mut [u8], old: &[u8], counts: &[[u32; 2]], (limit, factor): (u64, u64)) {
    for ((now, &old), c) in now.iter_mut().zip(old).zip(counts) {
        let [a, b] = c.map(u64::from);
        let n = a + b;
        *now = old;
        if let Some(p) = (a * 256 + n / 2).checked_div(n) {
            let p = p.clamp(1, 255);
            let weight = factor * n.min(limit) / limit;
            *now = ((old as u64 * (256 - weight) + p * weight + 128) >> 8) as u8;
        }
    }
}
/// Read an adaptive decision and count it.
#[inline(always)]
pub fn bit(r: &mut Reader, p: u8, c: &mut [u32; 2]) -> bool {
    let v = r.bit(p);
    c[v as usize] += 1;
    v
}
/// Walk a tree of adaptive decisions, counting each.
#[inline]
pub fn tree(r: &mut Reader, t: &[i8], p: &[u8], c: &mut [[u32; 2]]) -> usize {
    let mut i = 0;
    loop {
        let v = t[i + bit(r, p[i / 2], &mut c[i / 2]) as usize];
        if v <= 0 {
            return -v as usize;
        }
        i = v as usize;
    }
}

#[test]
fn merge_preserves_unseen_probabilities_and_saturates_counts() {
    let mut p = [0; 4];
    merge(
        &mut p,
        &[128; 4],
        &[[0, 0], [20, 0], [200, 0], [0, 20]],
        (20, 128),
    );
    assert_eq!(p, [128, 192, 192, 65]);
}
