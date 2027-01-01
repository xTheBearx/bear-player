// Filter banks of the core. The lossless extension corrects the output of
// this exact arithmetic, so every rounding and limit matters: the reference
// decoder works with 24 bit samples and rounds after each step.
use super::tables::{TABLES, Tables};
/// Rounded division by a power of two.
#[inline]
pub fn round(v: i64, bits: u32) -> i32 {
    ((v + (1 << bits >> 1)) >> bits) as i32
}
#[inline]
pub fn mul(a: i32, b: i32, bits: u32) -> i32 {
    round(a as i64 * b as i64, bits)
}
/// Limit to 24 bits.
#[inline]
pub fn clip(v: i32) -> i32 {
    v.clamp(-(1 << 23), (1 << 23) - 1)
}
// Butterflies of the cosine transforms: reciprocals of cosines, in the second
// half negative because of the order of the difference.
const EVEN16: [i32; 16] = [
    4199362, 4240198, 4323885, 4454708, 4639772, 4890013, 5221943, 5660703, -6245623, -7040975,
    -8158494, -9809974, -12450076, -17261920, -28585092, -85479984,
];
const EVEN32: [i32; 32] = [
    4195568, 4205700, 4226086, 4256977, 4298755, 4351949, 4417251, 4495537, 4587901, 4695690,
    4820557, 4964534, 5130115, 5320382, 5539164, 5791261, -6082752, -6421430, -6817439, -7284203,
    -7839855, -8509474, -9328732, -10350140, -11654242, -13371208, -15725922, -19143224, -24533560,
    -34264200, -57015280, -170908480,
];
const ODD16: [i32; 8] = [
    4214598, 4383036, 4755871, 5425934, 6611520, 8897610, 14448934, 42791536,
];
const LAST32: [i32; 32] = [
    1048892, 1051425, 1056522, 1064244, 1074689, 1087987, 1104313, 1123884, 1146975, 1173922,
    1205139, 1241133, 1282529, 1330095, 1384791, 1447815, -1520688, -1605358, -1704360, -1821051,
    -1959964, -2127368, -2332183, -2587535, -2913561, -3342802, -3931480, -4785806, -6133390,
    -8566050, -14253820, -42727120,
];
const LAST64: [i32; 64] = [
    741511, 741958, 742853, 744199, 746001, 748262, 750992, 754197, 757888, 762077, 766777, 772003,
    777772, 784105, 791021, 798546, 806707, 815532, 825054, 835311, 846342, 858193, 870912, 884554,
    899181, 914860, 931667, 949686, 969011, 989747, 1012012, 1035941, -1061684, -1089412, -1119320,
    -1151629, -1186595, -1224511, -1265719, -1310613, -1359657, -1413400, -1472490, -1537703,
    -1609974, -1690442, -1780506, -1881904, -1996824, -2128058, -2279225, -2455101, -2662128,
    -2909200, -3208956, -3579983, -4050785, -4667404, -5509372, -6726913, -8641940, -12091426,
    -20144284, -60420720,
];
/// Cosines of odd multiples of 1/32 and of multiples of 1/16 of a half turn.
static KERNELS: std::sync::LazyLock<[[[i32; 8]; 8]; 2]> = std::sync::LazyLock::new(|| {
    let cosine =
        |n: usize| ((n as f64 * std::f64::consts::PI / 32.).cos() * (1 << 23) as f64).round();
    let table = |step: fn(usize) -> usize| {
        std::array::from_fn(|i| std::array::from_fn(|k| cosine((2 * i + 1) * step(k)) as i32))
    };
    [table(|k| 2 * k + 1), table(|k| 2 * k)]
});
fn limit(v: &mut [i32]) {
    for v in v {
        *v = clip(*v)
    }
}
/// Join two halves of an even part.
fn even(table: &[i32], x: &[i32], y: &mut [i32]) {
    let h = x.len() / 2;
    for i in 0..h {
        y[i] = mul(table[i], x[i] + x[h + i], 23);
        y[h + i] = mul(table[h + i], x[h - 1 - i] - x[2 * h - 1 - i], 23)
    }
}
fn odd(table: &[i32], x: &[i32], y: &mut [i32]) {
    let h = x.len() / 2;
    for i in 0..h {
        let v = mul(table[i].abs(), x[h + i], 23);
        y[i] = x[i] + v;
        y[2 * h - 1 - i] = x[i] - v
    }
}
fn headroom(x: &mut [i32]) -> u32 {
    // Loud lines give up two bits.
    let sum: u32 = x.iter().map(|v| v.unsigned_abs()).sum();
    let shift = if sum > 1 << 22 { 2 } else { 0 };
    if shift > 0 {
        for v in x {
            *v = (*v + 2) >> shift
        }
    }
    shift
}

fn split_block(x: &[i32], y: &mut [i32], first: bool) {
    let h = x.len() / 2;
    let (a, b) = y.split_at_mut(h);
    for i in 0..h {
        // Only the first part goes on as an even one.
        let before = if i > 0 { x[2 * i - 1] } else { 0 };
        (a[i], b[i]) = if first {
            (x[2 * i] + x[2 * i + 1], before + x[2 * i])
        } else {
            (x[2 * i], before + x[2 * i + 1])
        }
    }
}

fn split_lines<const N: usize>(x: &mut [i32; N], y: &mut [i32; N]) {
    let mut size = N;
    while size > 8 {
        let h = size / 2;
        for (k, (x, y)) in x.chunks(size).zip(y.chunks_mut(size)).enumerate() {
            split_block(x, y, k == 0);
        }
        limit(y);
        std::mem::swap(x, y);
        size = h
    }
}

