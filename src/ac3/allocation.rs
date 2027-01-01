//! AC-3 logarithmic power, masking and bit allocation (tables 6.14–16).

use super::{Allocation, Bits, Channel, Group, hybrid};
const H: [[i32; 50]; 3] = [
    [
        1232, 1232, 1088, 1024, 992, 960, 944, 944, 928, 928, 928, 928, 928, 912, 912, 912, 896,
        896, 880, 880, 864, 864, 848, 848, 832, 832, 816, 800, 784, 768, 752, 752, 752, 752, 768,
        784, 832, 912, 992, 1056, 1120, 1168, 1184, 1120, 1088, 1088, 1312, 2048, 2112, 2112,
    ],
    [
        1264, 1264, 1120, 1040, 992, 976, 960, 944, 944, 928, 928, 928, 928, 928, 912, 912, 912,
        896, 896, 896, 880, 880, 864, 864, 848, 848, 832, 832, 800, 784, 768, 752, 752, 752, 752,
        768, 800, 848, 912, 992, 1056, 1104, 1184, 1168, 1120, 1088, 1152, 1584, 2112, 2112,
    ],
    [
        1408, 1408, 1200, 1104, 1056, 1008, 992, 976, 960, 944, 944, 944, 928, 928, 928, 928, 928,
        928, 928, 928, 912, 912, 912, 912, 896, 896, 896, 880, 864, 848, 832, 816, 800, 784, 768,
        752, 752, 752, 768, 784, 816, 848, 960, 1040, 1136, 1184, 1120, 1088, 1104, 1248,
    ],
];
const ADD: [i32; 256] = [
    64, 63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 52, 51, 50, 49, 48, 47, 47, 46, 45, 44, 44,
    43, 42, 41, 41, 40, 39, 38, 38, 37, 36, 36, 35, 35, 34, 33, 33, 32, 32, 31, 30, 30, 29, 29, 28,
    28, 27, 27, 26, 26, 25, 25, 24, 24, 23, 23, 22, 22, 21, 21, 21, 20, 20, 19, 19, 19, 18, 18, 18,
    17, 17, 17, 16, 16, 16, 15, 15, 15, 14, 14, 14, 13, 13, 13, 13, 12, 12, 12, 12, 11, 11, 11, 11,
    10, 10, 10, 10, 10, 9, 9, 9, 9, 9, 8, 8, 8, 8, 8, 8, 7, 7, 7, 7, 7, 7, 6, 6, 6, 6, 6, 6, 6, 6,
    5, 5, 5, 5, 5, 5, 5, 5, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 4, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
    3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
    1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0,
];
const BAP: [usize; 64] = [
    0, 1, 1, 1, 1, 1, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 9,
    10, 10, 10, 10, 11, 11, 11, 11, 12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 14, 14, 14, 14,
    15, 15, 15, 15, 15, 15, 15, 15, 15,
];
const EDGES: [usize; 51] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
    26, 27, 28, 31, 34, 37, 40, 43, 46, 49, 55, 61, 67, 73, 79, 85, 97, 109, 121, 133, 157, 181,
    205, 229, 253,
];

struct Mask {
    fast: i32,
    slow: i32,
    low: i32,
    initial: bool,
}

fn power(c: &Channel, first: usize, stop: usize) -> [i32; 51] {
    let mut power = [0i32; 51];
    let psd = |i: usize| 3072 - 128 * c.exp[i];
    for i in first..stop {
        let lo = EDGES[i].max(c.lo);
        let mut v = psd(lo);
        for j in lo + 1..EDGES[i + 1].min(c.end) {
            let z = psd(j);
            v = v.max(z) + ADD[((v - z).unsigned_abs() as usize / 2).min(255)];
        }
        power[i] = v;
    }
    power
}
impl Mask {
    fn compensate(&mut self, bands: std::ops::Range<usize>, i: usize, p: i32, next: i32) {
        let mut low = self.low;
        if bands.start == 0 && i < 20 && !(bands.end == 7 && i == 6) {
            if next == p + 256 {
                low = if i < 7 { 384 } else { 320 }
            } else if p > next {
                low = (low - 64).max(0)
            }
        } else if (20..22).contains(&i) {
            low = (low - 128).max(0)
        }
        self.low = low;
    }

    fn excite(&mut self, a: &Allocation, gain: i32, i: usize, [p, next]: [i32; 2]) -> i32 {
        let low = self.low;
        let excite = if self.initial {
            self.fast = p - gain;
            self.slow = p - a.sgain;
            if i >= 2 && (p <= next || i == 6) {
                self.initial = false
            }
            self.fast - low
        } else {
            self.fast = (self.fast - a.fast).max(p - gain);
            self.slow = (self.slow - a.slow).max(p - a.sgain);
            (self.fast - if i < 22 { low } else { 0 }).max(self.slow)
        };
        excite + ((a.knee - p).max(0) >> 2)
    }
}
impl Allocation {
    fn mask(&self, first: usize) -> Mask {
        Mask {
            fast: self.fleak,
            slow: self.sleak,
            low: 0,
            initial: first == 0,
        }
    }

