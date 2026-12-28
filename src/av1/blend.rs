//! AV1 7.11.3.11–14. Wedge and intra-mode prediction masks.
use super::Symbols;
const BOOK: [[usize; 3]; 48] = [
    [2, 4, 4],
    [3, 4, 4],
    [4, 4, 4],
    [5, 4, 4],
    [0, 4, 2],
    [0, 4, 4],
    [0, 4, 6],
    [1, 4, 4],
    [2, 4, 2],
    [2, 4, 6],
    [5, 4, 2],
    [5, 4, 6],
    [3, 2, 4],
    [3, 6, 4],
    [4, 2, 4],
    [4, 6, 4],
    [2, 4, 4],
    [3, 4, 4],
    [4, 4, 4],
    [5, 4, 4],
    [1, 2, 4],
    [1, 4, 4],
    [1, 6, 4],
    [0, 4, 4],
    [2, 4, 2],
    [2, 4, 6],
    [5, 4, 2],
    [5, 4, 6],
    [3, 2, 4],
    [3, 6, 4],
    [4, 2, 4],
    [4, 6, 4],
    [2, 4, 4],
    [3, 4, 4],
    [4, 4, 4],
    [5, 4, 4],
    [0, 4, 2],
    [0, 4, 6],
    [1, 2, 4],
    [1, 6, 4],
    [2, 4, 2],
    [2, 4, 6],
    [5, 4, 2],
    [5, 4, 6],
    [3, 2, 4],
    [3, 6, 4],
    [4, 2, 4],
    [4, 6, 4],
];
const SCALE: [i32; 128] = [
    60, 58, 56, 54, 52, 50, 48, 47, 45, 44, 42, 41, 39, 38, 37, 35, 34, 33, 32, 31, 30, 29, 28, 27,
    26, 25, 24, 23, 22, 22, 21, 20, 19, 19, 18, 18, 17, 16, 16, 15, 15, 14, 14, 13, 13, 12, 12, 12,
    11, 11, 10, 10, 10, 9, 9, 9, 8, 8, 8, 8, 7, 7, 7, 7, 6, 6, 6, 6, 6, 5, 5, 5, 5, 5, 4, 4, 4, 4,
    4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];