fn merge_lines<const N: usize>(x: &mut [i32; N], y: &mut [i32; N]) {
    let mut size = 8;
    while size * 2 < N {
        size *= 2;
        let (first, second): (&[i32], &[i32]) = if size == 16 {
            (&EVEN16, &ODD16)
        } else {
            (&EVEN32, &EVEN16)
        };
        for (k, (x, y)) in x.chunks(size).zip(y.chunks_mut(size)).enumerate() {
            if k == 0 {
                even(first, x, y)
            } else {
                odd(second, x, y)
            }
        }
        limit(y);
        std::mem::swap(x, y);
    }
}

/// Half of an inverse modified cosine transform of 32 or 64 lines.
fn transform<const N: usize>(input: &[i32; N], out: &mut [i32], bounded: bool) {
    let mut x = *input;
    let mut y = [0; N];
    let shift = headroom(&mut x);
    split_lines(&mut x, &mut y);
    for (k, (x, y)) in x.chunks(8).zip(y.chunks_mut(8)).enumerate() {
        for (row, y) in KERNELS[k.min(1)].iter().zip(y) {
            let sum = row.iter().zip(x).map(|(&a, &b)| a as i64 * b as i64).sum();
            *y = round(sum, 23)
        }
    }
    limit(&mut y);
    std::mem::swap(&mut x, &mut y);
    merge_lines(&mut x, &mut y);
    even(if N == 32 { &LAST32 } else { &LAST64 }, &x, &mut y);
    let bound = |v: i32| if bounded { clip(v) } else { v };
    for v in &mut y {
        *v = bound(*v << shift)
    }
    for i in 0..N / 2 {
        let (a, b) = (y[i], y[N - 1 - i]);
        out[i] = bound(a - b);
        out[N / 2 + i] = bound(a + b)
    }
}
/// Memory of the synthesis filter of a channel.
#[derive(Clone)]
pub struct Synthesis {
    history: Vec<i32>,
    offset: usize,
    rest: [i32; 64],
}
impl Default for Synthesis {
    fn default() -> Self {
        Self {
            history: vec![0; 1024],
            offset: 0,
            rest: [0; 64],
        }
    }
}
impl Synthesis {
    /// One sample from each of `N` bands make `N` output samples. Only the
    /// lossless extension needs the limits of the reference decoder.
    pub fn step<const N: usize>(
        &mut self,
        window: &[i32],
        input: &[i32; N],
        out: &mut [i32],
        bounded: bool,
    ) {
        let bits = if N == 32 { 21 } else { 20 };
        let whole = 16 * N;
        transform(input, &mut self.history[self.offset..][..N], bounded);
        let mut sums = [[0i64; 64]; 2];
        for (i, v) in self.rest[..N].iter().enumerate() {
            sums[0][i] = (*v as i64) << bits
        }
        self.window::<N>(window, &mut sums);
        for i in 0..N {
            let v = round(sums[0][i], bits);
            out[i] = if bounded { clip(v) } else { v };
            self.rest[i] = round(sums[1][i], bits)
        }
        self.offset = (self.offset + whole - N) % whole
    }

    fn window<const N: usize>(&self, window: &[i32], sums: &mut [[i64; 64]; 2]) {
        let whole = 16 * N;
        let h = N / 2;
        for (k, w) in window.as_chunks::<N>().0.iter().enumerate() {
            // Two halves of each second block, one of them reversed.
            let at = (self.offset + k / 2 * 2 * N) % whole;
            let part = &self.history[at..at + N];
            let sum = &mut sums[k % 2];
            for i in 0..h {
                let (a, b) = if k % 2 == 0 {
                    (part[i], part[h - 1 - i])
                } else {
                    (part[h + i], part[N - 1 - i])
                };
                sum[i] += w[i] as i64 * a as i64;
                sum[h + i] += w[h + i] as i64 * b as i64
            }
        }
    }
}
/// Raise the rate of the low frequency channel by 64, or by 128 when `half`.
/// `input` begins with eight older samples.
pub fn low(input: &[i32], half: bool, out: &mut [i32]) {
    let Tables { low, .. } = &*TABLES;
    let table = &low[half as usize];
    let taps = if half { 4 } else { 8 };
    let h = if half { 64 } else { 32 };
    for (n, out) in out.chunks_exact_mut(2 * h).enumerate() {
        let recent = &input[8 + n + 1 - taps..8 + n + 1];
        for i in 0..h {
            let (mut a, mut b) = (0i64, 0i64);
            for (k, &v) in recent.iter().rev().enumerate() {
                a += table[i * taps + k] as i64 * v as i64;
                b += table[255 - i * taps - k] as i64 * v as i64
            }
            out[i] = clip(round(a, 23));
            out[h + i] = clip(round(b, 23))
        }
    }
}
/// Double the rate of the low frequency channel once more.
pub fn double(input: &[i32], last: &mut i32, out: &mut [i32]) {
    for (&v, out) in input.iter().zip(out.as_chunks_mut::<2>().0.iter_mut()) {
        let (new, old) = (v as i64, *last as i64);
        out[0] = clip(round(2097471 * new + 6291137 * old, 23));
        out[1] = clip(round(6291137 * new + 2097471 * old, 23));
        *last = v
    }
}

#[test]
fn transform_gives_up_two_bits_only_above_the_threshold() {
    let mut below = [(1 << 22) - 1, -1];
    assert_eq!(headroom(&mut below), 0);
    assert_eq!(below, [(1 << 22) - 1, -1]);
    let mut above = [(1 << 22) - 1, -2];
    assert_eq!(headroom(&mut above), 2);
    assert_eq!(above, [1 << 20, 0]);
}
