//! AV1 7.12. Quantized DCT key frames with square and rectangular transforms.
use super::{
    Symbols,
    partition::{Context, Tree},
    tables,
};
const DC: [i32; 768] = [
    4, 8, 8, 9, 10, 11, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 23, 24, 25, 26, 26, 27,
    28, 29, 30, 31, 32, 32, 33, 34, 35, 36, 37, 38, 38, 39, 40, 41, 42, 43, 43, 44, 45, 46, 47, 48,
    48, 49, 50, 51, 52, 53, 53, 54, 55, 56, 57, 57, 58, 59, 60, 61, 62, 62, 63, 64, 65, 66, 66, 67,
    68, 69, 70, 70, 71, 72, 73, 74, 74, 75, 76, 77, 78, 78, 79, 80, 81, 81, 82, 83, 84, 85, 85, 87,
    88, 90, 92, 93, 95, 96, 98, 99, 101, 102, 104, 105, 107, 108, 110, 111, 113, 114, 116, 117,
    118, 120, 121, 123, 125, 127, 129, 131, 134, 136, 138, 140, 142, 144, 146, 148, 150, 152, 154,
    156, 158, 161, 164, 166, 169, 172, 174, 177, 180, 182, 185, 187, 190, 192, 195, 199, 202, 205,
    208, 211, 214, 217, 220, 223, 226, 230, 233, 237, 240, 243, 247, 250, 253, 257, 261, 265, 269,
    272, 276, 280, 284, 288, 292, 296, 300, 304, 309, 313, 317, 322, 326, 330, 335, 340, 344, 349,
    354, 359, 364, 369, 374, 379, 384, 389, 395, 400, 406, 411, 417, 423, 429, 435, 441, 447, 454,
    461, 467, 475, 482, 489, 497, 505, 513, 522, 530, 539, 549, 559, 569, 579, 590, 602, 614, 626,
    640, 654, 668, 684, 700, 717, 736, 755, 775, 796, 819, 843, 869, 896, 925, 955, 988, 1022,
    1058, 1098, 1139, 1184, 1232, 1282, 1336, 4, 9, 10, 13, 15, 17, 20, 22, 25, 28, 31, 34, 37, 40,
    43, 47, 50, 53, 57, 60, 64, 68, 71, 75, 78, 82, 86, 90, 93, 97, 101, 105, 109, 113, 116, 120,
    124, 128, 132, 136, 140, 143, 147, 151, 155, 159, 163, 166, 170, 174, 178, 182, 185, 189, 193,
    197, 200, 204, 208, 212, 215, 219, 223, 226, 230, 233, 237, 241, 244, 248, 251, 255, 259, 262,
    266, 269, 273, 276, 280, 283, 287, 290, 293, 297, 300, 304, 307, 310, 314, 317, 321, 324, 327,
    331, 334, 337, 343, 350, 356, 362, 369, 375, 381, 387, 394, 400, 406, 412, 418, 424, 430, 436,
    442, 448, 454, 460, 466, 472, 478, 484, 490, 499, 507, 516, 525, 533, 542, 550, 559, 567, 576,
    584, 592, 601, 609, 617, 625, 634, 644, 655, 666, 676, 687, 698, 708, 718, 729, 739, 749, 759,
    770, 782, 795, 807, 819, 831, 844, 856, 868, 880, 891, 906, 920, 933, 947, 961, 975, 988, 1001,
    1015, 1030, 1045, 1061, 1076, 1090, 1105, 1120, 1137, 1153, 1170, 1186, 1202, 1218, 1236, 1253,
    1271, 1288, 1306, 1323, 1342, 1361, 1379, 1398, 1416, 1436, 1456, 1476, 1496, 1516, 1537, 1559,
    1580, 1601, 1624, 1647, 1670, 1692, 1717, 1741, 1766, 1791, 1817, 1844, 1871, 1900, 1929, 1958,
    1990, 2021, 2054, 2088, 2123, 2159, 2197, 2236, 2276, 2319, 2363, 2410, 2458, 2508, 2561, 2616,
    2675, 2737, 2802, 2871, 2944, 3020, 3102, 3188, 3280, 3375, 3478, 3586, 3702, 3823, 3953, 4089,
    4236, 4394, 4559, 4737, 4929, 5130, 5347, 4, 12, 18, 25, 33, 41, 50, 60, 70, 80, 91, 103, 115,
    127, 140, 153, 166, 180, 194, 208, 222, 237, 251, 266, 281, 296, 312, 327, 343, 358, 374, 390,
    405, 421, 437, 453, 469, 484, 500, 516, 532, 548, 564, 580, 596, 611, 627, 643, 659, 674, 690,
    706, 721, 737, 752, 768, 783, 798, 814, 829, 844, 859, 874, 889, 904, 919, 934, 949, 964, 978,
    993, 1008, 1022, 1037, 1051, 1065, 1080, 1094, 1108, 1122, 1136, 1151, 1165, 1179, 1192, 1206,
    1220, 1234, 1248, 1261, 1275, 1288, 1302, 1315, 1329, 1342, 1368, 1393, 1419, 1444, 1469, 1494,
    1519, 1544, 1569, 1594, 1618, 1643, 1668, 1692, 1717, 1741, 1765, 1789, 1814, 1838, 1862, 1885,
    1909, 1933, 1957, 1992, 2027, 2061, 2096, 2130, 2165, 2199, 2233, 2267, 2300, 2334, 2367, 2400,
    2434, 2467, 2499, 2532, 2575, 2618, 2661, 2704, 2746, 2788, 2830, 2872, 2913, 2954, 2995, 3036,
    3076, 3127, 3177, 3226, 3275, 3324, 3373, 3421, 3469, 3517, 3565, 3621, 3677, 3733, 3788, 3843,
    3897, 3951, 4005, 4058, 4119, 4181, 4241, 4301, 4361, 4420, 4479, 4546, 4612, 4677, 4742, 4807,
    4871, 4942, 5013, 5083, 5153, 5222, 5291, 5367, 5442, 5517, 5591, 5665, 5745, 5825, 5905, 5984,
    6063, 6149, 6234, 6319, 6404, 6495, 6587, 6678, 6769, 6867, 6966, 7064, 7163, 7269, 7376, 7483,
    7599, 7715, 7832, 7958, 8085, 8214, 8352, 8492, 8635, 8788, 8945, 9104, 9275, 9450, 9639, 9832,
    10031, 10245, 10465, 10702, 10946, 11210, 11482, 11776, 12081, 12409, 12750, 13118, 13501,
    13913, 14343, 14807, 15290, 15812, 16356, 16943, 17575, 18237, 18949, 19718, 20521, 21387,
];
const SKIP: [[[usize; 3]; 8]; 4] = [
    [
        [6308, 32768, 0],
        [1366, 32768, 0],
        [15628, 32768, 0],
        [30462, 32768, 0],
        [17920, 32768, 0],
        [3778, 32768, 0],
        [15336, 32768, 0],
        [28981, 32768, 0],
    ],
    [
        [26584, 32768, 0],
        [5583, 32768, 0],
        [21313, 32768, 0],
        [29390, 32768, 0],
        [26726, 32768, 0],
        [4215, 32768, 0],
        [15756, 32768, 0],
        [28341, 32768, 0],
    ],
    [
        [28573, 32768, 0],
        [5124, 32768, 0],
        [18719, 32768, 0],
        [28468, 32768, 0],
        [30669, 32768, 0],
        [3648, 32768, 0],
        [15690, 32768, 0],
        [26815, 32768, 0],
    ],
    [
        [31539, 32768, 0],
        [4656, 32768, 0],
        [16074, 32768, 0],
        [24704, 32768, 0],
        [31671, 32768, 0],
        [3440, 32768, 0],
        [13117, 32768, 0],
        [22702, 32768, 0],
    ],
];
const SHORT: [[[usize; 10]; 1]; 4] = [
    [[2520, 3240, 5952, 8870, 12577, 17558, 19954, 24168, 32768, 0]],
    [[
        6402, 8148, 12623, 15072, 18728, 22847, 26447, 29377, 32768, 0,
    ]],
    [[
        11514, 13794, 17480, 20754, 24361, 27378, 29492, 31277, 32768, 0,
    ]],
    [[
        23110, 24597, 27140, 28894, 30167, 30927, 31392, 32094, 32768, 0,
    ]],
];
const END: [[[usize; 12]; 2]; 4] = [
    [
        [
            393, 421, 751, 1623, 3160, 6352, 13345, 18047, 22571, 25830, 32768, 0,
        ],
        [
            1865, 1988, 2930, 4242, 10533, 16538, 21354, 27255, 28546, 31784, 32768, 0,
        ],
    ],
    [
        [
            696, 948, 3145, 5702, 9706, 13217, 17851, 21856, 25692, 28034, 32768, 0,
        ],
        [
            2672, 3591, 9330, 17084, 22725, 24284, 26527, 28027, 28377, 30876, 32768, 0,
        ],
    ],
    [
        [
            2784, 3831, 7041, 10521, 14847, 18844, 23155, 26682, 29229, 31045, 32768, 0,
        ],
        [
            9577, 12466, 17739, 20750, 22061, 23215, 24601, 25483, 25843, 32056, 32768, 0,
        ],
    ],
    [
        [
            6698, 8334, 11961, 15762, 20186, 23862, 27434, 29326, 31082, 32050, 32768, 0,
        ],
        [
            20569, 22426, 25569, 26859, 28053, 28913, 29486, 29724, 29807, 32570, 32768, 0,
        ],
    ],
];
const SPLIT: [[[[usize; 3]; 6]; 2]; 4] = [
    [
        [
            [5391, 32768, 0],
            [18039, 32768, 0],
            [23566, 32768, 0],
            [22431, 32768, 0],
            [25822, 32768, 0],
            [32197, 32768, 0],
        ],
        [
            [1818, 32768, 0],
            [7282, 32768, 0],
            [25273, 32768, 0],
            [10923, 32768, 0],
            [31554, 32768, 0],
            [32624, 32768, 0],
        ],
    ],
    [
        [
            [10311, 32768, 0],
            [18047, 32768, 0],
            [24806, 32768, 0],
            [23288, 32768, 0],
            [27914, 32768, 0],
            [32296, 32768, 0],
        ],
        [
            [1045, 32768, 0],
            [11703, 32768, 0],
            [20590, 32768, 0],
            [18554, 32768, 0],
            [25970, 32768, 0],
            [31938, 32768, 0],
        ],
    ],
    [
        [
            [10692, 32768, 0],
            [19090, 32768, 0],
            [24357, 32768, 0],
            [24442, 32768, 0],
            [28312, 32768, 0],
            [32169, 32768, 0],
        ],
        [
            [3832, 32768, 0],
            [11663, 32768, 0],
            [18889, 32768, 0],
            [19782, 32768, 0],
            [23313, 32768, 0],
            [31330, 32768, 0],
        ],
    ],
    [
        [
            [8430, 32768, 0],
            [17318, 32768, 0],
            [24154, 32768, 0],
            [23674, 32768, 0],
            [28789, 32768, 0],
            [32139, 32768, 0],
        ],
        [
            [2056, 32768, 0],
            [11746, 32768, 0],
            [16852, 32768, 0],
            [18635, 32768, 0],
            [24715, 32768, 0],
            [31484, 32768, 0],
        ],
    ],
];
const RECT: [[[usize; 11]; 2]; 4] = [
    [
        [
            641, 983, 3707, 5430, 10234, 14958, 18788, 23412, 26061, 32768, 0,
        ],
        [
            5095, 6446, 9996, 13354, 16017, 17986, 20919, 26129, 29140, 32768, 0,
        ],
    ],
    [
        [
            1230, 2278, 5035, 7776, 11871, 15346, 19590, 24584, 28749, 32768, 0,
        ],
        [
            7265, 9979, 15819, 19250, 21780, 23846, 26478, 28396, 31811, 32768, 0,
        ],
    ],
    [
        [
            2624, 3936, 6480, 9686, 13979, 17726, 23267, 28410, 31078, 32768, 0,
        ],
        [
            12015, 14769, 19588, 22052, 24222, 25812, 27300, 29219, 32114, 32768, 0,
        ],
    ],
    [
        [
            5927, 7809, 10923, 14597, 19439, 24135, 28456, 31142, 32060, 32768, 0,
        ],
        [
            21093, 23043, 25742, 27658, 29097, 29716, 30073, 30820, 31956, 32768, 0,
        ],
    ],
];
struct Coeff {
    rect: [[usize; 11]; 2],
    split: [[[usize; 3]; 6]; 2],
    skip: [[usize; 3]; 8],
    short: [[usize; 10]; 2],
    kind: [[usize; 6]; 4],
    end: [[usize; 12]; 2],
    last: [[usize; 4]; 24],
    base: Vec<[usize; 5]>,
    extra: [[usize; 3]; 54],
    ac: i32,
    range: [[usize; 5]; 126],
    sign: [[usize; 3]; 6],
    step: i32,
    depth: usize,
}
impl Coeff {
    fn new(q: usize, depth: usize) -> Self {
        let i = usize::from(q > 20) + usize::from(q > 60) + usize::from(q > 120);
        Self {
            skip: SKIP[i],
            rect: RECT[i],
            split: SPLIT[i],
            short: [
                [
                    [310, 584, 1887, 3589, 6168, 8611, 11352, 15652, 32768, 0],
                    [1448, 2109, 4151, 6263, 9329, 13260, 17944, 23300, 32768, 0],
                    [3089, 3920, 6038, 9460, 14266, 19881, 25766, 29176, 32768, 0],
                    [
                        5348, 7113, 11820, 15924, 22106, 26777, 30334, 31757, 32768, 0,
                    ],
                ][i],
                SHORT[i][0],
            ],
            kind: [
                [1127, 12814, 22772, 27483, 32768, 0],
                [145, 6761, 11980, 26667, 32768, 0],
                [362, 5887, 11678, 16725, 32768, 0],
                [37, 3332, 14511, 21448, 32768, 0],
            ],
            end: END[i],
            last: super::ac_tables::LAST[i],
            base: super::ac_tables::BASE[i].to_vec(),
            extra: super::ac_tables::EXTRA[i],
            ac: super::ac_tables::AC[256 * ((depth - 8) / 2) + q],
            range: super::ac_tables::RANGE[i],
            sign: [125, 102, 147, 119, 101, 135].map(|v| [v * 128, 32768, 0]),
            step: DC[256 * ((depth - 8) / 2) + q],
            depth,
        }
    }
    fn read(
        &mut self,
        s: &mut Symbols,
        p: usize,
        ctx: i32,
        small: usize,
        nonzero: usize,
        split: Option<usize>,
        w: usize,
        h: usize,
        filt: Option<usize>,
        color: usize,
    ) -> Option<(Block, i32, i32)> {
        let rect = w != h;
        if s.read(if let Some(index) = split {
            &mut self.split[2 - small][index]
        } else {
            &mut self.skip[4 * small + p * (1 + nonzero)]
        })? != 0
        {
            return Some((Block::Constant(0), 0, 0));
        }
        let kind = if small == 2 {
            match s.read(&mut self.kind[filt.map_or(0, |v| [0, 1, 2, 3, 0][v])])? {
                1 => 0,
                2 => 3,
                3 => 1,
                4 => 2,
                _ => return None,
            }
        } else if p == 1 && small == 1 && color <= 2 {
            color
        } else {
            0
        };
        let tag = s.read(if rect && small + p == 1 {
            &mut self.rect[p][..]
        } else if small + p == 2 {
            &mut self.short[p][..]
        } else {
            &mut self.end[p][..]
        })?;
        let context = (2 - small - p) * 2 + p;
        let bit = |s: &mut Symbols| s.read(&mut [16384, 32768, 0]);
        let n = if tag < 2 {
            tag + 1
        } else {
            let mut v = 2 + s.read(&mut self.extra[context * 9 + tag - 2])?;
            for _ in 2..tag {
                v = 2 * v + bit(s)?
            }
            v + 1
        };
        let (cw, ch) = (w.min(32), h.min(32));
        if n > cw * ch {
            return None;
        }
        let mut scan = Vec::with_capacity(n);
        for d in 0..cw + ch - 1 {
            let low = d.saturating_sub(ch - 1);
            let high = d.min(cw - 1);
            for i in low..=high {
                let x = if cw < ch || cw == ch && d % 2 == 1 {
                    high + low - i
                } else {
                    i
                };
                scan.push((d - x) * w + x);
                if scan.len() == n {
                    break;
                }
            }
            if scan.len() == n {
                break;
            }
        }
        let mut data = vec![0i32; w * h];
        for c in (0..n).rev() {
            let pos = scan[c];
            let (x, y) = (pos % w, pos / w);
            let at = |a: usize, b: usize| {
                if x + a < cw && y + b < ch {
                    data[pos + b * w + a] as usize
                } else {
                    0
                }
            };
            let near = [at(1, 0), at(0, 1), at(1, 1)];
            let mut value = if c + 1 == n {
                let cat = if c == 0 {
                    0
                } else if c <= cw * ch / 8 {
                    1
                } else if c <= cw * ch / 4 {
                    2
                } else {
                    3
                };
                1 + s.read(&mut self.last[4 * context + cat])?
            } else {
                let sum = near
                    .into_iter()
                    .chain([at(2, 0), at(0, 2)])
                    .map(|v| v.min(3))
                    .sum::<usize>();
                let offset = if w < h && y < 2 {
                    11
                } else if w > h && x < 2 {
                    16
                } else if x + y == 1 {
                    1
                } else if x + y <= 3 {
                    6
                } else {
                    21
                };
                let index = if pos == 0 {
                    0
                } else {
                    offset + sum.div_ceil(2).min(4)
                };
                s.read(&mut self.base[context * 42 + index])?
            };
            if value == 3 {
                let offset = if pos == 0 {
                    0
                } else if x < 2 && y < 2 {
                    7
                } else {
                    14
                };
                let index = offset + near.iter().sum::<usize>().div_ceil(2).min(6);
                for _ in 0..4 {
                    let more = s.read(&mut self.range[21 * (context.min(2 + p)) + index])?;
                    value += more;
                    if more != 3 {
                        break;
                    }
                }
            }
            data[pos] = value as i32;
        }
        let mut total = 0;
        let mut dc_sign = 0;
        let limit = 1 << (self.depth + 7);
        for pos in scan {
            let mut value = data[pos];
            if value == 0 {
                continue;
            }
            let negative = if pos == 0 {
                let k = match ctx {
                    0 => 0,
                    1.. => 2,
                    _ => 1,
                };
                s.read(&mut self.sign[p * 3 + k])?
            } else {
                bit(s)?
            };
            let sign = 1 - 2 * negative as i32;
            if pos == 0 {
                dc_sign = sign
            }
            if value == 15 {
                let mut len = 0;
                while bit(s)? == 0 {
                    len += 1;
                    if len > 19 {
                        return None;
                    }
                }
                let mut v = 1;
                for _ in 0..len {
                    v = v * 2 + bit(s)? as i32
                }
                value = 14 + v;
            }
            total = (total + value).min(63);
            let step = if pos == 0 { self.step } else { self.ac };
            let magnitude = ((value as i64 * step as i64) & 0xffffff) as i32;
            data[pos] = ((magnitude >> (2 - p - small)) * sign).clamp(-limit, limit - 1);
        }
        if n == 1 && kind == 0 {
            let v = if rect {
                (data[0] * 2896 + 2048) >> 12
            } else {
                data[0]
            };
            let norm = |v: i32| (v * 2896 + 2048) >> 12;
            let row = if rect {
                (norm(v) + 1) >> 1
            } else {
                (norm(v) + 2) >> 2
            };
            return Some((Block::Constant((norm(row) + 8) >> 4), total, dc_sign));
        }
        super::dct::transform(&mut data, w, h, self.depth, kind);
        Some((Block::Samples(data), total, dc_sign))
    }
}
enum Block {
    Constant(i32),
    Samples(Vec<i32>),
}
impl Block {
    fn at(&self, i: usize) -> i32 {
        match self {
            Self::Constant(v) => *v,
            Self::Samples(a) => a[i],
        }
    }
}
pub(super) fn tile(
    data: &[u8],
    update: bool,
    width: usize,
    height: usize,
    sb: usize,
    depth: usize,
    q: usize,
    select: bool,
    screen: bool,
    filter: bool,
    filters: super::filters::Filters,
) -> Option<Vec<u16>> {
    let mut s = Symbols::new(data, update)?;
    let mut tree = Tree::default();
    let mut above = vec![Context::default(); width / 4 + 32];
    let mut skip_cdf = [31671, 16515, 4576].map(|v| [v, 32768, 0]);
    let mut ymode = tables::YMODE[0];
    let mut uv = tables::UV[0];
    let mut signs = [1418, 2123, 13340, 18405, 26972, 28343, 32294, 32768, 0];
    let mut scales = tables::ALPHA;
    let mut angles = tables::ANGLE;
    let mut cfl = tables::CFL[0];
    let mut tx = [5782, 5782, 16803].map(|v| [v, if v == 5782 { 11475 } else { 22759 }, 32768, 0]);
    let mut palette = [
        tables::PAL_Y[6][0],
        tables::PAL_Y[4][0],
        tables::PAL_Y[5][0],
    ];
    let mut fmode = [8949, 12776, 17211, 29558, 32768, 0];
    let mut filter32 = [22343, 32768, 0];
    let mut tx32 = [
        [12986, 15180, 32768, 0],
        [12986, 15180, 32768, 0],
        [24302, 25602, 32768, 0],
    ];
    let mut uv_pal = [32461, 32768, 0];
    let mut coeff = Coeff::new(q, depth);
    let mut top = vec![[(0i32, 0i32); 3]; width.div_ceil(16) + 4];
    let mut tx_top = vec![0; width.div_ceil(32) + 2];
    let mut blocks = Vec::new();
    let mut coded = vec![false; width.div_ceil(32) * height.div_ceil(32)];
    let pixels = width * height;
    let mut out = vec![0; pixels * 3 / 2];
    for sy in (0..height).step_by(sb) {
        let mut side = vec![Context::default(); sb / 4];
        let mut left = [[(0i32, 0i32); 3]; 8];
        let mut tx_left = [0; 4];
        for sx in (0..width).step_by(sb) {
            tree.root(sx, sy, sb);
            while let Some(b) = tree.next(&mut s, &above, &side, width, height)? {
                if !matches!(b.w, 32 | 64) || !matches!(b.h, 32 | 64) {
                    return None;
                }
                let small = usize::from(b.w.max(b.h) == 32);
                let rect = b.w != b.h;
                let row = (b.y % sb) / 32;
                let col = b.x / 32;
                let ctx = above[b.x / 4].skip as usize + side[row * 8].skip as usize;
                let skip = s.read(&mut skip_cdf[ctx])? != 0;
                if s.read(&mut ymode)? != 0 {
                    return None;
                }
                let color = s.read(if small == 1 {
                    &mut cfl[..]
                } else {
                    &mut uv[..]
                })?;
                let mut alpha = [0; 3];
                match color {
                    0 => {}
                    1 | 2 if s.read(&mut angles[color - 1])? == 3 => {}
                    13 => {
                        let pair = s.read(&mut signs)? + 1;
                        let codes = [pair / 3, pair % 3];
                        for i in 0..2 {
                            if codes[i] != 0 {
                                let a = 1 + s
                                    .read(&mut scales[3 * (codes[i] - 1) + codes[1 - i]])?
                                    as i32;
                                alpha[i + 1] = if codes[i] == 1 { -a } else { a };
                            }
                        }
                    }
                    _ => return None,
                }
                if screen
                    && (s.read(&mut palette[if rect { 2 } else { small }])? != 0
                        || color == 0 && s.read(&mut uv_pal)? != 0)
                {
                    return None;
                }
                let filt = if filter && small == 1 && s.read(&mut filter32)? != 0 {
                    Some(s.read(&mut fmode)?)
                } else {
                    None
                };
                let tc = usize::from(tx_left[row] >= b.h) + usize::from(tx_top[col] >= b.w);
                let levels = if select {
                    s.read(if small == 1 {
                        &mut tx32[tc]
                    } else {
                        &mut tx[tc]
                    })?
                } else {
                    0
                };
                let luma = b.w.max(b.h) >> levels;
                if luma < 16 {
                    return None;
                }
                tx_left[row..row + b.h / 32].fill(b.h.min(luma));
                tx_top[col..col + b.w / 32].fill(b.w.min(luma));
                for plane in 0..3 {
                    let p = usize::from(plane != 0);
                    let stride = width >> p;
                    let shift = if p == 0 { levels } else { 1 };
                    let nw = if p == 0 { b.w.min(luma) } else { b.w >> shift };
                    let nh = if p == 0 { b.h.min(luma) } else { b.h >> shift };
                    let sx = nw << p;
                    let sy = nh << p;
                    for dy in (0..b.h.min(height - b.y)).step_by(sy) {
                        for dx in (0..b.w.min(width - b.x)).step_by(sx) {
                            let x = (b.x + dx) >> p;
                            let y = (b.y + dy) >> p;
                            if filters.active() {
                                blocks.push((plane, x, y, nw, nh));
                                if plane == 0 && !skip {
                                    for r in (y..(y + nh).min(height)).step_by(16) {
                                        for c in (x..(x + nw).min(width)).step_by(16) {
                                            coded[r / 32 * width.div_ceil(32) + c / 32] = true;
                                        }
                                    }
                                }
                            }
                            let a = (b.x + dx) / 16;
                            let l = ((b.y + dy) % sb) / 16;
                            let above = &mut top[a..a + sx / 16];
                            let side = &mut left[l..l + sy / 16];
                            let mag =
                                |v: &[[(i32, i32); 3]]| v.iter().map(|u| u[plane].0).max().unwrap();
                            let (lo, hi) = (mag(above).min(mag(side)), mag(above).max(mag(side)));
                            let split = if sx == b.w && sy == b.h {
                                None
                            } else {
                                Some(match (lo, hi) {
                                    (0, 0) => 0,
                                    (0, 1..=3) => 1,
                                    (0, _) => 2,
                                    (_, 1..=3) => 3,
                                    (1..=3, _) => 4,
                                    _ => 5,
                                })
                            };
                            let ctx = above
                                .iter()
                                .chain(side.iter())
                                .map(|v| v[plane].1)
                                .sum::<i32>();
                            let (residual, level, sign) = if skip {
                                (Block::Constant(0), 0, 0)
                            } else {
                                coeff.read(
                                    &mut s,
                                    p,
                                    ctx,
                                    small + if p == 0 { levels } else { 0 },
                                    (lo != 0) as usize + (hi != 0) as usize,
                                    split,
                                    nw,
                                    nh,
                                    filt,
                                    color,
                                )?
                            };
                            for v in above.iter_mut().chain(side.iter_mut()) {
                                v[plane] = (level, sign)
                            }
                            let base = [0, pixels, pixels + pixels / 4][plane] + y * stride + x;
                            if let (0, Some(mode)) = (plane, filt) {
                                filtered_dc(
                                    &mut out,
                                    x,
                                    y,
                                    width,
                                    nw.min(width - x),
                                    nh.min(height - y),
                                    depth,
                                    mode,
                                    residual,
                                    nw,
                                );
                                continue;
                            }
                            let mut sum = 0;
                            let mut count = 0;
                            if y != 0 {
                                for k in 0..nw {
                                    sum += out[base - stride + k.min(stride - x - 1)] as i32;
                                    count += 1
                                }
                            }
                            if x != 0 {
                                for k in 0..nh {
                                    sum += out[base - 1 + k.min((height >> p) - y - 1) * stride]
                                        as i32;
                                    count += 1
                                }
                            }
                            let pred = if count == 0 {
                                1 << (depth - 1)
                            } else {
                                (sum + count / 2) / count
                            };

                            let mut luma = [0i32; 256];
                            if alpha[plane] != 0 {
                                // Chroma-from-luma is signaled only for 32x32
                                // blocks here. Average 2x2 cells with Q3 precision.
                                for j in 0..nh {
                                    for k in 0..nw {
                                        let r = (y + j).min(height / 2 - 1);
                                        let c = (x + k).min(width / 2 - 1);
                                        let i = 2 * (r * width + c);
                                        luma[j * nw + k] = 2 * [i, i + 1, i + width, i + width + 1]
                                            .into_iter()
                                            .map(|i| out[i] as i32)
                                            .sum::<i32>();
                                    }
                                }
                                let mean = (luma.iter().sum::<i32>() + 128) >> 8;
                                for v in &mut luma {
                                    let diff = (*v - mean) * alpha[plane];
                                    *v = diff.signum() * ((diff.abs() + 32) >> 6);
                                }
                            }
                            for j in 0..nh.min((height >> p) - y) {
                                let start = base + j * stride;
                                for k in 0..nw.min(stride - x) {
                                    let mid = 1 << (depth - 1);
                                    let value = match (p, color) {
                                        (1, 1) if y != 0 => out[base - stride + k] as i32,
                                        (1, 1) if x != 0 => out[base - 1] as i32,
                                        (1, 1) => mid - 1,
                                        (1, 2) if x != 0 => out[start - 1] as i32,
                                        (1, 2) if y != 0 => out[base - stride] as i32,
                                        (1, 2) => mid + 1,
                                        (1, 13) => (pred + luma[j * nw + k]).clamp(0, 2 * mid - 1),
                                        _ => pred,
                                    };
                                    out[start + k] = (value + residual.at(j * nw + k))
                                        .clamp(0, (1 << depth) - 1)
                                        as u16
                                }
                            }
                        }
                    }
                }
                let context = Context {
                    skip,
                    width: b.w,
                    height: b.h,
                    ..Default::default()
                };
                above[b.x / 4..b.x / 4 + b.w / 4].fill(context.clone());
                side[row * 8..row * 8 + b.h / 4].fill(context);
            }
        }
    }
    s.finish()?;
    filters.apply(&mut out, width, height, depth, &blocks, &coded);
    Some(out)
}

