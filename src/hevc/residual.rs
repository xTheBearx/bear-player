// Transform coefficient syntax and scaling, H.265 7.3.8.11 and 8.6.3.
use super::{cabac::Cabac, context::*, params::*, transform::Block};
mod levels;
use levels::{Levels, magnitudes};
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
struct Significance {
    base: usize,
    same: bool,
    near: usize,
    group: usize,
    implied: bool,
    tail: Option<usize>,
}

impl Significance {
    fn context(&self, coding: &Coding, i: usize) -> usize {
        let chroma = coding.c > 0;
        let uv = chroma as usize;
        if self.same {
            return SIGSKIP + uv;
        }
        let offset = self.base + if self.group != 0 && !chroma { 3 } else { 0 };
        if i == 0 {
            return if self.group == 0 {
                SIG + 27 * uv
            } else {
                offset + 2
            };
        }
        let p = ORDER[0][coding.scan][i] as usize;
        if coding.l == 2 {
            SIG + 27 * uv + SMALL[p] as usize
        } else {
            offset + NEAR[self.near][p] as usize
        }
    }
}

struct Groups {
    flags: [u8; 81],
    base: usize,
    same: bool,
    uv: usize,
    end: usize,
    tail: usize,
}
impl Groups {
    fn context(&mut self, r: &mut Cabac, k: usize, g: usize) -> Option<Significance> {
        let (gx, gy) = (g % 8, g / 8);
        let at = gy * 9 + gx;
        let near = (self.flags[at + 1] | self.flags[at + 9] << 1) as usize;
        let implied = k == 0 || k == self.end;
        if !implied && !r.bin(GROUP + 2 * self.uv + usize::from(near != 0)) {
            return None;
        }
        self.flags[at] = 1;

        Some(Significance {
            base: self.base,
            same: self.same,
            near,
            group: g,
            implied,
            tail: (k == self.end).then_some(self.tail),
        })
    }
}
struct Scale<'a> {
    level: i64,
    matrix: Option<&'a [u8]>,
    shift: usize,
    range: usize,
    lossless: bool,
    n: usize,
    pattern: &'static [u8; 16],
}
impl Scale<'_> {
    fn write(&self, out: &mut Block, o: &mut Outcome, g: usize, (list, values): (&[u8], &[i32])) {
        let (gx, gy) = (g % 8, g / 8);
        for (&v, &position) in values.iter().zip(list) {
            let p = self.pattern[position as usize] as usize;
            let (x, y) = (4 * gx + p % 4, 4 * gy + p / 4);
            o.cols = o.cols.max(x + 1);
            o.rows = o.rows.max(y + 1);
            let index = y * self.n + x;
            out[index] = self.scale(v, index);
        }
    }
    fn scale(&self, v: i32, index: usize) -> i32 {
        if self.lossless {
            return v;
        }
        let factor = self.matrix.map_or(16, |m| m[index] as i64);
        let scale = self.level * factor;
        let half = 1i64 << (self.shift - 1);
        let limit = 1i64 << self.range;
        ((v as i64 * scale + half) >> self.shift).clamp(-limit, limit - 1) as i32
    }
}
impl Coding<'_> {
    /// Read one block into zeroed coefficients, scaled unless lossless.
    pub fn read(&self, r: &mut Cabac, out: &mut Block) -> Option<Outcome> {
        let mut o = self.transform_mode(r);
        let (groups, tail) = self.scan_order(r)?;

        let scale = self.scale(o.skipped);
        let levels = self.level_context(&o, scale.range);
        let mut state = self.groups(&o, groups.len() - 1, tail);
        let mut one = 1usize;
        for (k, &group) in groups.iter().enumerate().rev() {
            let g = group as usize;
            let Some(context) = state.context(r, k, g) else {
                continue;
            };
            let (list, count) = self.significant(r, context);
            if count == 0 {
                continue;
            }

            let set = self.magnitude_set(k, one);
            let magnitudes = magnitudes(r, set, &mut one, count);
            let list = &list[..count];
            let values = levels.read(r, magnitudes, list);
            scale.write(out, &mut o, g, (list, &values));
        }
        Some(o)
    }
    fn groups(&self, o: &Outcome, end: usize, tail: usize) -> Groups {
        Groups {
            flags: [0; 81],
            base: self.context_base(),
            same: self.range.context && (o.skipped || self.lossless),
            uv: usize::from(self.c > 0),
            end,
            tail,
        }
    }
    fn magnitude_set(&self, k: usize, one: usize) -> usize {
        (if self.c > 0 {
            4
        } else if k > 0 {
            2
        } else {
            0
        }) + usize::from(one == 0)
    }
    fn scale(&self, skipped: bool) -> Scale<'_> {
        let l = self.l;
        let pattern = &ORDER[0][self.scan];
        // Scaling. The range extensions may widen the coefficients.
        let range = if self.range.extended {
            15.max(self.depth + 6)
        } else {
            15
        };
        let shift = self.depth + l + 10 - range;
        let level = LEVELS[self.qp as usize % 6] << (self.qp / 6);
        let matrix = self.scaling.filter(|_| !(skipped && l > 2));

        Scale {
            level,
            matrix,
            shift,
            range,
            lossless: self.lossless,
            n: 1 << l,
            pattern,
        }
    }
    fn level_context(&self, o: &Outcome, range: usize) -> Levels {
        let chroma = self.c > 0;
        let plain = o.skipped || self.lossless;
        let hide = self.hide && !self.lossless && o.steps.is_none();
        let wide = self.range.extended.then_some(range);
        let kind = 2 * usize::from(!chroma) + plain as usize;
        Levels {
            hide,
            wide,
            history: self.range.rice.then_some(kind),
            align: self.range.align,
        }
    }
    fn implicit_steps(&self, plain: bool) -> bool {
        !self.inter && self.range.implicit && plain && matches!(self.mode, 10 | 26)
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
        } else if self.implicit_steps(plain) {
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
        let mut list = [0u8; 16];
        let mut count = 0;
        let mut j = if let Some(tail) = context.tail {
            list[0] = tail as u8;
            count = 1;
            tail
        } else {
            16
        };
        while j > 1 {
            j -= 1;
            if r.bin(context.context(self, j)) {
                list[count] = j as u8;
                count += 1
            }
        }
        if j == 1 && (!context.implied && count == 0 || r.bin(context.context(self, 0))) {
            list[count] = 0;
            count += 1
        }

        (list, count)
    }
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

#[test]
fn scale_respects_signed_bounds_and_lossless_bypass() {
    let mut s = Scale {
        level: 2,
        matrix: None,
        shift: 1,
        range: 15,
        lossless: false,
        n: 4,
        pattern: &ORDER[0][0],
    };
    assert_eq!(s.scale(2048, 0), 32767);
    assert_eq!(s.scale(-2049, 0), -32768);
    s.lossless = true;
    assert_eq!(s.scale(-40000, 0), -40000);
}
