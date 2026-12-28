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
/// Frame quantizer indices. CDF initialization always uses the base index.
#[derive(Clone, Copy)]
pub(super) struct Indices {
    base: usize,
    lossless: bool,
    dc: [i32; 3],
    ac: [i32; 3],
    resolution: Option<usize>,
    lf: Option<(usize, bool)>,
}
impl Indices {
    pub fn read(bits: &mut super::Bits, separate: bool) -> Option<Self> {
        let base = bits.get(8)?;
        let mut lossless = base == 0;
        let mut read = |b: &mut super::Bits| -> Option<i32> {
            let raw = if b.flag()? { b.get(7)? as i32 } else { 0 };
            let delta = if raw >= 64 { raw - 128 } else { raw };
            lossless &= delta == 0;
            Some(delta)
        };
        let y = read(bits)?;
        let distinct = separate && bits.flag()?;
        let u = [read(bits)?, read(bits)?];
        let v = if distinct {
            [read(bits)?, read(bits)?]
        } else {
            u
        };
        if bits.flag()? || bits.flag()? {
            return None;
        } // matrices or segmentation
        // A zero base with nonzero deltas still uses lossy transforms.
        Some(Self {
            base,
            dc: [y, u[0], v[0]],
            ac: [0, u[1], v[1]],
            resolution: None,
            lf: None,
            lossless,
        })
    }
    pub fn lossy(self) -> bool {
        !self.lossless
    }
    pub fn delta_params(&mut self, b: &mut super::Bits) -> Option<()> {
        if self.base != 0 && b.flag()? {
            self.resolution = Some(b.get(2)?);
            if b.flag()? {
                self.lf = Some((b.get(2)?, b.flag()?));
            }
        }
        Some(())
    }
    fn index(self, depth: usize, delta: i32) -> usize {
        256 * ((depth - 8) / 2) + (self.base as i32 + delta).clamp(0, 255) as usize
    }
}
#[derive(Clone)]
pub(super) struct Coeff {
    pub last_kind: usize,
    current: Indices,
    delta: [usize; 5],
    lf_cdf: [[usize; 5]; 5],
    lf: [i8; 4],
    set1: [[usize; 17]; 2],
    set2: [usize; 13],
    set3: [[usize; 3]; 4],
    axis: [Vec<usize>; 10],
    skip: [[[usize; 3]; 13]; 4],
    skip4: [[usize; 3]; 13],
    eob16: [[usize; 6]; 2],
    eob32: [[usize; 7]; 2],
    kind4: [[usize; 8]; 13],
    reduced4: [[usize; 6]; 13],
    eob64: [[usize; 8]; 2],
    eob128: [[usize; 9]; 2],
    eob256: [[usize; 10]; 2],
    eob512: [[usize; 11]; 2],
    eob1024: [[usize; 12]; 2],
    kind: [[usize; 6]; 13],
    kind8: [[usize; 8]; 13],
    reduced8: [[usize; 6]; 13],
    reduced: bool,

