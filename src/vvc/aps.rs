// Adaptation parameter sets: loop filter coefficients, the luma mapping and
// scaling lists, H.266 7.3.2.6 and 7.3.2.18 to 7.3.2.20.
use super::*;
/// Twelve coefficients of a luma filter or six of a chroma filter, each with
/// an index of its clipping range.
#[derive(Clone, Copy, Debug)]
pub struct Taps<const N: usize> {
    pub value: [i16; N],
    pub clip: [u8; N],
}
#[derive(Clone, Default, Debug)]
pub struct Filters {
    pub luma: Vec<Taps<12>>,
    /// Luma filter of every class.
    pub class: [u8; 25],
    pub chroma: Vec<Taps<6>>,
    /// Filters of Cb and Cr from luma.
    pub cross: [Vec<[i16; 7]>; 2],
}
fn taps<const N: usize>(r: &mut Bits) -> Option<Taps<N>> {
    let mut t = Taps {
        value: [0; N],
        clip: [0; N],
    };
    for v in &mut t.value {
        let size = r.ue()?;
        if size > 128 {
            return None;
        }
        let sign = size > 0 && r.flag()?;
        *v = if sign { -(size as i16) } else { size as i16 }
    }
    Some(t)
}
impl Filters {
    fn parse(r: &mut Bits, chroma: bool) -> Option<Self> {
        let mut f = Self::default();
        let luma = r.flag()?;
        let mut parts = [false; 3];
        if chroma {
            parts = [r.flag()?, r.flag()?, r.flag()?]
        }
        if luma {
            f.read_luma(r)?;
        }
        if parts[0] {
            f.read_chroma(r)?;
        }
        for i in 0..2 {
            if !parts[1 + i] {
                continue;
            }
            f.read_cross(r, i)?;
        }
        Some(f)
    }
    fn read_cross(&mut self, r: &mut Bits, i: usize) -> Option<()> {
        let count = r.ue()?.checked_add(1)?;
        if count > 4 {
            return None;
        }
        for _ in 0..count {
            let mut t = [0; 7];
            for v in &mut t {
                let size = r.get(3)?;
                if size == 0 {
                    continue;
                }
                let sign = if r.flag()? { -1 } else { 1 };
                *v = sign << (size - 1)
            }
            self.cross[i].push(t)
        }
        Some(())
    }
    fn read_luma(&mut self, r: &mut Bits) -> Option<()> {
        let clip = r.flag()?;
        let count = r.ue()?.checked_add(1)?;
        if count > 25 {
            return None;
        }
        if count > 1 {
            for v in &mut self.class {
                *v = r.get(params::width(count))? as u8;
                if *v as usize >= count {
                    return None;
                }
            }
        }
        for _ in 0..count {
            self.luma.push(taps(r)?)
        }
        if clip {
            for v in self.luma.iter_mut().flat_map(|t| &mut t.clip) {
                *v = r.get(2)? as u8
            }
        }
        Some(())
    }
    fn read_chroma(&mut self, r: &mut Bits) -> Option<()> {
        let clip = r.flag()?;
        let count = r.ue()?.checked_add(1)?;
        if count > 8 {
            return None;
        }
        for _ in 0..count {
            let mut t: Taps<6> = taps(r)?;
            if clip {
                for v in &mut t.clip {
                    *v = r.get(2)? as u8
                }
            }
            self.chroma.push(t)
        }
        Some(())
    }
}
/// Changes to the evenly spread code words of the luma mapping.
#[derive(Clone, Default, Debug)]
pub struct Mapping {
    first: usize,
    last: usize,
    delta: [i32; 16],
    chroma: i32,
}
impl Mapping {
    fn parse(r: &mut Bits, chroma: bool) -> Option<Self> {
        let first = r.ue()?;
        let last = 15usize.checked_sub(r.ue()?)?;
        let bits = r.ue()?.checked_add(1)?;
        if first > last || bits > 15 {
            return None;
        }
        let mut m = Self {
            first,
            last,
            ..Default::default()
        };
        let mut signed = |bits: usize| {
            let v = r.get(bits)? as i32;
            Some(if v > 0 && r.flag()? { -v } else { v })
        };
        for v in &mut m.delta[first..=last] {
            *v = signed(bits)?
        }
        if chroma {
            m.chroma = signed(3)?
        }
        Some(m)
    }
}
/// Luma mapping tables for one bit depth, H.266 (93) to (100).
#[derive(Clone, Default)]
pub struct Curve {
    /// Mapped value of every sample value, and the way back.
    pub forward: Vec<u16>,
    pub inverse: Vec<u16>,
    /// First mapped value of every piece.
    pivot: [i32; 17],
    scale: [i32; 16],
    first: usize,
    last: usize,
}
impl Curve {
    pub fn new(m: &Mapping, depth: usize) -> Option<Self> {
        let log = depth - 4;
        let even = 1i32 << log;
        let mut c = Self {
            first: m.first,
            last: m.last,
            ..Default::default()
        };
        let words = Self::widths(m, depth, even)?;
        for (i, &word) in words.iter().enumerate() {
            c.pivot[i + 1] = c.pivot[i] + word;
            c.scale[i] = match word {
                0 => 1 << 11,
                v => even * (1 << 11) / (v + m.chroma),
            }
        }
        c.samples(depth, &words);
        Some(c)
    }
    fn widths(m: &Mapping, depth: usize, even: i32) -> Option<[i32; 16]> {
        let mut words = [0; 16];
        for (i, word) in words.iter_mut().enumerate().take(m.last + 1).skip(m.first) {
            *word = even + m.delta[i];
            // Reject what no encoder may choose and a division cannot take.
            if *word < even >> 3 || *word >= even << 3 || *word + m.chroma <= 0 {
                return None;
            }
        }
        if words.iter().sum::<i32>() >= 1 << depth {
            return None;
        }
        Some(words)
    }
    fn samples(&mut self, depth: usize, words: &[i32; 16]) {
        let log = depth - 4;
        let even = 1i32 << log;
        let top = (1i32 << depth) - 1;
        for v in 0..=top {
            let i = (v >> log) as usize;
            let slope = (words[i] * (1 << 11) + (1 << (log - 1))) >> log;
            let mapped = self.pivot[i] + ((slope * (v - ((i as i32) << log)) + (1 << 10)) >> 11);
            self.forward.push(mapped.clamp(0, top) as u16);
            let i = self.piece(v);
            let slope = match words[i] {
                0 => 0,
                w => even * (1 << 11) / w,
            };
            let back = ((i as i32) << log) + ((slope * (v - self.pivot[i]) + (1 << 10)) >> 11);
            self.inverse.push(back.clamp(0, top) as u16)
        }
    }
    fn piece(&self, v: i32) -> usize {
        (self.first..=self.last)
            .find(|&i| v < self.pivot[i + 1])
            .unwrap_or(self.last + 1)
            .min(15)
    }
    /// Scale of chroma residuals next to luma of an average mapped level.
    pub fn chroma(&self, level: i32) -> i32 {
        self.scale[self.piece(level)]
    }
}
/// Scaling matrices of 2x2, 4x4 and 8x8 factors by identifier, with separate
/// first factors for the larger blocks.
#[derive(Clone)]
pub struct Scaling {
    pub factor: [[u8; 64]; 28],
    pub first: [u8; 28],
}
impl Scaling {
    fn parse(r: &mut Bits, chroma: bool) -> Option<Self> {
        let mut s = Self {
            factor: [[16; 64]; 28],
            first: [16; 28],
        };
        for id in 0..28 {
            if !(chroma || id % 3 == 2 || id == 27) {
                continue;
            }
            if !s.read_prediction(r, id)? {
                s.read_factors(r, id)?;
            }
        }
        Some(s)
    }

