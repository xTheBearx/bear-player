// Motion vectors and the pictures they point into.
use super::*;
/// Largest and smallest component of a vector.
const FAR: i32 = 1 << 17;
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Vector {
    pub x: i32,
    pub y: i32,
}
impl std::ops::Add for Vector {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self {
            x: self.x + o.x,
            y: self.y + o.y,
        }
    }
}
impl std::ops::Sub for Vector {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self {
            x: self.x - o.x,
            y: self.y - o.y,
        }
    }
}
impl Vector {
    pub const ZERO: Self = Self { x: 0, y: 0 };
    pub fn map(self, f: impl Fn(i32) -> i32) -> Self {
        Self {
            x: f(self.x),
            y: f(self.y),
        }
    }
    /// Drop low bits with halves rounded towards zero, H.266 8.5.2.14.
    pub fn round(self, right: u32) -> Self {
        let half = if right == 0 {
            0
        } else {
            (1 << (right - 1)) - 1
        };
        self.map(|v| v.signum() * ((v.abs() + half) >> right))
    }
    /// Round to a coarser grid.
    pub fn snap(self, shift: u32) -> Self {
        self.round(shift).map(|v| v << shift)
    }
    /// Keep 18 bits of a sum.
    pub fn wrap(self) -> Self {
        self.map(|v| ((v + FAR) & (2 * FAR - 1)) - FAR)
    }
    pub fn clip(self) -> Self {
        self.map(|v| v.clamp(-FAR, FAR - 1))
    }
    /// Stretch from one distance between pictures to another.
    pub fn stretch(self, to: i32, from: i32) -> Self {
        let from = from.clamp(-128, 127);
        if from == 0 {
            return self;
        }
        let tx = (16384 + (from.abs() >> 1)) / from;
        let f = ((to.clamp(-128, 127) * tx + 32) >> 6).clamp(-4096, 4095);
        self.map(|v| (f * v + 128 - (f * v >= 0) as i32) >> 8)
            .clip()
    }
    /// The reduced precision of vectors kept for later pictures.
    pub fn compress(self) -> Self {
        self.map(|v| {
            let f = ((v ^ (v >> 17)) | 31).ilog2() - 4;
            (v + ((1 << f) >> 2)) & ((-1 << f) >> 1)
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    pub v: [Vector; 2],
    pub refs: [i8; 2],
    /// Weights of the two predictions.
    pub weight: u8,
    /// Half sample positions use the smoother filter.
    pub half: bool,
}
impl Motion {
    pub const INTRA: Self = Self {
        v: [Vector::ZERO; 2],
        refs: [-1; 2],
        weight: 0,
        half: false,
    };
    pub fn both(&self) -> bool {
        self.refs[0] >= 0 && self.refs[1] >= 0
    }
    /// Whether both point at the same samples.
    pub fn same(&self, o: &Self) -> bool {
        self.v == o.v && self.refs == o.refs
    }
    /// The smallest units have one prediction only.
    pub fn restrict(&mut self, w: usize, h: usize) {
        if self.both() && w + h == 12 {
            self.v[1] = Vector::ZERO;
            self.refs[1] = -1;
            self.weight = 0
        }
    }
}
/// A reference picture as the current slice sees it.
#[derive(Clone)]
pub struct Target {
    pub pic: Arc<Canvas>,
    pub poc: i32,
    pub long: bool,
    /// Size or scaling window differ from those of the current picture.
    pub other: bool,
    /// Steps between samples in units of 1/16384.
    pub scale: [i32; 2],
    /// Samples that may be used: left, top, right and bottom, exclusive.
    pub limits: [i32; 4],
}
/// Active reference pictures of a slice.
#[derive(Clone, Default)]
pub struct Targets {
    pub list: [Vec<Target>; 2],
    /// No reference follows the current picture.
    pub past: bool,
    /// Entries at equal positions in both directions.
    pub pair: Option<[i8; 2]>,
    /// Picture with the motion of earlier blocks at the same place.
    pub collocated: Option<Arc<Canvas>>,
}
impl Targets {
    /// Fill in what follows from the counts of the pictures.
    pub fn arrange(&mut self, poc: i32) {
        self.past = self.list.iter().flatten().all(|t| t.poc <= poc);
        let nearest = |list: &[Target], after: bool| {
            list.iter()
                .enumerate()
                .filter(|(_, t)| !t.long && t.poc != poc && (t.poc > poc) == after)
                .min_by_key(|(_, t)| t.poc.abs_diff(poc))
                .map(|(i, _)| i as i8)
        };
        let [a, b] = &self.list;
        let find = |after| Some([nearest(a, after)?, nearest(b, !after)?]);
        self.pair = find(false).or_else(|| find(true))
    }
}
#[test]
fn vectors_round_and_stretch() {
    let v = Vector { x: -9, y: 24 };
    assert_eq!(v.round(4), Vector { x: -1, y: 1 });
    assert_eq!(v.snap(3), Vector { x: -8, y: 24 });
    assert_eq!(v.stretch(4, 2), Vector { x: -18, y: 48 });
    assert_eq!(v.stretch(-2, 2), Vector { x: 9, y: -24 });
    let far = Vector {
        x: FAR,
        y: -FAR - 1,
    };
    assert_eq!(
        far.wrap(),
        Vector {
            x: -FAR,
            y: FAR - 1
        }
    );
    // Small vectors are kept whole, larger ones lose low bits.
    assert_eq!(
        Vector { x: -30, y: 31 }.compress(),
        Vector { x: -30, y: 31 }
    );
    assert_eq!(Vector { x: 129, y: 0 }.compress().x, 128);
}
