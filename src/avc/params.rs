// Sequence and picture parameter sets, ITU-T H.264 sections 7.3.2 and 7.4.2.
use super::{read::Reader, tables::ZIGZAG4, tables::ZIGZAG8};
use crate::color::Signal;

mod groups;
pub use groups::Groups;

pub type Lists = ([[u8; 16]; 6], [[u8; 64]; 6]);

#[derive(Clone, Debug, Default)]
pub struct Sps {
    pub profile: u32,
    pub constraints: u32,
    pub level: u32,
    /// Chroma format: 0 mono, 1 4:2:0, 2 4:2:2, 3 4:4:4.
    pub format: usize,
    /// Three independently coded colour planes.
    pub separate: bool,
    pub depth: [usize; 2],
    pub lossless: bool,
    /// Scaling lists, or None for flat scaling.
    lists: Option<Lists>,
    pub frame_bits: usize,
    pub poc_type: u32,
    pub poc_bits: usize,
    pub delta_always_zero: bool,
    pub offset_non_ref: i32,
    pub offset_bottom: i32,
    pub cycle: Vec<i32>,
    pub refs: usize,
    pub gaps: bool,
    /// Width in macroblocks.
    pub cols: usize,
    /// Frame height in macroblocks.
    pub rows: usize,
    pub frame_only: bool,
    pub mbaff: bool,
    pub direct8: bool,
    /// Cropping in luma samples: left, right, top and bottom.
    pub crop: [usize; 4],
    pub signal: Option<Signal>,
    /// Width of a pixel over its height.
    pub shape: Option<f64>,
    pub fps: Option<f64>,
}
impl Sps {
    pub fn size(&self) -> (usize, usize) {
        let [l, r, t, b] = self.crop;
        (self.cols * 16 - l - r, self.rows * 16 - t - b)
    }
    /// Every picture is coded without references.
    pub fn intra(&self) -> bool {
        self.profile == 44
            || self.constraints & 16 != 0 && matches!(self.profile, 86 | 100 | 110 | 122 | 244)
    }
    /// Chroma layout used by the macroblock syntax.
    pub fn array(&self) -> usize {
        if self.separate { 0 } else { self.format }
    }
    /// Horizontal and vertical chroma subsampling shifts.
    pub fn shifts(&self) -> (usize, usize) {
        match self.format {
            1 => (1, 1),
            2 => (1, 0),
            _ => (0, 0),
        }
    }
    pub fn parse(r: &mut Reader) -> Option<(usize, Self)> {
        let mut sps = Self {
            profile: r.get(8),
            constraints: r.get(8),
            // The level only announces limits.
            level: r.get(8),
            format: 1,
            depth: [8, 8],
            ..Self::default()
        };
        let id = r.ue() as usize;
        if id > 31 {
            return None;
        }
        sps.sample_format(r)?;
        sps.picture_order(r)?;
        sps.geometry(r)?;
        if r.flag() {
            sps.crop_window(r);
        }
        if r.flag() {
            sps.vui(r)
        }
        Some((id, sps))
    }
    fn sample_format(&mut self, r: &mut Reader) -> Option<()> {
        if matches!(
            self.profile,
            100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 134 | 135 | 138 | 139
        ) {
            self.format = r.ue() as usize;
            if self.format > 3 {
                return None;
            }
            self.separate = self.format == 3 && r.flag();
            self.depth = [r.ue() as usize, r.ue() as usize];
            if self.depth[0] > 6 || self.depth[1] > 6 {
                return None;
            }
            self.depth = self.depth.map(|v| v + 8);
            self.lossless = r.flag();
            if r.flag() {
                self.lists = Some(scaling(r, None, if self.format == 3 { 6 } else { 2 }));
            }
        }

        Some(())
    }
    fn picture_order(&mut self, r: &mut Reader) -> Option<()> {
        self.frame_bits = r.ue() as usize + 4;
        self.poc_type = r.ue();
        if self.frame_bits > 16 || self.poc_type > 2 {
            return None;
        }
        if self.poc_type == 0 {
            self.poc_bits = r.ue() as usize + 4;
            if self.poc_bits > 16 {
                return None;
            }
        } else if self.poc_type == 1 {
            self.delta_always_zero = r.flag();
            self.offset_non_ref = r.se();
            self.offset_bottom = r.se();
            let n = r.ue();
            if n > 255 {
                return None;
            }
            self.cycle = (0..n).map(|_| r.se()).collect();
        }

        Some(())
    }
    fn geometry(&mut self, r: &mut Reader) -> Option<()> {
        self.refs = r.ue() as usize;
        self.gaps = r.flag();
        self.cols = (r.ue() as usize).wrapping_add(1);
        let units = (r.ue() as usize).wrapping_add(1);
        if self.refs > 16 || !(1..=1024).contains(&self.cols) || !(1..=1024).contains(&units) {
            return None;
        }
        self.frame_only = r.flag();
        self.mbaff = !self.frame_only && r.flag();
        self.rows = if self.frame_only { units } else { units * 2 };
        self.direct8 = r.flag();
        if self.rows > 1024 || self.cols * self.rows > 1 << 18 || r.over() {
            return None;
        }

        Some(())
    }
    fn crop_window(&mut self, r: &mut Reader) {
        let (x, y) = match self.format {
            1 => (2, 2),
            2 => (2, 1),
            _ => (1, 1),
        };
        let y = if self.frame_only { y } else { y * 2 };
        self.crop = [x, x, y, y].map(|unit| (r.ue() as usize).saturating_mul(unit));
        // Damaged offsets would leave no picture. Show everything instead.
        if self.crop[0].saturating_add(self.crop[1]) >= self.cols * 16
            || self.crop[2].saturating_add(self.crop[3]) >= self.rows * 16
        {
            self.crop = [0; 4]
        }
    }

