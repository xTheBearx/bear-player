// Sequence and picture parameter sets, ITU-T H.264 sections 7.3.2 and 7.4.2.
use super::{read::Reader, tables::ZIGZAG4, tables::ZIGZAG8};
use crate::color::Signal;

pub type Lists = ([[u8; 16]; 6], [[u8; 64]; 6]);

#[derive(Clone, Debug)]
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
        let profile = r.get(8);
        let constraints = r.get(8);
        // The level only announces limits.
        let level = r.get(8);
        let id = r.ue() as usize;
        if id > 31 {
            return None;
        }
        let (mut format, mut separate, mut depth, mut lossless) = (1, false, [8, 8], false);
        let mut lists = None;
        if matches!(
            profile,
            100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 134 | 135 | 138 | 139
        ) {
            format = r.ue() as usize;
            if format > 3 {
                return None;
            }
            separate = format == 3 && r.flag();
            depth = [r.ue() as usize, r.ue() as usize];
            if depth[0] > 6 || depth[1] > 6 {
                return None;
            }
            depth = depth.map(|v| v + 8);
            lossless = r.flag();
            if r.flag() {
                lists = Some(scaling(r, None, if format == 3 { 6 } else { 2 }));
            }
        }
        let frame_bits = r.ue() as usize + 4;
        let poc_type = r.ue();
        if frame_bits > 16 || poc_type > 2 {
            return None;
        }
        let mut poc_bits = 0;
        let mut delta_always_zero = false;
        let (mut offset_non_ref, mut offset_bottom, mut cycle) = (0, 0, vec![]);
        if poc_type == 0 {
            poc_bits = r.ue() as usize + 4;
            if poc_bits > 16 {
                return None;
            }
        } else if poc_type == 1 {
            delta_always_zero = r.flag();
            offset_non_ref = r.se();
            offset_bottom = r.se();
            let n = r.ue();
            if n > 255 {
                return None;
            }
            cycle = (0..n).map(|_| r.se()).collect();
        }
        let refs = r.ue() as usize;
        let gaps = r.flag();
        let cols = (r.ue() as usize).wrapping_add(1);
        let units = (r.ue() as usize).wrapping_add(1);
        if refs > 16 || !(1..=1024).contains(&cols) || !(1..=1024).contains(&units) {
            return None;
        }
        let frame_only = r.flag();
        let mbaff = !frame_only && r.flag();
        let rows = if frame_only { units } else { units * 2 };
        let direct8 = r.flag();
        if rows > 1024 || cols * rows > 1 << 18 || r.over() {
            return None;
        }
        let mut crop = [0; 4];
        if r.flag() {
            let (x, y) = match format {
                1 => (2, 2),
                2 => (2, 1),
                _ => (1, 1),
            };
            let y = if frame_only { y } else { y * 2 };
            crop = [x, x, y, y].map(|unit| (r.ue() as usize).saturating_mul(unit));
            // Damaged offsets would leave no picture. Show everything instead.
            if crop[0].saturating_add(crop[1]) >= cols * 16
                || crop[2].saturating_add(crop[3]) >= rows * 16
            {
                crop = [0; 4]
            }
        }
        let mut sps = Self {
            profile,
            constraints,
            level,
            format,
            separate,
            depth,
            lossless,
            lists,
            frame_bits,
            poc_type,
            poc_bits,
            delta_always_zero,
            offset_non_ref,
            offset_bottom,
            cycle,
            refs,
            gaps,
            cols,
            rows,
            frame_only,
            mbaff,
            direct8,
            crop,
            signal: None,
            shape: None,
            fps: None,
        };
        if r.flag() {
            sps.vui(r)
        }
        Some((id, sps))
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
                return;
            }
            self.signal = Some(signal);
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
// Lists stay in zigzag order. A missing list repeats an earlier one, or the
// sequence list or the default when it is the first.
fn scaling(r: &mut Reader, base: Option<&Lists>, large: usize) -> Lists {
    fn list<const N: usize>(r: &mut Reader, fallback: [u8; N], default: [u8; N]) -> [u8; N] {
        if !r.flag() {
            return fallback;
        }
        let (mut last, mut next) = (8i32, 8i32);
        let mut out = [0; N];
        for i in 0..N {
            if next != 0 {
                next = (last + r.se()) & 255;
                if i == 0 && next == 0 {
                    return default;
                }
            }
            if next != 0 {
                last = next
            }
            out[i] = last as u8
        }
        out
    }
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
impl Scales {
    fn new((four, eight): &Lists) -> Box<Self> {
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
        let mut out = Box::new(Self {
            four: [[[0; 16]; 6]; 6],
            eight: [[[0; 64]; 6]; 6],
        });
        for i in 0..6 {
            for q in 0..6 {
                for (k, &pos) in ZIGZAG4.iter().enumerate() {
                    let (x, y) = (pos as usize % 4, pos as usize / 4);
                    let class = if x % 2 != y % 2 { 2 } else { x % 2 };
                    out.four[i][q][pos as usize] = four[i][k] as i32 * V4[q][class]
                }
                for (k, &pos) in ZIGZAG8.iter().enumerate() {
                    let (x, y) = (pos as usize % 8, pos as usize / 8);
                    let class = [0, 3, 4, 3, 3, 1, 5, 1, 4, 5, 2, 5, 3, 1, 5, 1][y % 4 * 4 + x % 4];
                    out.eight[i][q][pos as usize] = eight[i][k] as i32 * V8[q][class]
                }
            }
        }
        out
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
/// Slice group map description for flexible macroblock ordering.
#[derive(Clone, Debug, PartialEq)]
pub struct Groups {
    pub count: usize,
    pub kind: u32,
    pub runs: Vec<usize>,
    pub boxes: Vec<(usize, usize)>,
    pub reverse: bool,
    pub rate: usize,
    pub ids: Vec<u8>,
}
impl Groups {
    /// Slice group of every macroblock address, section 8.2.2.
    pub fn map(&self, sps: &Sps, field: bool, cycle: usize) -> Vec<u8> {
        let w = sps.cols;
        let h = sps.rows / if sps.frame_only { 1 } else { 2 };
        let size = w * h;
        let first = cycle.saturating_mul(self.rate).min(size);
        let upper = if self.reverse { size - first } else { first };
        let (front, back) = (self.reverse as u8, !self.reverse as u8);
        let mut map = vec![0u8; size];
        match self.kind {
            0 => {
                let mut i = 0;
                for g in (0..self.count).cycle() {
                    if i >= size {
                        break;
                    }
                    let end = i.saturating_add(self.runs[g]).min(size);
                    map[i..end].fill(g as u8);
                    i = end
                }
            }
            1 => {
                for (i, v) in map.iter_mut().enumerate() {
                    *v = ((i % w + i / w * self.count / 2) % self.count) as u8
                }
            }
            2 => {
                map.fill(self.count as u8 - 1);
                for (g, &(a, b)) in self.boxes.iter().enumerate().rev() {
                    for y in a / w..(b / w + 1).min(h) {
                        for x in a % w..b % w + 1 {
                            map[y * w + x] = g as u8
                        }
                    }
                }
            }
            3 => {
                map.fill(1);
                let (w, h) = (w as i32, h as i32);
                let r = self.reverse as i32;
                let (mut x, mut y) = ((w - r) / 2, (h - r) / 2);
                let (mut left, mut top, mut right, mut bottom) = (x, y, x, y);
                let (mut dx, mut dy) = (r - 1, r);
                let mut k = 0;
                while k < first {
                    let v = &mut map[(y * w + x) as usize];
                    k += *v as usize;
                    *v = 0;
                    if dx == -1 && x == left {
                        left = (left - 1).max(0);
                        x = left;
                        (dx, dy) = (0, 2 * r - 1)
                    } else if dx == 1 && x == right {
                        right = (right + 1).min(w - 1);
                        x = right;
                        (dx, dy) = (0, 1 - 2 * r)
                    } else if dy == -1 && y == top {
                        top = (top - 1).max(0);
                        y = top;
                        (dx, dy) = (1 - 2 * r, 0)
                    } else if dy == 1 && y == bottom {
                        bottom = (bottom + 1).min(h - 1);
                        y = bottom;
                        (dx, dy) = (2 * r - 1, 0)
                    } else {
                        (x, y) = (x + dx, y + dy)
                    }
                }
            }
            4 => {
                map[..upper].fill(front);
                map[upper..].fill(back)
            }
            5 => {
                for k in 0..size {
                    map[k % h * w + k / h] = if k < upper { front } else { back }
                }
            }
            _ => {
                for (v, &g) in map.iter_mut().zip(&self.ids) {
                    *v = g
                }
            }
        }
        if sps.frame_only || field {
            return map;
        }
        (0..size * 2)
            .map(|i| {
                if sps.mbaff {
                    map[i / 2]
                } else {
                    map[i / (2 * w) * w + i % w]
                }
            })
            .collect()
    }
}
/// Sequence parameter set used by a picture parameter set.
pub fn owner(r: &mut Reader) -> Option<(usize, usize)> {
    let (id, sps) = (r.ue() as usize, r.ue() as usize);
    (id < 256 && sps < 32).then_some((id, sps))
}
impl Pps {
    /// Parsing depends on the sequence, so it happens when the set is used.
    pub fn parse(r: &mut Reader, sps: &Sps) -> Option<Self> {
        owner(r)?;
        let cabac = r.flag();
        let bottom_delta = r.flag();
        let count = r.ue() as usize + 1;
        let mut groups = None;
        if count > 1 {
            if count > 8 {
                return None;
            }
            let mut g = Groups {
                count,
                kind: r.ue(),
                runs: vec![],
                boxes: vec![],
                reverse: false,
                rate: 0,
                ids: vec![],
            };
            match g.kind {
                0 => g.runs = (0..count).map(|_| r.ue() as usize + 1).collect(),
                1 => (),
                2 => {
                    g.boxes = (1..count)
                        .map(|_| (r.ue() as usize, r.ue() as usize))
                        .collect()
                }
                3..=5 => {
                    g.reverse = r.flag();
                    g.rate = r.ue() as usize + 1
                }
                6 => {
                    let n = r.ue() as usize + 1;
                    if n > 1 << 18 {
                        return None;
                    }
                    let bits = (count - 1).ilog2() as usize + 1;
                    g.ids = (0..n).map(|_| r.get(bits) as u8).collect()
                }
                _ => return None,
            }
            groups = Some(g)
        }
        let active = [r.ue() as usize + 1, r.ue() as usize + 1];
        let weighted = r.flag();
        let bipred = r.get(2);
        let (qp, qs) = (26 + r.se(), 26 + r.se());
        let first = r.se();
        let filter = r.flag();
        let constrained = r.flag();
        let redundant = r.flag();
        if active.iter().any(|&n| n > 32)
            || bipred > 2
            || !(-48..=51).contains(&qp)
            || !(-12..=12).contains(&first)
            || r.over()
        {
            return None;
        }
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
        Some(Self {
            cabac,
            bottom_delta,
            groups,
            active,
            weighted,
            bipred,
            qp,
            qs,
            chroma: [first, second],
            filter,
            constrained,
            redundant,
            transform8,
            scales: Scales::new(&lists),
            lists: Box::new(lists),
        })
    }
}