    fn read_prediction(&mut self, r: &mut Bits, id: usize) -> Option<bool> {
        let copy = r.flag()?;
        let predict = !copy && r.flag()?;
        let mut back = 0;
        if (copy || predict) && !matches!(id, 0 | 2 | 8) {
            back = r.ue()?;
            if back > Self::max_back(id) {
                return None;
            }
        }
        if back > 0 {
            self.factor[id] = self.factor[id - back];
            self.first[id] = if id - back > 13 {
                self.first[id - back]
            } else {
                self.factor[id][0]
            }
        } else if !copy && !predict {
            self.factor[id] = [8; 64];
            self.first[id] = 8
        }
        Some(copy)
    }

    fn max_back(id: usize) -> usize {
        match id {
            0..2 => id,
            2..8 => id - 2,
            _ => id - 8,
        }
    }
    fn read_factors(&mut self, r: &mut Bits, id: usize) -> Option<()> {
        let log = match id {
            0..2 => 1,
            2..8 => 2,
            _ => 3,
        };
        let mut next = 0i32;
        let mut step = |next: &mut i32| {
            *next = (*next + r.se()?.clamp(-128, 127)) & 255;
            Some(())
        };
        if id > 13 {
            step(&mut next)?;
            self.first[id] = (self.first[id] as i32 + next) as u8
        }
        for &[x, y] in &scan(log, log)[..1 << (2 * log)] {
            if !(id > 25 && x >= 4 && y >= 4) {
                step(&mut next)?
            }
            let v = &mut self.factor[id][((y as usize) << log) + x as usize];
            *v = (*v as i32 + next) as u8
        }
        Some(())
    }
}
/// Diagonal scan of a block whose sides are powers of two up to eight, or a

