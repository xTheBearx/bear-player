// Arithmetic decoding engine and context models, ITU-T H.264 section 9.3.
use super::tables::*;
use std::sync::LazyLock;

// The Cb and Cr blocks of 4:4:4 pictures start from the luma models.
// Each entry copies `n` contexts between two offsets.
const COPIES: &[(usize, usize, usize)] = &[
    (460, 85, 12),
    (472, 85, 12),
    (484, 105, 44),
    (528, 105, 44),
    (572, 166, 44),
    (616, 166, 44),
    (660, 402, 15),
    (675, 436, 15),
    (690, 417, 9),
    (699, 451, 9),
    (708, 426, 10),
    (718, 402, 15),
    (733, 436, 15),
    (748, 417, 9),
    (757, 451, 9),
    (766, 426, 10),
    (776, 277, 44),
    (820, 277, 44),
    (864, 338, 44),
    (908, 338, 44),
    (952, 227, 30),
    (982, 227, 30),
    (1012, 93, 4),
    (1016, 93, 4),
    (1020, 93, 4),
];

/// Probability states for every slice type and quantizer, 1024 contexts each.
static MODELS: LazyLock<Vec<[u8; 1024]>> = LazyLock::new(|| {
    let mut source: [usize; 1024] = std::array::from_fn(|i| i);
    for &(to, from, n) in COPIES {
        for i in 0..n {
            source[to + i] = from + i
        }
    }
    let mut out = Vec::with_capacity(4 * 52);
    for table in &INIT {
        for qp in 0..52 {
            out.push(std::array::from_fn(|i| {
                let k = source[i];
                let p = ((table[k * 2] as i32 * qp) >> 4) + table[k * 2 + 1] as i32;
                let p = p.clamp(1, 126) as u8;
                if p < 64 { 2 * p } else { (127 - p) * 2 + 1 }
            }))
        }
    }
    out
});
pub fn models(model: usize, qp: i32) -> &'static [u8; 1024] {
    &MODELS[model * 52 + qp.clamp(0, 51) as usize]
}

/// Range of the less probable symbol, indexed by the range quarter and state.
static LPS: [u8; 512] = {
    let mut out = [0; 512];
    let mut i = 0;
    while i < 512 {
        out[i] = RANGE[i % 128 / 2][i / 128] as u8;
        i += 1
    }
    out
};
/// Following states after the more and less probable symbols.
static NEXT: [[u8; 128]; 2] = {
    let mut out = [[0; 128]; 2];
    let mut i = 0;
    while i < 128 {
        out[0][i] = TRANS[i][i % 2];
        out[1][i] = TRANS[i][1 - i % 2];
        i += 1
    }
    out
};

