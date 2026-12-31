// Transform coefficient syntax and scaling, H.265 7.3.8.11 and 8.6.3.
use super::{cabac::Cabac, context::*, params::*, transform::Block};
/// Scan positions packed as x + 4 * y or x + 8 * y, by scan and group size.
static ORDER: [[[u8; 16]; 3]; 1] = [[
    [0, 4, 1, 8, 5, 2, 12, 9, 6, 3, 13, 10, 7, 14, 11, 15],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15],
]];
static GROUPS: [[u8; 64]; 3] = [scan(2), scan(4), scan(8)];
const fn scan(n: usize) -> [u8; 64] {
    let mut v = [0; 64];
    let mut i = 0;
    let mut sum = 0;
    while sum < 2 * n - 1 {
        let mut x = 0;
        while x <= sum {
            if x < n && sum - x < n {
                v[i] = (x + 8 * (sum - x)) as u8;
                i += 1
            }
            x += 1
        }
        sum += 1
    }
    v
}
// 8x8 blocks also scan their four groups by rows or columns.
static PAIRS: [[u8; 4]; 3] = [[0, 8, 1, 9], [0, 1, 8, 9], [0, 8, 1, 9]];
/// Significance context by coded neighbour groups and position in the group.
static NEAR: [[u8; 16]; 4] = [
    [2, 1, 1, 0, 1, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
    [2, 2, 2, 2, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0],
    [2, 1, 0, 0, 2, 1, 0, 0, 2, 1, 0, 0, 2, 1, 0, 0],
    [2; 16],
];
static SMALL: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];
pub struct Coding<'a> {
    pub l: usize,
    pub c: usize,
    /// Zero diagonal, one horizontal and two vertical.
    pub scan: usize,
    pub inter: bool,
    pub lossless: bool,
    /// Intra direction, when one is defined.
    pub mode: usize,
    pub hide: bool,
    /// Largest block that may skip its transform.
    pub skip: Option<usize>,
    pub qp: i32,
    pub depth: usize,
    pub scaling: Option<&'a [u8]>,
    pub range: Range,
}
#[derive(Default)]
pub struct Outcome {
    pub skipped: bool,
    /// Accumulate the residual horizontally (false) or vertically (true).
    pub steps: Option<bool>,
    pub cols: usize,
    pub rows: usize,
}
const LEVELS: [i64; 6] = [40, 45, 51, 57, 64, 72];
fn prefix(r: &mut Cabac, base: usize, l: usize, chroma: bool) -> usize {
    let (offset, shift) = if chroma {
        (15, l - 2)
    } else {
        (3 * (l - 2) + ((l - 1) >> 2), (l + 1) >> 2)
    };
    let mut n = 0;
    while n < 2 * l - 1 && r.bin(base + offset + (n >> shift)) {
        n += 1
    }
    n
}
fn suffix(r: &mut Cabac, n: usize) -> usize {
    if n < 4 {
        return n;
    }
    let bits = n / 2 - 1;
    ((2 + n % 2) << bits) + r.raw(bits) as usize
}
fn remaining(r: &mut Cabac, rice: usize, limit: Option<usize>) -> i32 {
    let longest = limit.map_or(32, |range| 29 - range);
    let mut n = 0;
    while n < longest && r.bypass() {
        n += 1
    }
    if n <= 3 {
        return ((n << rice) + r.raw(rice) as usize) as i32;
    }
    let extra = n - 3;
    let bits = match limit {
        Some(range) if n == longest => range,
        _ => (extra + rice).min(32),
    };
    ((((1i64 << extra) + 2) << rice) + r.raw(bits) as i64).min(i32::MAX as i64) as i32
}