// Predict the full transform before adding its residual. Each 4×2 step
// consumes neighboring predictions, not already reconstructed samples.
fn filtered_dc(
    out: &mut [u16],
    x: usize,
    y: usize,
    stride: usize,
    w: usize,
    h: usize,
    depth: usize,
    mode: usize,
    residual: Block,
    txw: usize,
) {
    let mut buf = [0u16; 33 * 33];
    let base = y * stride + x;
    let mid = 1u16 << (depth - 1);
    let t = if y != 0 { out[base - stride] } else { mid - 1 };
    let l = if x != 0 { out[base - 1] } else { mid + 1 };
    buf[0] = match (x, y) {
        (0, 0) => mid,
        (0, _) => t,
        (_, 0) => l,
        _ => out[base - stride - 1],
    };
    for i in 0..w {
        buf[i + 1] = if y != 0 {
            out[base - stride + i]
        } else if x != 0 {
            l
        } else {
            mid - 1
        };
    }
    for j in 0..h {
        buf[33 * (j + 1)] = if x != 0 {
            out[base + j * stride - 1]
        } else if y != 0 {
            t
        } else {
            mid + 1
        };
    }
    for j in (0..h).step_by(4) {
        for i in (0..w).step_by(4) {
            let pred = super::intra::filtered(&buf, i + 1, j + 1, 33, mode, mid as i32);
            for (k, v) in pred.into_iter().enumerate() {
                let r = j + k / 4;
                let c = i + k % 4;
                buf[(r + 1) * 33 + c + 1] = v as u16;
                out[base + r * stride + c] =
                    (v + residual.at(r * txw + c)).clamp(0, (1 << depth) - 1) as u16;
            }
        }
    }
}