    pub(super) fn info(&mut self, b: &mut Bits) -> Option<()> {
        self.slow = [15, 17, 19, 21][b.get(2)?];
        self.fast = [63, 83, 103, 123][b.get(2)?];
        self.sgain = [1344, 1240, 1144, 1040][b.get(2)?];
        self.knee = [0, 1792, 2304, 2816][b.get(2)?];
        self.floor = [752, 688, 624, 560, 496, 368, 240, -2048][b.get(3)?];
        Some(())
    }
    pub(super) fn assign(&self, c: &mut Channel) -> Option<()> {
        if c.end > 253 || c.lo >= c.end || c.end < 7 {
            return None;
        }
        if self.snr == -960 && c.fine == 0 {
            c.bap.fill(0);
            return Some(());
        }
        let pointers = if c.hybrid.is_some() {
            &hybrid::POINTERS
        } else {
            &BAP
        };
        // Coupling may begin inside a band.
        let first = EDGES.partition_point(|&s| s <= c.lo) - 1;
        let stop = EDGES.partition_point(|&s| s < c.end);
        let power = power(c, first, stop);
        let mut state = self.mask(first);
        for i in first..stop {
            let pair = [power[i], power[i + 1]];
            state.compensate(first..stop, i, pair[0], pair[1]);
            let excite = state.excite(self, c.gain, i, pair);
            let mask = excite.max(H[self.rate][i]) + c.delta[i];
            let floor = ((mask - self.snr - c.fine - self.floor).max(0) & 0x1fe0) + self.floor;
            for j in EDGES[i].max(c.lo)..EDGES[i + 1].min(c.end) {
                c.bap[j] = pointers[((3072 - 128 * c.exp[j] - floor) >> 5).clamp(0, 63) as usize]
            }
        }
        Some(())
    }
}
impl Channel {
    fn first_exponent(&mut self, b: &mut Bits) -> Option<(usize, i32)> {
        let mut v = b.get(4)? as i32;
        let mut i = self.lo;
        if i == 0 {
            self.exp[0] = v;
            i += 1
        } else {
            v *= 2
        }
        Some((i, v))
    }

    pub(super) fn exponents(&mut self, b: &mut Bits, strategy: usize) -> Option<()> {
        if strategy == 0 {
            return Some(());
        }
        let repeat = 1 << (strategy - 1);
        let (mut i, mut v) = self.first_exponent(b)?;
        while i < self.end {
            let code = b.get(7)?;
            if code >= 125 {
                return None;
            }
            for div in [25, 5, 1] {
                v += (code / div % 5) as i32 - 2;
                if !(0..=24).contains(&v) {
                    return None;
                }
                let end = (i + repeat).min(self.end);
                if i < end {
                    self.exp.get_mut(i..end)?.fill(v);
                }
                i += repeat;
            }
        }
        Some(())
    }
}
impl Group {
    fn grouped(&mut self, b: &mut Bits, k: usize) -> Option<f64> {
        let (n, size, width) = match k {
            1 => (3, 3, 5),
            2 => (5, 3, 7),
            _ => (11, 2, 7),
        };
        let list = &mut self.cache[k / 2];
        if list.is_empty() {
            let mut code = b.get(width)?;
            for _ in 0..size {
                let q = code % n;
                code /= n;
                list.push(((2 * q + 1) as f64 - n as f64) / n as f64)
            }
            if code != 0 {
                return None;
            }
        }
        list.pop()
    }
    fn value(&mut self, b: &mut Bits, k: usize) -> Option<f64> {
        match k {
            0 => Some(0.),
            1 | 2 | 4 => self.grouped(b, k),
            3 | 5 => {
                let n = if k == 3 { 7 } else { 15 };
                let q = b.get(if k == 3 { 3 } else { 4 })?;
                Some(((2 * q + 1) as f64 - n as f64) / n as f64)
            }
            _ => {
                let width = [5, 6, 7, 8, 9, 10, 11, 12, 14, 16][k - 6];
                let sign = 1 << (width - 1);
                Some(((b.get(width)? as i32 ^ sign) - sign) as f64 / sign as f64)
            }
        }
    }
    pub(super) fn unpack(&mut self, b: &mut Bits, c: &mut Channel, block: usize) -> Option<()> {
        if c.hybrid.is_some() {
            return hybrid::unpack(b, c, block);
        }
        c.coeff.fill(0.);
        for i in c.lo..c.end {
            c.coeff[i] = self.value(b, c.bap[i])? * 2f64.powi(-c.exp[i])
        }
        Some(())
    }
}