const fn diagonal(w: usize, h: usize) -> [[u8; 2]; 64] {
    let mut out = [[0; 2]; 64];
    let (mut i, mut line) = (0, 0);
    while i < 1 << (w + h) && i < 64 {
        let mut x = 0;
        while x <= line {
            let y = line - x;
            if x < 1 << w && y < 1 << h && i < 64 {
                out[i] = [x as u8, y as u8];
                i += 1
            }
            x += 1
        }
        line += 1
    }
    out
}
/// sub-block with one longer side.
pub fn scan(w: usize, h: usize) -> &'static [[u8; 2]; 64] {
    static SCANS: [[[[u8; 2]; 64]; 5]; 5] = {
        let mut all = [[[[0; 2]; 64]; 5]; 5];
        let mut n = 0;
        while n < 25 {
            let (w, h) = (n / 5, n % 5);
            all[w][h] = diagonal(w, h);
            n += 1
        }
        all
    };
    &SCANS[w][h]
}
/// Contents of one parameter set.
pub enum Adaptation {
    Filters(Filters),
    Mapping(Mapping),
    Scaling(Box<Scaling>),
}
/// Identifier and contents of a set. Unknown types are nothing.
pub fn parse(r: &mut Bits) -> Option<(usize, Adaptation)> {
    let kind = r.get(3)?;
    let id = r.get(5)?;
    let chroma = r.flag()?;
    let set = match kind {
        0 => Adaptation::Filters(Filters::parse(r, chroma)?),
        1 => Adaptation::Mapping(Mapping::parse(r, chroma)?),
        2 => Adaptation::Scaling(Box::new(Scaling::parse(r, chroma)?)),
        _ => return None,
    };
    Some((id, set))
}
#[test]
fn diagonal_scans() {
    assert_eq!(scan(1, 1)[..4], [[0, 0], [0, 1], [1, 0], [1, 1]]);
    assert_eq!(scan(2, 0)[..4], [[0, 0], [1, 0], [2, 0], [3, 0]]);
    assert_eq!(scan(2, 2)[15], [3, 3]);
    assert_eq!(scan(3, 3)[63], [7, 7]);
    assert_eq!(scan(3, 1)[..4], [[0, 0], [0, 1], [1, 0], [1, 1]]);
}
#[test]
fn even_mapping_is_the_identity() {
    let m = Mapping {
        last: 15,
        ..Default::default()
    };
    // Sixteen full pieces are one code word too many.
    assert!(Curve::new(&m, 10).is_none());
    let m = Mapping {
        last: 14,
        ..Default::default()
    };
    let c = Curve::new(&m, 10).unwrap();
    assert!((0..960).all(|v| c.forward[v] == v as u16 && c.inverse[v] == v as u16));
    assert_eq!(c.chroma(500), 2048);
}