    fn signal_info(&mut self, r: &mut Reader) -> bool {
        if r.flag() {
            r.get(3);
            let mut signal = Signal {
                full: r.flag(),
                ..Default::default()
            };
            if r.flag() {
                signal.primaries = r.get(8) as usize;
                signal.transfer = r.get(8) as usize;
                signal.matrix = r.get(8) as usize;
            }
            // Some writers truncate the optional part.
            if r.over() {
                return false;
            }
            self.signal = Some(signal);
        }
        true
    }
    fn vui(&mut self, r: &mut Reader) {
        if r.flag() {
            let kind = r.get(8) as usize;
            let mut own = (0, 0);
            if kind == 255 {
                own = (r.get(16) as usize, r.get(16) as usize)
            }
            self.shape = crate::shape::listed(kind, own).filter(|_| !r.over())
        }
        if r.flag() {
            r.get(1);
        }
        if !self.signal_info(r) {
            return;
        }
        if r.flag() {
            r.ue();
            r.ue();
        }
        if r.flag() {
            let (tick, clock) = (r.get(32), r.get(32));
            r.get(1);
            if tick != 0 && clock != 0 && !r.over() {
                self.fps = Some(clock as f64 / (tick as f64 * 2.))
            }
        }
    }
}

const DEFAULT4: [[u8; 16]; 2] = [
    [
        6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42,
    ],
    [
        10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34,
    ],
];
const DEFAULT8: [[u8; 64]; 2] = [
    [
        6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25,
        25, 25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31,
        31, 31, 31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
    ],
    [
        9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22,
        22, 22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27,
        27, 27, 27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
    ],
];
fn list<const N: usize>(r: &mut Reader, fallback: [u8; N], default: [u8; N]) -> [u8; N] {
    if !r.flag() {
        return fallback;
    }
    let (mut last, mut next) = (8i32, 8i32);
    let mut out = [0; N];
    for (i, value) in out.iter_mut().enumerate() {
        if next != 0 {
            next = (last + r.se()) & 255;
            if i == 0 && next == 0 {
                return default;
            }
        }
        if next != 0 {
            last = next
        }
        *value = last as u8
    }
    out
}

// Lists stay in zigzag order. A missing list repeats an earlier one, or the
// sequence list or the default when it is the first.
fn scaling(r: &mut Reader, base: Option<&Lists>, large: usize) -> Lists {
    let mut out = ([[0; 16]; 6], [[0; 64]; 6]);
    for i in 0..6 {
        let default = DEFAULT4[i / 3];
        let fallback = if i % 3 > 0 {
            out.0[i - 1]
        } else {
            base.map_or(default, |b| b.0[i])
        };
        out.0[i] = list(r, fallback, default)
    }
    for i in 0..6 {
        let default = DEFAULT8[i % 2];
        let fallback = if i > 1 {
            out.1[i - 2]
        } else {
            base.map_or(default, |b| b.1[i])
        };
        out.1[i] = if i < large {
            list(r, fallback, default)
        } else {
            fallback
        }
    }
    out
}