struct Significance {
    base: usize,
    same: bool,
    near: usize,
    group: usize,
    implied: bool,
    tail: Option<usize>,
}
struct Magnitudes {
    values: [i32; 16],
    big: Option<usize>,
    escape: bool,
}
impl Coding<'_> {
    /// Read one block into zeroed coefficients, scaled unless lossless.
    pub fn read(&self, r: &mut Cabac, out: &mut Block) -> Option<Outcome> {
        let l = self.l;
        let chroma = self.c > 0;
        let uv = chroma as usize;

        let mut o = self.transform_mode(r);
        let plain = o.skipped || self.lossless;
        let n = 1 << l;
        let hide = self.hide && !self.lossless && o.steps.is_none();

        let (groups, tail) = self.scan_order(r)?;
        let end = groups.len() - 1;
        let pattern = &ORDER[0][self.scan];
        // Scaling. The range extensions may widen the coefficients.
        let range = if self.range.extended {
            15.max(self.depth + 6)
        } else {
            15
        };
        let shift = self.depth + l + 10 - range;
        let level = LEVELS[self.qp as usize % 6] << (self.qp / 6);
        let matrix = self.scaling.filter(|_| !(o.skipped && l > 2));
        let flat = level * 16;
        let half = 1i64 << (shift - 1);
        let limit = 1i64 << range;

        let same = self.range.context && plain;
        let wide = self.range.extended.then_some(range);
        let kind = 2 * usize::from(!chroma) + plain as usize;

        let base = self.context_base();
        let mut flags = [0u8; 81];
        let mut one = 1usize;
        for k in (0..=end).rev() {
            let g = groups[k] as usize;
            let (gx, gy) = (g % 8, g / 8);
            let at = gy * 9 + gx;
            let near = (flags[at + 1] | flags[at + 9] << 1) as usize;
            let implied = k == 0 || k == end;
            if !implied && !r.bin(GROUP + 2 * uv + usize::from(near != 0)) {
                continue;
            }
            flags[at] = 1;

            let context = Significance {
                base,
                same,
                near,
                group: g,
                implied,
                tail: (k == end).then_some(tail),
            };
            let (list, count) = self.significant(r, context);
            if count == 0 {
                continue;
            }
            let set = if chroma {
                4
            } else if k > 0 {
                2
            } else {
                0
            } + usize::from(one == 0);

            let magnitudes = magnitudes(r, set, &mut one, count);
            let values = self.levels(r, magnitudes, &list[..count], hide, kind, wide);
            for (&v, &position) in values.iter().zip(&list[..count]) {
                let p = pattern[position as usize] as usize;
                let (x, y) = (4 * gx + p % 4, 4 * gy + p / 4);
                o.cols = o.cols.max(x + 1);
                o.rows = o.rows.max(y + 1);
                let index = y * n + x;
                out[index] = if self.lossless {
                    v
                } else {
                    let scale = matrix.map_or(flat, |m| level * m[index] as i64);
                    ((v as i64 * scale + half) >> shift).clamp(-limit, limit - 1) as i32
                }
            }
        }
        Some(o)
    }

    fn transform_mode(&self, r: &mut Cabac) -> Outcome {
        let l = self.l;
        let chroma = self.c > 0;
        let uv = chroma as usize;
        let mut o = Outcome {
            skipped: self.skip.is_some_and(|n| !self.lossless && l <= n) && r.bin(TSKIP + uv),
            ..Outcome::default()
        };
        let plain = o.skipped || self.lossless;
        let explicit = self.inter && self.range.explicit && plain && r.bin(RDPCM + uv);
        if explicit {
            o.steps = Some(r.bin(RDPCMDIR + uv))
        } else if !self.inter && self.range.implicit && plain && matches!(self.mode, 10 | 26) {
            o.steps = Some(self.mode == 26)
        }

        o
    }

    fn scan_order(&self, r: &mut Cabac) -> Option<(&'static [u8], usize)> {
        let l = self.l;
        let chroma = self.c > 0;
        let px = prefix(r, LASTX, l, chroma);
        let py = prefix(r, LASTY, l, chroma);
        let mut last = (suffix(r, px), 0);
        last.1 = suffix(r, py);
        if self.scan == 2 {
            last = (last.1, last.0)
        }
        let n = 1 << l;
        if last.0 >= n || last.1 >= n {
            return None;
        }
        let pattern = &ORDER[0][self.scan];
        let groups: &[u8] = match l {
            2 => &[0],
            3 => &PAIRS[self.scan],
            _ => &GROUPS[l - 3],
        };
        let target = (last.0 / 4 + last.1 / 4 * 8) as u8;
        let end = groups.iter().position(|&g| g == target)?;
        let target = (last.0 % 4 + last.1 % 4 * 4) as u8;
        let tail = pattern.iter().position(|&g| g == target)?;

        Some((&groups[..=end], tail))
    }

    fn context_base(&self) -> usize {
        let l = self.l;
        let chroma = self.c > 0;
        if chroma {
            SIG + 27 + if l == 3 { 9 } else { 12 }
        } else {
            SIG + if l == 3 {
                if self.scan == 0 { 9 } else { 15 }
            } else {
                21
            }
        }
    }

    fn significant(&self, r: &mut Cabac, context: Significance) -> ([u8; 16], usize) {
        let Significance {
            base,
            same,
            near,
            group: g,
            implied,
            tail,
        } = context;
        let pattern = &ORDER[0][self.scan];
        let l = self.l;
        let chroma = self.c > 0;
        let uv = chroma as usize;
        let mut list = [0u8; 16];
        let mut count = 0;
        let mut j = if let Some(tail) = tail {
            list[0] = tail as u8;
            count = 1;
            tail
        } else {
            16
        };
        let table = &NEAR[near];
        let offset = base + if g != 0 && !chroma { 3 } else { 0 };
        while j > 1 {
            j -= 1;
            let p = pattern[j] as usize;
            let context = if same {
                SIGSKIP + uv
            } else if l == 2 {
                SIG + 27 * uv + SMALL[p] as usize
            } else {
                offset + table[p] as usize
            };
            if r.bin(context) {
                list[count] = j as u8;
                count += 1
            }
        }
        if j == 1 {
            let context = if same {
                SIGSKIP + uv
            } else if g == 0 {
                SIG + 27 * uv
            } else {
                offset + 2
            };
            if !implied && count == 0 || r.bin(context) {
                list[count] = 0;
                count += 1
            }
        }

        (list, count)
    }
    fn levels(
        &self,
        r: &mut Cabac,
        magnitudes: Magnitudes,
        list: &[u8],
        hide: bool,
        kind: usize,
        wide: Option<usize>,
    ) -> [i32; 16] {
        let Magnitudes {
            mut values,
            big,
            escape,
        } = magnitudes;
        let count = list.len();
        let hidden = hide && list[0] - list[count - 1] > 3;
        let signed = count - hidden as usize;
        if self.range.align && escape {
            r.align()
        }
        let mut signs = r.raw(signed) << (32 - signed);
        let mut sum = 0;
        let history = self.range.rice.then_some(kind);
        let mut rice = history.map_or(0, |k| r.rice[k] as usize / 4);
        let mut first = true;

        for (i, value) in values.iter_mut().enumerate().take(count) {
            let mut v = *value;
            let threshold = if i >= 8 {
                1
            } else if big == Some(i) {
                3
            } else {
                2
            };
            if v == threshold {
                let extra = remaining(r, rice, wide);
                v = v.saturating_add(extra);
                if v > 3 << rice {
                    rice += 1;
                    if history.is_none() {
                        rice = rice.min(4)
                    }
                }

                if first && let Some(k) = history {
                    update_rice(&mut r.rice[k], extra);
                }
                first = false
            }
            sum ^= v;
            let negative = if i == signed {
                sum & 1 != 0
            } else {
                let s = signs >> 31 != 0;
                signs <<= 1;
                s
            };

            *value = if negative { -v } else { v };
        }
        values
    }
}
fn update_rice(stat: &mut u8, extra: i32) {
    if extra >= 3 << (*stat / 4) {
        *stat += 1
    } else if 2 * extra < 1 << (*stat / 4) && *stat > 0 {
        *stat -= 1
    }
}
fn magnitudes(r: &mut Cabac, set: usize, previous: &mut usize, count: usize) -> Magnitudes {
    let mut one = 1;
    let mut values = [1i32; 16];
    let mut big = None;
    let mut escape = count > 8;
    for (i, v) in values.iter_mut().enumerate().take(count.min(8)) {
        if r.bin(GT1 + 4 * set + one) {
            one = 0;
            *v = 2;
            if big.is_none() {
                big = Some(i)
            } else {
                escape = true
            }
        } else if one != 0 {
            one = (one + 1).min(3)
        }
    }
    if let Some(i) = big
        && r.bin(GT2 + set)
    {
        values[i] = 3;
        escape = true
    }

    *previous = one;
    Magnitudes {
        values,
        big,
        escape,
    }
}
#[test]
fn persistent_rice_updates_at_thresholds() {
    let mut stat = 0;
    update_rice(&mut stat, 0);
    assert_eq!(stat, 0);
    for _ in 0..4 {
        update_rice(&mut stat, 3);
    }
    assert_eq!(stat, 4);
    update_rice(&mut stat, 5);
    assert_eq!(stat, 4);
    update_rice(&mut stat, 0);
    assert_eq!(stat, 3);
}
#[test]
fn scans_cover_every_group() {
    for (i, v) in GROUPS.iter().enumerate() {
        let n = 2usize << i;
        assert_eq!(
            v[..n * n].to_vec(),
            diagonal(n)
                .into_iter()
                .map(|(x, y)| (x + 8 * y) as u8)
                .collect::<Vec<_>>()
        )
    }
    assert_eq!(
        ORDER[0][0].to_vec(),
        diagonal(4)
            .into_iter()
            .map(|(x, y)| (x + 4 * y) as u8)
            .collect::<Vec<_>>()
    );
}