/// `low` holds the offset of the standard in bits 54 to 62, followed by
/// `spare` unread bits. The free top bit lets bypass bins double the offset.
#[derive(Clone, Copy)]
pub struct Engine<'a> {
    low: u64,
    range: u32,
    spare: i32,
    data: &'a [u8],
    pos: usize,
}
const TOP: u32 = 54;
/// Next four bytes. Zeros follow the end of the data.
#[cold]
#[inline(never)]
fn fetch(data: &[u8], pos: usize) -> u32 {
    std::array::from_fn::<u32, 4, _>(|i| data.get(pos + i).map_or(0, |&b| b as u32))
        .iter()
        .fold(0, |v, b| v << 8 | b)
}
impl<'a> Engine<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        let mut e = Self {
            low: 0,
            range: 510,
            spare: -9,
            data,
            pos,
        };
        e.refill();
        e
    }
    /// Read past the end, which damaged slices do.
    pub fn over(&self) -> bool {
        self.pos > self.data.len() + 4
    }
    #[inline(always)]
    fn refill(&mut self) {
        self.low |= (fetch(self.data, self.pos) as u64) << (TOP as i32 - 32 - self.spare);
        self.pos += 4;
        self.spare += 32
    }
    /// Byte position after a terminating bin, where raw samples start.
    pub fn aligned(&self) -> usize {
        (self.pos * 8 - self.spare as usize).div_ceil(8)
    }
    /// Bits read so far.
    pub fn used(&self) -> usize {
        (self.pos * 8).saturating_sub(self.spare as usize)
    }
    #[inline(always)]
    fn renew(&mut self, range: u32) {
        let shift = range.leading_zeros() - 23;
        self.range = range << shift;
        self.low <<= shift;
        self.spare -= shift as i32
    }
    #[inline(always)]
    pub fn bin(&mut self, state: &mut u8) -> u32 {
        if self.spare < 8 {
            self.refill()
        }
        let s = *state as usize & 127;
        let sub = LPS[(self.range as usize & 0xc0) * 2 + s] as u32;
        let rest = self.range - sub;
        let scaled = (rest as u64) << TOP;
        let less = self.low >= scaled;
        self.low -= if less { scaled } else { 0 };
        *state = NEXT[less as usize][s];
        self.renew(if less { sub } else { rest });
        s as u32 & 1 ^ less as u32
    }
    #[inline(always)]
    pub fn bypass(&mut self) -> u32 {
        if self.spare < 8 {
            self.refill()
        }
        self.spare -= 1;
        self.low <<= 1;
        let scaled = (self.range as u64) << TOP;
        let one = self.low >= scaled;
        self.low -= if one { scaled } else { 0 };
        one as u32
    }
    pub fn terminate(&mut self) -> bool {
        if self.spare < 8 {
            self.refill()
        }
        self.range -= 2;
        if self.low >= (self.range as u64) << TOP {
            // The last bit read so far is the stop bit.
            return true;
        }
        self.renew(self.range);
        false
    }
    /// Exp-Golomb suffix of order `k` in bypass bins.
    fn escape(&mut self, mut k: u32) -> i32 {
        let mut v = 0;
        while k < 24 && self.bypass() != 0 {
            v += 1 << k;
            k += 1
        }
        for i in (0..k).rev() {
            v += (self.bypass() as i32) << i
        }
        v
    }
    /// Motion vector difference. `sum` adds both neighbouring magnitudes.
    pub fn mvd(&mut self, ctx: &mut [u8; 1024], base: usize, sum: u32) -> i32 {
        let first = base + (sum > 2) as usize + (sum > 32) as usize;
        if self.bin(&mut ctx[first]) == 0 {
            return 0;
        }
        let mut n = 1;
        while n < 9 && self.bin(&mut ctx[base + (2 + n).min(6)]) != 0 {
            n += 1
        }
        let mut v = n as i32;
        if n == 9 {
            v += self.escape(3)
        }
        if self.bypass() != 0 { -v } else { v }
    }
    #[inline(always)]
    fn significant(
        &mut self,
        ctx: &mut [u8; 1024],
        found: &mut [u8; 64],
        max: usize,
        offsets: impl Fn(usize) -> (usize, usize),
    ) -> usize {
        let mut n = 0;
        for i in 0..max - 1 {
            let (sig, last) = offsets(i);
            if self.bin(&mut ctx[sig & 1023]) == 0 {
                continue;
            }
            found[n & 63] = i as u8;
            n += 1;
            if self.bin(&mut ctx[last & 1023]) != 0 {
                return n;
            }
        }
        // Without a last flag the final position is implicitly present.
        found[n & 63] = (max - 1) as u8;
        n + 1
    }

    #[inline(always)]
    fn positions(
        &mut self,
        ctx: &mut [u8; 1024],
        found: &mut [u8; 64],
        (cat, field): (usize, bool),
        max: usize,
    ) -> usize {
        let (sig, last) = (
            SIG_BASE[field as usize][cat],
            LAST_BASE[field as usize][cat],
        );

        if max == 64 {
            let offsets = &SIG[field as usize];
            self.significant(ctx, found, max, |i| {
                (sig + offsets[i] as usize, last + LAST[i] as usize)
            })
        } else if cat == 3 {
            let unit = max / 4;
            self.significant(ctx, found, max, |i| {
                let k = (i / unit).min(2);
                (sig + k, last + k)
            })
        } else {
            self.significant(ctx, found, max, |i| (sig + i, last + i))
        }
    }

    #[inline(always)]
    fn greater_than_one(&mut self, state: &mut u8) -> i32 {
        let mut v = 2;
        while v < 15 && self.bin(state) != 0 {
            v += 1
        }
        if v == 15 {
            v += self.escape(0)
        }

        v
    }

    #[inline(always)]
    fn levels(
        &mut self,
        ctx: &mut [u8; 1024],
        cat: usize,
        found: &[u8],
        mut put: impl FnMut(usize, i32),
    ) {
        let ctx: &mut [u8; 10] = (&mut ctx[LEVEL_BASE[cat]..][..10]).try_into().unwrap();
        // One counts levels of magnitude one, larger counts all others.
        let (mut one, mut larger) = (1usize, 0usize);
        let most = if cat == 3 { 3 } else { 4 };
        for &at in found.iter().rev() {
            let mut v = 1;
            if self.bin(&mut ctx[one]) != 0 {
                one = 0;
                let state = &mut ctx[5 + larger.min(most)];
                larger += 1;
                v = self.greater_than_one(state);
            } else if one > 0 {
                one = (one + 1).min(4)
            }
            let sign = -(self.bypass() as i32);
            put(at as usize, (v ^ sign) - sign)
        }
    }
    /// Decode the coefficients of one block after its coded flag. `put`
    /// receives scan positions and levels. Returns the coefficient count.
    #[inline(always)]
    pub fn block(
        &mut self,
        ctx: &mut [u8; 1024],
        (cat, field): (usize, bool),
        max: usize,
        put: impl FnMut(usize, i32),
    ) -> usize {
        // Local copies keep the state in registers.
        let mut e = *self;
        let mut found = [0u8; 64];
        let n = e.positions(ctx, &mut found, (cat, field), max);
        e.levels(ctx, cat, &found[..n], put);
        *self = e;
        n
    }
}
// Context offsets for the block categories: DC, AC and 4x4 luma, chroma DC,
// chroma AC, 8x8 luma, then the first three and 8x8 for Cb and for Cr.
pub const CODED_BASE: [usize; 14] = [
    85, 89, 93, 97, 101, 1012, 460, 464, 468, 1016, 472, 476, 480, 1020,
];
const SIG_BASE: [[usize; 14]; 2] = [
    [
        105, 120, 134, 149, 152, 402, 484, 499, 513, 660, 528, 543, 557, 718,
    ],
    [
        277, 292, 306, 321, 324, 436, 776, 791, 805, 675, 820, 835, 849, 733,
    ],
];
const LAST_BASE: [[usize; 14]; 2] = [
    [
        166, 181, 195, 210, 213, 417, 572, 587, 601, 690, 616, 631, 645, 748,
    ],
    [
        338, 353, 367, 382, 385, 451, 864, 879, 893, 699, 908, 923, 937, 757,
    ],
];
const LEVEL_BASE: [usize; 14] = [
    227, 237, 247, 257, 266, 426, 952, 962, 972, 708, 982, 992, 1002, 766,
];