/// Level scale factors before the shift by QP / 6, in raster order.
pub struct Scales {
    pub four: [[[i32; 16]; 6]; 6],
    pub eight: [[[i32; 64]; 6]; 6],
}
const V4: [[i32; 3]; 6] = [
    [10, 16, 13],
    [11, 18, 14],
    [13, 20, 16],
    [14, 23, 18],
    [16, 25, 20],
    [18, 29, 23],
];
const V8: [[i32; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];
impl Scales {
    fn new((four, eight): &Lists) -> Box<Self> {
        let mut out = Box::new(Self {
            four: [[[0; 16]; 6]; 6],
            eight: [[[0; 64]; 6]; 6],
        });
        for i in 0..6 {
            for q in 0..6 {
                out.fill_scales(i, q, four, eight);
            }
        }
        out
    }
    fn fill_scales(&mut self, i: usize, q: usize, four: &[[u8; 16]; 6], eight: &[[u8; 64]; 6]) {
        for (k, &pos) in ZIGZAG4.iter().enumerate() {
            let (x, y) = (pos as usize % 4, pos as usize / 4);
            let class = if x % 2 != y % 2 { 2 } else { x % 2 };
            self.four[i][q][pos as usize] = four[i][k] as i32 * V4[q][class]
        }
        for (k, &pos) in ZIGZAG8.iter().enumerate() {
            let (x, y) = (pos as usize % 8, pos as usize / 8);
            let class = [0, 3, 4, 3, 3, 1, 5, 1, 4, 5, 2, 5, 3, 1, 5, 1][y % 4 * 4 + x % 4];
            self.eight[i][q][pos as usize] = eight[i][k] as i32 * V8[q][class]
        }
    }
}

pub struct Pps {
    pub cabac: bool,
    pub bottom_delta: bool,
    pub groups: Option<Groups>,
    pub active: [usize; 2],
    pub weighted: bool,
    pub bipred: u32,
    pub qp: i32,
    pub qs: i32,
    pub chroma: [i32; 2],
    pub filter: bool,
    pub constrained: bool,
    pub redundant: bool,
    pub transform8: bool,
    /// Scaling lists in the order of the scan.
    pub lists: Box<Lists>,
    pub scales: Box<Scales>,
}
/// Sequence parameter set used by a picture parameter set.
pub fn owner(r: &mut Reader) -> Option<(usize, usize)> {
    let (id, sps) = (r.ue() as usize, r.ue() as usize);
    (id < 256 && sps < 32).then_some((id, sps))
}

/// Fields common to pictures with and without the optional transform data.
struct PictureFields {
    cabac: bool,
    bottom_delta: bool,
    groups: Option<Groups>,
    active: [usize; 2],
    weighted: bool,
    bipred: u32,
    qp: i32,
    qs: i32,
    first: i32,
    filter: bool,
    constrained: bool,
    redundant: bool,
}

impl PictureFields {
    fn read(r: &mut Reader) -> Option<Self> {
        owner(r)?;
        let cabac = r.flag();
        let bottom_delta = r.flag();
        let count = r.ue() as usize + 1;

        let groups = if count > 1 {
            Some(Groups::parse(r, count)?)
        } else {
            None
        };
        let base = Self {
            cabac,
            bottom_delta,
            groups,
            active: [r.ue() as usize + 1, r.ue() as usize + 1],
            weighted: r.flag(),
            bipred: r.get(2),
            qp: 26 + r.se(),
            qs: 26 + r.se(),
            first: r.se(),
            filter: r.flag(),
            constrained: r.flag(),
            redundant: r.flag(),
        };
        base.valid(r).then_some(base)
    }

    fn valid(&self, r: &Reader) -> bool {
        !self.active.iter().any(|&n| n > 32)
            && self.bipred <= 2
            && (-48..=51).contains(&self.qp)
            && (-12..=12).contains(&self.first)
            && !r.over()
    }

    fn extensions(&self, r: &mut Reader, sps: &Sps) -> Option<(bool, i32, Lists)> {
        let first = self.first;
        let (mut transform8, mut second) = (false, first);
        let mut lists = sps.lists.unwrap_or(([[16; 16]; 6], [[16; 64]; 6]));
        if r.more() {
            transform8 = r.flag();
            if r.flag() {
                let large = match (transform8, sps.format) {
                    (false, _) => 0,
                    (_, 3) => 6,
                    _ => 2,
                };
                lists = scaling(r, sps.lists.as_ref(), large);
            }
            second = r.se();
            if !(-12..=12).contains(&second) {
                return None;
            }
        }

        Some((transform8, second, lists))
    }
}
impl Pps {
    /// Parsing depends on the sequence, so it happens when the set is used.
    pub fn parse(r: &mut Reader, sps: &Sps) -> Option<Self> {
        let base = PictureFields::read(r)?;
        let (transform8, second, lists) = base.extensions(r, sps)?;
        Some(Self {
            cabac: base.cabac,
            bottom_delta: base.bottom_delta,
            groups: base.groups,
            active: base.active,
            weighted: base.weighted,
            bipred: base.bipred,
            qp: base.qp,
            qs: base.qs,
            chroma: [base.first, second],
            filter: base.filter,
            constrained: base.constrained,
            redundant: base.redundant,
            transform8,
            scales: Scales::new(&lists),
            lists: Box::new(lists),
        })
    }
}

#[test]
fn absent_scaling_lists_follow_their_own_plane_fallbacks() {
    let base = ([[11; 16]; 6], std::array::from_fn(|i| [22 + i as u8; 64]));
    let mut r = Reader::new(&[0; 16]);
    let (small, large) = scaling(&mut r, Some(&base), 2);
    assert_eq!(r.pos, 8);
    assert_eq!(small, base.0);
    for (i, list) in large.iter().enumerate() {
        assert_eq!(list, &base.1[i % 2]);
    }
}