    last: Vec<[usize; 4]>,
    base: Vec<[usize; 5]>,
    extra: Vec<[usize; 3]>,
    ac: [i32; 3],
    range: Vec<[usize; 5]>,
    sign: [[usize; 3]; 6],
    step: [i32; 3],
    depth: usize,
}
impl Coeff {
    pub fn new(q: Indices, depth: usize, reduced: bool) -> Self {
        let i = usize::from(q.base > 20) + usize::from(q.base > 60) + usize::from(q.base > 120);
        Self {
            last_kind: 0,
            current: q,
            delta: [28160, 32120, 32677, 32768, 0],
            lf_cdf: [[28160, 32120, 32677, 32768, 0]; 5],
            lf: [0; 4],
            set1: [
                [
                    4458, 5560, 7695, 9709, 13330, 14789, 17537, 20266, 21504, 22848, 23934, 25474,
                    27727, 28915, 30631, 32768, 0,
                ],
                [
                    1645, 2573, 4778, 5711, 7807, 8622, 10522, 15357, 17674, 20408, 22517, 25010,
                    27116, 28856, 30749, 32768, 0,
                ],
            ],
            set2: [
                770, 2421, 5225, 12907, 15819, 18927, 21561, 24089, 26595, 28526, 30529, 32768, 0,
            ],
            set3: [
                [16384, 32768, 0],
                [4167, 32768, 0],
                [1998, 32768, 0],
                [748, 32768, 0],
            ],
            axis: [
                [
                    [370, 671, 1883, 4471, 32768, 0],
                    [513, 765, 1859, 6339, 32768, 0],
                    [716, 1105, 2646, 10056, 32768, 0],
                    [1222, 2074, 4783, 15410, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [1904, 3354, 7763, 14647, 32768, 0],
                    [2497, 4096, 8866, 16993, 32768, 0],
                    [3192, 5032, 10297, 19755, 32768, 0],
                    [7297, 10767, 19273, 28194, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [210, 405, 1315, 3326, 7537, 32768, 0],
                    [313, 441, 1099, 2917, 8562, 32768, 0],
                    [574, 821, 1836, 5089, 13128, 32768, 0],
                    [1156, 1702, 3675, 9274, 20539, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [1786, 3179, 6902, 11357, 19054, 32768, 0],
                    [2578, 4124, 8181, 13670, 24234, 32768, 0],
                    [3542, 5502, 10415, 16760, 25644, 32768, 0],
                    [7699, 10897, 20891, 26926, 31628, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [335, 730, 1459, 5494, 8755, 12997, 32768, 0],
                    [401, 605, 1029, 2563, 5845, 12626, 32768, 0],
                    [497, 810, 1315, 3000, 7004, 15641, 32768, 0],
                    [1289, 2320, 3971, 7926, 14153, 24291, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [1563, 2700, 4876, 10911, 14706, 22480, 32768, 0],
                    [1923, 3127, 5867, 9703, 14277, 27100, 32768, 0],
                    [4034, 6290, 10235, 14982, 21214, 28491, 32768, 0],
                    [8726, 12378, 19409, 26450, 30038, 32462, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [371, 699, 1254, 4830, 9479, 12562, 17497, 32768, 0],
                    [217, 352, 618, 2303, 5261, 9969, 17472, 32768, 0],
                    [354, 558, 944, 2760, 7287, 14037, 21779, 32768, 0],
                    [886, 1731, 3271, 8469, 15569, 22126, 28383, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [2054, 3472, 5869, 14232, 18242, 20590, 26752, 32768, 0],
                    [2310, 4160, 7471, 14997, 17931, 20768, 30240, 32768, 0],
                    [6275, 9889, 14769, 23164, 27988, 30493, 32272, 32768, 0],
                    [9165, 13282, 21150, 30286, 31894, 32571, 32712, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [998, 1850, 2998, 5604, 17341, 19888, 22899, 25583, 32768, 0],
                    [399, 1019, 1749, 3038, 10444, 15546, 22739, 27294, 32768, 0],
                    [1084, 2358, 3488, 5122, 11483, 18103, 26023, 29799, 32768, 0],
                    [2453, 4474, 6307, 8777, 16474, 22975, 29000, 31547, 32768, 0],
                ][i]
                    .to_vec(),
                [
                    [
                        2203, 4130, 7435, 10739, 20652, 23681, 25609, 27261, 32768, 0,
                    ],
                    [
                        1674, 3252, 5734, 10159, 22397, 23802, 24821, 30940, 32768, 0,
                    ],
                    [
                        6571, 9610, 15516, 21826, 29092, 30829, 31842, 32708, 32768, 0,
                    ],
                    [
                        9998, 17661, 25178, 28097, 31308, 32038, 32403, 32695, 32768, 0,
                    ],
                ][i]
                    .to_vec(),
            ],
            skip4: super::tx4::SKIP[i],
            eob16: super::tx4::EOB16[i],
            eob32: super::tx4::EOB32[i],
            kind4: [
                [1535, 8035, 9461, 12751, 23467, 27825, 32768, 0],
                [564, 3335, 9709, 10870, 18143, 28094, 32768, 0],
                [672, 3247, 3676, 11982, 19415, 23127, 32768, 0],
                [5279, 13885, 15487, 18044, 23527, 30252, 32768, 0],
                [4423, 6074, 7985, 10416, 25693, 29298, 32768, 0],
                [1486, 4241, 9460, 10662, 16456, 27694, 32768, 0],
                [439, 2838, 3522, 6737, 18058, 23754, 32768, 0],
                [1190, 4233, 4855, 11670, 20281, 24377, 32768, 0],
                [1045, 4312, 8647, 10159, 18644, 29335, 32768, 0],
                [202, 3734, 4747, 7298, 17127, 24016, 32768, 0],
                [447, 4312, 6819, 8884, 16010, 23858, 32768, 0],
                [277, 4369, 5255, 8905, 16465, 22271, 32768, 0],
                [3409, 5436, 10599, 15599, 19687, 24040, 32768, 0],
            ],
            reduced4: [
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
            ],
            skip: super::ac_tables::SKIP[i],
            eob64: super::ac_tables::EOB64[i],
            eob128: super::ac_tables::EOB128[i],
            eob256: super::ac_tables::EOB256[i],
            eob512: super::ac_tables::EOB512[i],
            eob1024: super::ac_tables::EOB1024[i],
            reduced,
            kind8: [
                [1870, 13742, 14530, 16498, 23770, 27698, 32768, 0],
                [326, 8796, 14632, 15079, 19272, 27486, 32768, 0],
                [484, 7576, 7712, 14443, 19159, 22591, 32768, 0],
                [1126, 15340, 15895, 17023, 20896, 30279, 32768, 0],
                [655, 4854, 5249, 5913, 22099, 27138, 32768, 0],
                [1299, 6458, 8885, 9290, 14851, 25497, 32768, 0],
                [311, 5295, 5552, 6885, 16107, 22672, 32768, 0],
                [883, 8059, 8270, 11258, 17289, 21549, 32768, 0],
                [741, 7580, 9318, 10345, 16688, 29046, 32768, 0],
                [110, 7406, 7915, 9195, 16041, 23329, 32768, 0],
                [363, 7974, 9357, 10673, 15629, 24474, 32768, 0],
                [153, 7647, 8112, 9936, 15307, 19996, 32768, 0],
                [3511, 6332, 11165, 15335, 19323, 23594, 32768, 0],
            ],
            reduced8: [
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
                [6554, 13107, 19661, 26214, 32768, 0],
            ],
            kind: [
                [1127, 12814, 22772, 27483, 32768, 0],
                [145, 6761, 11980, 26667, 32768, 0],
                [362, 5887, 11678, 16725, 32768, 0],
                [385, 15213, 18587, 30693, 32768, 0],
                [25, 2914, 23134, 27903, 32768, 0],
                [60, 4470, 11749, 23991, 32768, 0],
                [37, 3332, 14511, 21448, 32768, 0],
                [157, 6320, 13036, 17439, 32768, 0],
                [119, 6719, 12906, 29396, 32768, 0],
                [47, 5537, 12576, 21499, 32768, 0],
                [269, 6076, 11258, 23115, 32768, 0],
                [83, 5615, 12001, 17228, 32768, 0],
                [1968, 5556, 12023, 18547, 32768, 0],
            ],
            last: super::ac_tables::LAST[i]
                .iter()
                .chain(super::tx4::LAST[i].iter())
                .copied()
                .collect(),
            base: super::ac_tables::BASE[i]
                .iter()
                .chain(super::tx4::BASE[i].iter())
                .copied()
                .collect(),
            extra: super::ac_tables::EXTRA[i]
                .iter()
                .chain(super::tx4::EXTRA[i].iter())
                .copied()
                .collect(),
            ac: q.ac.map(|i| super::ac_tables::AC[q.index(depth, i)]),
            range: super::ac_tables::RANGE[i]
                .iter()
                .chain(super::tx4::RANGE[i].iter())
                .copied()
                .collect(),
            sign: [125, 102, 147, 119, 101, 135].map(|v| [v * 128, 32768, 0]),
            step: q.dc.map(|i| DC[q.index(depth, i)]),
            depth,
        }
    }
    pub fn configure(&mut self, q: Indices, reduced: bool) {
        self.lf = [0; 4];
        self.set_quant(q, reduced);
    }
    fn set_quant(&mut self, q: Indices, reduced: bool) {
        self.current = q;
        self.step = q.dc.map(|d| DC[q.index(self.depth, d)]);
        self.ac = q.ac.map(|d| super::ac_tables::AC[q.index(self.depth, d)]);
        self.reduced = reduced;
    }
    /// Only the first block in each superblock can change the running index.
    pub fn update_index(
        &mut self,
        s: &mut Symbols,
        b: super::partition::Block,
        sb: usize,
        skip: bool,
        frame: &mut super::quant_inter::Frame,
    ) -> Option<()> {
        let Some(res) = self.current.resolution else {
            return Some(());
        };
        if b.x % sb != 0 || b.y % sb != 0 {
            return Some(());
        }
        if skip && b.w == sb && b.h == sb {
            frame.store_levels(b, sb, self.lf);
            return Some(());
        }
        let d = Self::read_delta(s, &mut self.delta, res)?;
        if d != 0 {
            self.current.base = (self.current.base as i32 + d).clamp(1, 255) as usize;
            self.set_quant(self.current, self.reduced);
        }
        if let Some((shift, multi)) = self.current.lf {
            for i in 0..if multi { 4 } else { 1 } {
                let change =
                    Self::read_delta(s, &mut self.lf_cdf[if multi { i } else { 4 }], shift)?;
                self.lf[i] = (self.lf[i] as i32 + change).clamp(-63, 63) as i8;
            }
            if !multi {
                self.lf = [self.lf[0]; 4];
            }
            frame.store_levels(b, sb, self.lf);
        }
        Some(())
    }
    fn read_delta(s: &mut Symbols, cdf: &mut [usize; 5], res: usize) -> Option<i32> {
        let mut n = s.read(cdf)?;
        let literal = |s: &mut Symbols, count: usize| -> Option<usize> {
            let mut v = 0;
            for _ in 0..count {
                v = v * 2 + s.read(&mut [16384, 32768, 0])?;
            }
            Some(v)
        };
        if n == 3 {
            let len = literal(s, 3)? + 1;
            n = literal(s, len)? + (1 << len) + 1;
        }
        if n == 0 {
            return Some(0);
        }
        Some((n << res) as i32 * (1 - 2 * literal(s, 1)? as i32))
    }
    pub fn reset(&mut self) {
        for cdf in &mut self.lf_cdf {
            cdf[4] = 0;
        }
        self.delta[4] = 0;
        fn clear<const N: usize>(a: &mut [[usize; N]]) {
            for c in a {
                c[N - 1] = 0
            }
        }
        clear(&mut self.kind);
        clear(&mut self.kind4);
        clear(&mut self.kind8);
        clear(&mut self.reduced4);
        clear(&mut self.reduced8);
        clear(&mut self.set1);
        self.set2[12] = 0;
        clear(&mut self.set3);
        for row in &mut self.axis {
            *row.last_mut().unwrap() = 0;
        }
        for v in &mut self.skip {
            clear(v)
        }
        clear(&mut self.skip4);
        clear(&mut self.eob16);
        clear(&mut self.eob32);
        clear(&mut self.eob64);
        clear(&mut self.eob128);
        clear(&mut self.eob256);
        clear(&mut self.eob512);
        clear(&mut self.eob1024);
        clear(&mut self.last);
        clear(&mut self.base);
        clear(&mut self.extra);
        clear(&mut self.range);
        clear(&mut self.sign);
    }
    pub fn read(
        &mut self,
        s: &mut Symbols,
        plane: usize,
        ctx: i32,
        nonzero: usize,
        split: Option<usize>,
        w: usize,
        h: usize,
        luma_mode: usize,
        color: usize,
        inter: Option<usize>,
    ) -> Option<(Block, i32, i32)> {
        let p = usize::from(plane != 0);
        self.last_kind = 0;
        let rect = w.max(h) == 2 * w.min(h);
        let tiny = w.max(h) == 4;
        let size =
            (w.max(h).ilog2().saturating_sub(3) as usize) - usize::from(w.max(h) == 4 * w.min(h));
        let skip = if p == 0 {
            split.map_or(0, |v| v + 1)
        } else {
            7 + nonzero + 3 * usize::from(split.is_some())
        };
        if s.read(if tiny {
            &mut self.skip4[skip]
        } else {
            &mut self.skip[size][skip]
        })? != 0
        {
            return Some((Block::Constant(0), 0, 0));
        }
        let kind = if let Some(inherited) = inter {
            let idx = w.min(h).ilog2() as usize - 2;
            if w.max(h) > 32 {
                0
            } else if p != 0 {
                if (self.reduced || w.max(h) == 32) && inherited != 4
                    || w.min(h) == 16 && (7..=10).contains(&inherited)
                {
                    0
                } else {
                    inherited
                }
            } else if self.reduced || w.max(h) == 32 {
                [4, 0][s.read(&mut self.set3[idx])?]
            } else if w.min(h) == 16 {
                [4, 5, 6, 0, 1, 2, 11, 12, 3, 13, 14, 15][s.read(&mut self.set2)?]
            } else {
                [4, 5, 6, 7, 8, 9, 10, 0, 1, 2, 11, 12, 3, 13, 14, 15]
                    [s.read(&mut self.set1[idx])?]
            }
        } else if p == 0 && w.max(h) <= 16 && w.min(h) <= 8 && !self.reduced {
            match s.read(if w.min(h) == 4 {
                &mut self.kind4[luma_mode]
            } else {
                &mut self.kind8[luma_mode]
            })? {
                0 => 4,
                1 => 0,
                2 => 5,
                3 => 6,
                4 => 3,
                5 => 1,
                6 => 2,
                _ => return None,
            }
        } else if p == 0 && w.max(h) <= 16 {
            match s.read(if w.min(h) == 4 {
                &mut self.reduced4[luma_mode]
            } else if w.min(h) == 8 {
                &mut self.reduced8[luma_mode]
            } else {
                &mut self.kind[luma_mode]
            })? {
                0 => 4,
                1 => 0,
                2 => 3,
                3 => 1,
                4 => 2,
                _ => return None,
            }
        } else if p == 1 && w.max(h) <= 16 {
            [0, 1, 2, 0, 3, 1, 2, 2, 1, 3, 1, 2, 3, 0][color]
        } else {
            0
        };
        // 4 = identity, 5 = vertical DCT, 6 = horizontal DCT.
        self.last_kind = kind;
        let axis = (5..=10).contains(&kind);
        let vertical = kind % 2 == 1;
        let tag = if axis {
            s.read(self.axis.get_mut(2 * ((w * h).ilog2() as usize - 4) + p)?)?
        } else {
            s.read(match w.min(32) * h.min(32) {
                16 => &mut self.eob16[p][..],
                32 => &mut self.eob32[p][..],
                64 => &mut self.eob64[p][..],
                128 => &mut self.eob128[p][..],
                256 => &mut self.eob256[p][..],
                512 => &mut self.eob512[p][..],
                1024 => &mut self.eob1024[p][..],
                _ => return None,
            })?
        };
        let context = if tiny { 8 + p } else { size * 2 + p };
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
        if axis {
            scan.extend((0..n).map(|i| if vertical { i } else { (i % h) * w + i / h }));
        } else {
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
            let along = |i| if vertical { at(0, i) } else { at(i, 0) };
            let near = [at(1, 0), at(0, 1), if axis { along(2) } else { at(1, 1) }];
            let coord = if vertical { y } else { x };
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
                    .chain(if axis {
                        [along(3), along(4)]
                    } else {
                        [at(2, 0), at(0, 2)]
                    })
                    .map(|v| v.min(3))
                    .sum::<usize>();
                let offset = if axis {
                    26 + coord.min(2) * 5
                } else if w < h && y < 2 {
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
                let index = if !axis && pos == 0 {
                    0
                } else {
                    offset + sum.div_ceil(2).min(4)
                };
                s.read(&mut self.base[context * 42 + index])?
            };
            if value == 3 {
                let offset = if pos == 0 {
                    0
                } else if (axis && coord == 0) || (!axis && x < 2 && y < 2) {
                    7
                } else {
                    14
                };
                let index = offset + near.iter().sum::<usize>().div_ceil(2).min(6);
                for _ in 0..4 {
                    let more = s.read(
                        &mut self.range
                            [21 * (if tiny { context } else { context.min(4 + p) }) + index],
                    )?;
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
            let step = if pos == 0 {
                self.step[plane]
            } else {
                self.ac[plane]
            };
            let magnitude = ((value as i64 * step as i64) & 0xffffff) as i32;
            data[pos] = ((magnitude >> size.saturating_sub(1)) * sign).clamp(-limit, limit - 1);
        }
        if n == 1 && kind == 0 && w.min(h) >= 8 && w.max(h) <= 2 * w.min(h) {
            let v = if rect {
                (data[0] * 2896 + 2048) >> 12
            } else {
                data[0]
            };
            let norm = |v: i32| (v * 2896 + 2048) >> 12;
            let row = if rect || w == 8 {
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
pub(super) enum Block {
    Constant(i32),
    Samples(Vec<i32>),
}
impl Block {
    pub fn at(&self, i: usize) -> i32 {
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
    q: Indices,
    select: bool,
    reduced_tx: bool,
    screen: bool,
    filter: bool,
    edge: bool,
    filters: super::filters::Filters,
    model: Option<&mut super::inter::Model>,
) -> Option<Vec<u16>> {
    let mut s = Symbols::new(data, update)?;
    let mut tree = Tree::default();
    let mut above = vec![Context::default(); width / 4 + 32];
    let mut skip_cdf = [31671, 16515, 4576].map(|v| [v, 32768, 0]);
    let mut ymode = tables::YMODE;
    let mut state = super::quant_inter::State::new(Box::new(Coeff::new(q, depth, reduced_tx)));
    let mut restore = super::restoration::Grid::new(filters.restore);
    let mut frame = super::quant_inter::Frame::new(width, height, select);
    let mut done: [Vec<bool>; 3] = std::array::from_fn(|i| {
        vec![
            false;
            (width >> usize::from(i > 0)).div_ceil(4) * (height >> usize::from(i > 0)).div_ceil(4)
        ]
    });
    let mut uv_top = vec![false; width.div_ceil(8) + 8];
    let pixels = width * height;
    let mut out = vec![0; pixels * 3 / 2];
    for sy in (0..height).step_by(sb) {
        let mut side = vec![Context::default(); sb / 4];
        let mut uv_side = [false; 16];
        for sx in (0..width).step_by(sb) {
            restore.read(&mut s, &mut state.lr, sx, sy, sb)?;
            tree.root(sx, sy, sb);
            while let Some(b) = tree.next(&mut s, &above, &side, width, height)? {
                let row = b.y % sb / 4;
                let ctx = above[b.x / 4].skip as usize + side[row].skip as usize;
                let skip = s.read(&mut skip_cdf[ctx])? != 0;
                if !skip {
                    filters.select(
                        &mut s,
                        &mut frame.indices[b.y / 64 * width.div_ceil(64) + b.x / 64],
                    )?;
                }
                state.coeff.update_index(&mut s, b, sb, skip, &mut frame)?;
                let mode = s.read(&mut ymode[above[b.x / 4].mode * 5 + side[row].mode])?;
                intra_block(
                    &mut s,
                    b,
                    skip,
                    Some(mode),
                    &mut above,
                    &mut side,
                    width,
                    height,
                    sb,
                    screen,
                    filter,
                    edge,
                    depth,
                    &mut out,
                    &mut done,
                    &mut uv_top,
                    &mut uv_side,
                    &mut frame,
                    &mut state,
                )?;
            }
        }
    }
    s.finish()?;
    if let Some(model) = model {
        model.inherit_partition(tree, skip_cdf);
        state.reset();
        model.quant = Some(state);
    }
    filters.apply(
        &mut out,
        width,
        height,
        depth,
        &frame.edges,
        &frame.coded,
        &frame.indices,
        &frame.levels,
        &[],
        &[],
        &restore,
    );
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

fn weights(n: usize) -> &'static [i32] {
    match n {
        4 => &[255, 149, 85, 64],
        8 => &[255, 197, 146, 105, 73, 50, 37, 32],
        16 => &[
            255, 225, 196, 170, 145, 123, 102, 84, 68, 54, 43, 33, 26, 20, 17, 16,
        ],
        32 => &[
            255, 240, 225, 210, 196, 182, 169, 157, 145, 133, 122, 111, 101, 92, 83, 74, 66, 59,
            52, 45, 39, 34, 29, 25, 21, 17, 14, 12, 10, 9, 8, 8,
        ],
        64 => &[
            255, 248, 240, 233, 225, 218, 210, 203, 196, 189, 182, 176, 169, 163, 156, 150, 144,
            138, 133, 127, 121, 116, 111, 106, 101, 96, 91, 86, 82, 77, 73, 69, 65, 61, 57, 54, 50,
            47, 44, 41, 38, 35, 32, 29, 27, 25, 22, 20, 18, 16, 15, 13, 12, 10, 9, 8, 7, 6, 6, 5,
            5, 4, 4, 4,
        ],
        _ => unreachable!(),
    }
}

#[derive(Clone)]
pub(super) struct Modes {
    uv: [[usize; 14]; 13],
    signs: [usize; 9],
    scales: [[usize; 17]; 6],
    angles: [[usize; 8]; 8],
    cfl: [[usize; 15]; 13],
    tx: [[usize; 4]; 3],
    palette: super::palette::Palette,
    tx8: [[usize; 3]; 3],
    tx16: [[usize; 4]; 3],
    filters_intra: [[usize; 3]; 14],
    fmode: [usize; 6],
    tx32: [[usize; 4]; 3],
    inter_y: [[usize; 14]; 4],
}
impl Default for Modes {
    fn default() -> Self {
        let uv = tables::UV;
        let signs = [1418, 2123, 13340, 18405, 26972, 28343, 32294, 32768, 0];
        let scales = tables::ALPHA;
        let angles = tables::ANGLE;
        let cfl = tables::CFL;
        let tx = [5782, 5782, 16803].map(|v| [v, if v == 5782 { 11475 } else { 22759 }, 32768, 0]);
        let palette = super::palette::Palette::default();
        let tx8 = [19968, 19968, 24320].map(|x| [x, 32768, 0]);
        let tx16 = [
            [12272, 30172, 32768, 0],
            [12272, 30172, 32768, 0],
            [18677, 30848, 32768, 0],
        ];
        let filters_intra = [
            4621, 6743, 5893, 7866, 12551, 9394, 12408, 14301, 12756, 22343, 12770, 10368, 20229,
            18101,
        ]
        .map(|v| [v, 32768, 0]);
        let fmode = [8949, 12776, 17211, 29558, 32768, 0];

        let tx32 = [
            [12986, 15180, 32768, 0],
            [12986, 15180, 32768, 0],
            [24302, 25602, 32768, 0],
        ];

        let inter_y = [
            [
                22801, 23489, 24293, 24756, 25601, 26123, 26606, 27418, 27945, 29228, 29685, 30349,
                32768, 0,
            ],
            [
                18673, 19845, 22631, 23318, 23950, 24649, 25527, 27364, 28152, 29701, 29984, 30852,
                32768, 0,
            ],
            [
                19770, 20979, 23396, 23939, 24241, 24654, 25136, 27073, 27830, 29360, 29730, 30659,
                32768, 0,
            ],
            [
                20155, 21301, 22838, 23178, 23261, 23533, 23703, 24804, 25352, 26575, 27016, 28049,
                32768, 0,
            ],
        ];

        Self {
            uv,
            signs,
            scales,
            angles,
            cfl,
            tx,
            palette,
            tx8,
            tx16,
            filters_intra,
            fmode,
            tx32,
            inter_y,
        }
    }
}
impl Modes {
    pub fn reset(&mut self) {
        fn clear<const N: usize>(a: &mut [[usize; N]]) {
            for v in a {
                v[N - 1] = 0
            }
        }
        clear(&mut self.uv);
        clear(&mut self.scales);
        clear(&mut self.angles);
        clear(&mut self.cfl);
        clear(&mut self.tx);
        clear(&mut self.tx8);
        clear(&mut self.tx16);
        clear(&mut self.tx32);
        clear(&mut self.filters_intra);
        clear(&mut self.inter_y);
        self.signs[8] = 0;
        self.fmode[5] = 0;
        self.palette.reset();
    }
}
pub(super) fn intra_block(
    mut s: &mut Symbols,
    b: super::partition::Block,
    skip: bool,
    key: Option<usize>,
    above: &mut [Context],
    side: &mut [Context],
    width: usize,
    height: usize,
    sb: usize,
    screen: bool,
    filter: bool,
    edge: bool,
    depth: usize,
    mut out: &mut [u16],
    done: &mut [Vec<bool>; 3],
    uv_top: &mut [bool],
    uv_side: &mut [bool],
    frame: &mut super::quant_inter::Frame,
    state: &mut super::quant_inter::State,
) -> Option<()> {
    let pixels = width * height;
    let select = frame.select;
    let Modes {
        uv,
        signs,
        scales,
        angles,
        cfl,
        tx,
        palette,
        tx8,
        tx16,
        filters_intra,
        fmode,
        tx32,
        inter_y,
    } = state.modes.as_mut();
    if !matches!(b.w, 4 | 8 | 16 | 32 | 64 | 128) || !matches!(b.h, 4 | 8 | 16 | 32 | 64 | 128) {
        return None;
    }
    if b.w.max(b.h) > 4 * b.w.min(b.h) {
        return None;
    }
    let small = 6 - b.w.max(b.h).min(64).ilog2() as usize;

    let row = (b.y % sb) / 4;
    let col = b.x / 4;
    let mode = if let Some(m) = key {
        m
    } else {
        s.read(&mut inter_y[(b.w.min(b.h).ilog2() as usize - 2).min(3)])?
    };
    let read_angle = |s: &mut Symbols, angles: &mut [[usize; 8]; 8], m: usize| -> Option<i32> {
        if !(1..=8).contains(&m) {
            return Some(0);
        }
        Some(
            [0, 90, 180, 45, 135, 113, 157, 203, 67][m]
                + if b.w * b.h >= 64 {
                    3 * (s.read(&mut angles[m - 1])? as i32 - 3)
                } else {
                    0
                },
        )
    };
    let ay = read_angle(&mut s, angles, mode)?;
    let chroma = (b.w >= 8 || col % 2 != 0) && (b.h >= 8 || row % 2 != 0);
    let color = if !chroma {
        0
    } else {
        s.read(if small != 0 {
            &mut cfl[mode][..]
        } else {
            &mut uv[mode][..]
        })?
    };
    let mut alpha = [0; 3];
    let auv = read_angle(&mut s, angles, color)?;
    if color == 13 {
        let pair = s.read(signs)? + 1;
        let codes = [pair / 3, pair % 3];
        for i in 0..2 {
            if codes[i] != 0 {
                let a = 1 + s.read(&mut scales[3 * (codes[i] - 1) + codes[1 - i]])? as i32;
                alpha[i + 1] = if codes[i] == 1 { -a } else { a };
            }
        }
    }
    let mut cache = Default::default();
    let list = if screen && b.w * b.h >= 64 && b.w.max(b.h) <= 64 {
        let (ctx, colors) = super::palette::Palette::cache(&above[b.x / 4], &side[row], b.y);
        cache = colors;
        palette.read(
            &mut s,
            b.w,
            b.h,
            ctx,
            &mut cache,
            chroma && color == 0,
            mode == 0,
            depth,
        )?
    } else {
        Default::default()
    };
    let filt = if mode == 0
        && list[0].is_empty()
        && filter
        && small != 0
        && s.read(
            &mut filters_intra[match (b.w, b.h) {
                (4, 4) => 0,
                (4, 8) => 1,
                (8, 4) => 2,
                (8, 8) => 3,
                (8, 16) => 4,
                (16, 8) => 5,
                (16, 16) => 6,
                (16, 32) => 7,
                (32, 16) => 8,
                (4, 16) => 10,
                (16, 4) => 11,
                (8, 32) => 12,
                (32, 8) => 13,
                _ => 9,
            }],
        )? != 0
    {
        Some(s.read(fmode)?)
    } else {
        None
    };
    let visible = b.w.min(width - b.x);
    let colors = palette.tokens(&mut s, visible, b.h.min(height - b.y), &mut cache, list)?;
    // For inter neighbors the intra transform context uses the prediction
    // block size, even when the neighbor has split its residual transforms.
    let left_h = if b.x == 0 || side[row].intra {
        frame.left_size(b.x, b.y)
    } else {
        side[row].height
    };
    let above_w = if b.y == 0 || above[col].intra {
        frame.above_size(b.x, b.y)
    } else {
        above[col].width
    };
    let tc = usize::from(left_h >= b.h.min(64)) + usize::from(above_w >= b.w.min(64));
    let levels = if small == 4 {
        0
    } else if select && small == 3 {
        s.read(&mut tx8[tc])?
    } else if select {
        s.read(if small == 2 {
            &mut tx16[tc]
        } else if small == 1 {
            &mut tx32[tc]
        } else {
            &mut tx[tc]
        })?
    } else {
        0
    };
    let luma = b.w.max(b.h).min(64) >> levels;
    if luma < 4 {
        return None;
    }
    // Residuals are interleaved by plane inside each 64-sample region.
    // Chroma-from-luma samples the reconstructed extent of the final
    // transform, including samples beyond the visible edge of the picture.
    let padded = color == 13
        && b.w >= 8
        && b.h >= 8
        && filt.is_none()
        && colors[0].is_empty()
        && (b.x + b.w > width || b.y + b.h > height);
    let mut extension = if padded {
        vec![0u16; b.w * b.h]
    } else {
        Vec::new()
    };
    let mut extent = [0usize; 2];
    let stride64 = width.div_ceil(64);
    let idx = frame.indices[b.y / 64 * stride64 + b.x / 64];
    for oy in (0..b.h.min(height - b.y)).step_by(64) {
        for ox in (0..b.w.min(width - b.x)).step_by(64) {
            frame.indices[(b.y + oy) / 64 * stride64 + (b.x + ox) / 64] = idx;
            for plane in 0..if chroma { 3 } else { 1 } {
                let p = usize::from(plane != 0);
                let stride = width >> p;
                let angle = [ay, auv][p];
                let smooth = if p == 0 {
                    above[b.x / 4].smooth || side[row].smooth
                } else {
                    uv_top[col / 2] || uv_side[row / 2]
                };
                let shift = if p == 0 { levels } else { 1 };
                let nw = if p == 0 {
                    b.w.min(luma)
                } else {
                    (b.w.min(64) >> shift).max(4)
                };
                let nh = if p == 0 {
                    b.h.min(luma)
                } else {
                    (b.h.min(64) >> shift).max(4)
                };
                let sx = nw << p;
                let sy = nh << p;
                for dy in (oy..b.h.min(height - b.y).min(oy + 64)).step_by(sy) {
                    for dx in (ox..b.w.min(width - b.x).min(ox + 64)).step_by(sx) {
                        let x = ((b.x + dx) >> p) & !3;
                        let y = ((b.y + dy) >> p) & !3;
                        let directional = if !matches!(angle, 0 | 90 | 180) {
                            let offset = [0, pixels, pixels + pixels / 4][plane];
                            Some(super::directional::large(
                                &out[offset..],
                                x,
                                y,
                                stride,
                                height >> p,
                                nw,
                                nh,
                                angle,
                                edge,
                                smooth,
                                &done[plane],
                                1 << (depth - 1),
                            ))
                        } else {
                            None
                        };
                        for r in (y..(y + nh).min(height >> p)).step_by(4) {
                            for c in (x..(x + nw).min(stride)).step_by(4) {
                                done[plane][r / 4 * stride.div_ceil(4) + c / 4] = true;
                            }
                        }
                        if plane == 0 && !skip {
                            for r in (y..(y + nh).min(height)).step_by(8) {
                                for c in (x..(x + nw).min(width)).step_by(8) {
                                    frame.coded[r / 8 * (width / 8) + c / 8] = true;
                                }
                            }
                        }
                        let residual = frame.residual(
                            s,
                            state,
                            plane,
                            x,
                            y,
                            nw,
                            nh,
                            b,
                            skip,
                            Some((filt.map_or(mode, |v| [0, 1, 2, 6, 0][v]), color)),
                        )?;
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
                                sum += out[base - 1 + k.min((height >> p) - y - 1) * stride] as i32;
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
                            // Chroma-from-luma is signaled only up to 32x32
                            // blocks here. Average 2x2 cells with Q3 precision.
                            for j in 0..nh {
                                for k in 0..nw {
                                    let (src, i, pitch) = if padded {
                                        let row = (2 * j).min(extent[1] - 2);
                                        let col = (2 * k).min(extent[0] - 2);
                                        (&extension[..], row * b.w + col, b.w)
                                    } else {
                                        let r = (y + j).min(height / 2 - 1);
                                        let c = (x + k).min(width / 2 - 1);
                                        (&out[..], 2 * (r * width + c), width)
                                    };
                                    luma[j * nw + k] = 2 * [i, i + 1, i + pitch, i + pitch + 1]
                                        .into_iter()
                                        .map(|i| src[i] as i32)
                                        .sum::<i32>();
                                }
                            }
                            let mean = (luma.iter().sum::<i32>() + (nw * nh / 2) as i32)
                                / (nw * nh) as i32;
                            for v in &mut luma {
                                let diff = (*v - mean) * alpha[plane];
                                *v = diff.signum() * ((diff.abs() + 32) >> 6);
                            }
                        }
                        let full = padded && p == 0;
                        if full {
                            extent[0] = extent[0].max(dx + nw);
                            extent[1] = extent[1].max(dy + nh);
                        }
                        for j in 0..if full { nh } else { nh.min((height >> p) - y) } {
                            let start = base + j * stride;
                            for k in 0..if full { nw } else { nw.min(stride - x) } {
                                let mid = 1 << (depth - 1);
                                let above = |i: usize| {
                                    if y != 0 {
                                        out[base - stride + i.min(stride - x - 1)] as i32
                                    } else if x != 0 {
                                        out[base - 1] as i32
                                    } else {
                                        mid - 1
                                    }
                                };
                                let left = |i: usize| {
                                    if x != 0 {
                                        out[base - 1 + i.min((height >> p) - y - 1) * stride] as i32
                                    } else if y != 0 {
                                        out[base - stride] as i32
                                    } else {
                                        mid + 1
                                    }
                                };
                                let value = match if p == 0 { mode } else { color } {
                                    1..=8 if directional.is_some() => {
                                        directional.as_ref()?[j * nw + k]
                                    }
                                    1 => above(k),
                                    2 => left(j),
                                    9..=11 => {
                                        let a = weights(nw)[k];
                                        let b = weights(nh)[j];
                                        let h = a * left(j) + (256 - a) * above(nw - 1);
                                        let v = b * above(k) + (256 - b) * left(nh - 1);
                                        match if p == 0 { mode } else { color } {
                                            9 => (h + v + 256) >> 9,
                                            10 => (v + 128) >> 8,
                                            _ => (h + 128) >> 8,
                                        }
                                    }
                                    12 => {
                                        let corner = match (x, y) {
                                            (0, 0) => mid,
                                            (0, _) => above(0),
                                            (_, 0) => left(0),
                                            _ => out[base - stride - 1] as i32,
                                        };
                                        let estimate = left(j) + above(k) - corner;
                                        [left(j), above(k), corner]
                                            .into_iter()
                                            .min_by_key(|v| (estimate - *v).abs())
                                            .unwrap()
                                    }
                                    13 => (pred + luma[j * nw + k]).clamp(0, 2 * mid - 1),
                                    _ => pred,
                                };
                                let value = if colors[plane].is_empty() {
                                    value
                                } else {
                                    let u = (dx >> p) + k;
                                    let v = (dy >> p) + j;
                                    colors[plane][v * (visible >> p).max(4) + u] as i32
                                };
                                let reconstructed = (value + residual.at(j * nw + k))
                                    .clamp(0, (1 << depth) - 1)
                                    as u16;
                                if full {
                                    extension[(dy + j) * b.w + dx + k] = reconstructed;
                                }
                                if x + k < stride && y + j < height >> p {
                                    out[start + k] = reconstructed;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    if chroma {
        uv_top[col / 2..col / 2 + (b.w / 8).max(1)].fill((9..=11).contains(&color));
        uv_side[row / 2..row / 2 + (b.h / 8).max(1)].fill((9..=11).contains(&color));
    }
    let context = Context {
        palette: cache,
        smooth: (9..=11).contains(&mode),
        mode: [0, 1, 2, 3, 4, 4, 4, 4, 3, 0, 1, 2, 0][mode],
        skip,
        width: b.w,
        height: b.h,
        intra: true,
    };
    above[b.x / 4..b.x / 4 + b.w / 4].fill(context.clone());
    side[row..row + b.h / 4].fill(context);
    Some(())
}