const ODD: [i32; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 2, 6,
    18, 37, 53, 60, 63, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64,
];
const EVEN: [i32; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 4, 11,
    27, 46, 58, 62, 63, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64,
];
const VERTICAL: [i32; 64] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 7,
    21, 43, 57, 62, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64, 64,
    64, 64, 64, 64, 64, 64, 64, 64, 64,
];
const SMOOTH: [i32; 60] = [
    255, 149, 85, 64, 255, 197, 146, 105, 73, 50, 37, 32, 255, 225, 196, 170, 145, 123, 102, 84,
    68, 54, 43, 33, 26, 20, 17, 16, 255, 240, 225, 210, 196, 182, 169, 157, 145, 133, 122, 111,
    101, 92, 83, 74, 66, 59, 52, 45, 39, 34, 29, 25, 21, 17, 14, 12, 10, 9, 8, 8,
];
#[derive(Clone)]
pub(super) struct Model {
    modes: [[usize; 5]; 3],
    flags: [[usize; 3]; 7],
    pub(super) indices: [[usize; 17]; 9],
}
impl Default for Model {
    fn default() -> Self {
        Self {
            modes: [
                [1875, 11082, 27332, 32768, 0],
                [2473, 9996, 26388, 32768, 0],
                [4238, 11537, 25926, 32768, 0],
            ],
            flags: [
                [20036, 32768, 0],
                [24957, 32768, 0],
                [26704, 32768, 0],
                [27530, 32768, 0],
                [29564, 32768, 0],
                [29444, 32768, 0],
                [26872, 32768, 0],
            ],
            indices: [
                [
                    2438, 4440, 6599, 8663, 11005, 12874, 15751, 18094, 20359, 22362, 24127, 25702,
                    27752, 29450, 31171, 32768, 0,
                ],
                [
                    806, 3266, 6005, 6738, 7218, 7367, 7771, 14588, 16323, 17367, 18452, 19422,
                    22839, 26127, 29629, 32768, 0,
                ],
                [
                    2779, 3738, 4683, 7213, 7775, 8017, 8655, 14357, 17939, 21332, 24520, 27470,
                    29456, 30529, 31656, 32768, 0,
                ],
                [
                    1684, 3625, 5675, 7108, 9302, 11274, 14429, 17144, 19163, 20961, 22884, 24471,
                    26719, 28714, 30877, 32768, 0,
                ],
                [
                    1142, 3491, 6277, 7314, 8089, 8355, 9023, 13624, 15369, 16730, 18114, 19313,
                    22521, 26012, 29550, 32768, 0,
                ],
                [
                    2742, 4195, 5727, 8035, 8980, 9336, 10146, 14124, 17270, 20533, 23434, 25972,
                    27944, 29570, 31416, 32768, 0,
                ],
                [
                    1727, 3948, 6101, 7796, 9841, 12344, 15766, 18944, 20638, 22038, 23963, 25311,
                    26988, 28766, 31012, 32768, 0,
                ],
                [
                    154, 987, 1925, 2051, 2088, 2111, 2151, 23033, 23703, 24284, 24985, 25684,
                    27259, 28883, 30911, 32768, 0,
                ],
                [
                    1135, 1322, 1493, 2635, 2696, 2737, 2770, 21016, 22935, 25057, 27251, 29173,
                    30089, 30960, 31933, 32768, 0,
                ],
            ],
        }
    }
}
impl Model {
    pub fn reset(&mut self) {
        for a in &mut self.modes {
            a[4] = 0
        }
        for a in &mut self.flags {
            a[2] = 0
        }
        for a in &mut self.indices {
            a[16] = 0
        }
    }
    pub fn read(&mut self, s: &mut Symbols, w: usize, h: usize) -> Option<Blend> {
        let group = (w.min(h).ilog2() - 3) as usize;
        let size = 3 * group
            + if w == h {
                0
            } else if w < h {
                1
            } else {
                2
            };
        let mode = s.read(&mut self.modes[group])?;
        let wedge = if s.read(&mut self.flags[size])? != 0 {
            Some(mask(w, h, s.read(&mut self.indices[size])?))
        } else {
            None
        };
        Some(Blend { mode, wedge })
    }
}
pub(super) fn mask(w: usize, h: usize, index: usize) -> Vec<i32> {
    let shape = if h > w {
        0
    } else if h < w {
        1
    } else {
        2
    };
    let [dir, a, b] = BOOK[shape * 16 + index];
    let oblique = |i: usize, j: usize| {
        let at = (j as i32 - 16 + (i as i32 + 1) / 2).clamp(0, 63) as usize;
        if i % 2 == 0 { EVEN[at] } else { ODD[at] }
    };
    let mut data = Vec::with_capacity(w * h);
    let mut sum = 0;
    for y in 0..h {
        for x in 0..w {
            let (i, j) = (32 - b * h / 8 + y, 32 - a * w / 8 + x);
            let v = match dir {
                0 => VERTICAL[i],
                1 => VERTICAL[j],
                2 => oblique(j, i),
                3 => oblique(i, j),
                4 => 64 - oblique(i, 63 - j),
                _ => 64 - oblique(j, 63 - i),
            };
            if x == 0 || y == 0 {
                sum += v
            }
            data.push(v);
        }
    }
    let n = (w + h - 1) as i32;
    if (sum + n / 2) / n < 32 {
        for v in &mut data {
            *v = 64 - *v
        }
    }
    data
}
pub(super) struct Blend {
    mode: usize,
    wedge: Option<Vec<i32>>,
}
impl Blend {
    pub fn apply(
        &self,
        out: &mut [u16],
        stride: usize,
        height: usize,
        x: usize,
        y: usize,
        w: usize,
        h: usize,
        p: usize,
        depth: usize,
    ) {
        let center = 1i32 << (depth - 1);
        let start = y * stride + x;
        let top = |i: usize| {
            if y > 0 {
                out[start - stride + i.min(stride - x - 1)] as i32
            } else if x > 0 {
                out[start - 1] as i32
            } else {
                center - 1
            }
        };
        let left = |j: usize| {
            if x > 0 {
                out[start - 1 + j.min(height - y - 1) * stride] as i32
            } else if y > 0 {
                out[start - stride] as i32
            } else {
                center + 1
            }
        };
        let above: [i32; 32] = std::array::from_fn(top);
        let side: [i32; 32] = std::array::from_fn(left);
        let n = if y > 0 { w } else { 0 };
        let m = if x > 0 { h } else { 0 };
        let count = (n + m) as i32;
        let dc = if count == 0 {
            center
        } else {
            (above[..n].iter().chain(&side[..m]).sum::<i32>() + count / 2) / count
        };
        for j in 0..h.min(height - y) {
            for i in 0..w.min(stride - x) {
                let intra = match self.mode {
                    0 => dc,
                    1 => above[i],
                    2 => side[j],
                    _ => {
                        let a = SMOOTH[w - 4 + i];
                        let b = SMOOTH[h - 4 + j];
                        (a * side[j]
                            + (256 - a) * above[w - 1]
                            + b * above[i]
                            + (256 - b) * side[h - 1]
                            + 256)
                            >> 9
                    }
                };
                let weight = if let Some(mask) = &self.wedge {
                    if p == 0 {
                        mask[j * w + i]
                    } else {
                        let k = 4 * j * w + 2 * i;
                        (mask[k] + mask[k + 1] + mask[k + 2 * w] + mask[k + 2 * w + 1] + 2) >> 2
                    }
                } else if self.mode == 0 {
                    32
                } else {
                    SCALE[128 / w.max(h)
                        * match self.mode {
                            1 => j,
                            2 => i,
                            _ => i.min(j),
                        }]
                };
                let v = &mut out[start + j * stride + i];
                *v = ((intra * weight + *v as i32 * (64 - weight) + 32) >> 6) as u16;
            }
        }
    }
}