#[cfg(test)]
struct Serial<'a> {
    data: &'a [u8],
    pos: usize,
    offset: u32,
    range: u32,
}
#[cfg(test)]
impl Serial<'_> {
    fn bit(&mut self) -> u32 {
        let i = self.pos;
        self.pos += 1;
        (self.data[i / 8] >> (7 - i % 8)) as u32 & 1
    }
    fn bypass(&mut self) -> u32 {
        self.offset = self.offset * 2 + self.bit();
        let one = self.offset >= self.range;
        if one {
            self.offset -= self.range;
        }
        one as u32
    }
    fn bin(&mut self, model: &mut (usize, u32)) -> u32 {
        let (state, mps) = *model;
        let sub = RANGE[state][(self.range as usize >> 6) & 3] as u32;
        self.range -= sub;
        let mut v = mps;
        if self.offset >= self.range {
            self.offset -= self.range;
            self.range = sub;
            v ^= 1
        }
        let next = TRANS[state * 2 + mps as usize][v as usize] as usize;
        *model = (next / 2, next as u32 & 1);
        while self.range < 256 {
            self.range *= 2;

            self.offset = self.offset * 2 + self.bit();
        }
        v
    }
}

#[cfg(test)]
fn serial_bytes() -> Vec<u8> {
    let mut seed = 1u32;
    (0..4000)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 24) as u8
        })
        .collect()
}
#[test]
fn matches_bit_serial_engine() {
    // Decode pseudo-random bytes with the literal procedure of the standard.
    let data = serial_bytes();
    let mut serial = Serial {
        data: &data,
        offset: 0,
        range: 510,
        pos: 0,
    };
    for _ in 0..9 {
        serial.offset = serial.offset * 2 + serial.bit();
    }
    let mut e = Engine::new(&data, 0);
    let mut states = *models(1, 30);
    let mut slow: Vec<(usize, u32)> = states
        .iter()
        .map(|&s| (s as usize / 2, s as u32 & 1))
        .collect();
    for i in 0..12000 {
        let k = i % 460;
        if i % 7 == 3 {
            assert_eq!(e.bypass(), serial.bypass());
        } else {
            let v = serial.bin(&mut slow[k]);
            assert_eq!(e.bin(&mut states[k]), v, "bin {i}");
        }
    }
}

#[test]
fn implicit_last_significance_needs_no_extra_decision() {
    let mut engine = Engine::new(&[0; 32], 0);
    let mut ctx = [0; 1024];
    let mut found = [0; 64];
    let n = engine.significant(&mut ctx, &mut found, 4, |i| (i, 4 + i));
    assert_eq!(&found[..n], &[3]);
    assert_eq!(&ctx[4..8], &[0; 4]);
}
