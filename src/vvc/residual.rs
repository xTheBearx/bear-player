// Transform coefficient levels, H.266 7.3.11.11 and 9.3.4.2.6 to 9.3.4.2.10.
use super::{aps::scan, cabac::*, context::*};
/// Choices of a slice and block that change how levels are coded.
#[derive(Clone, Copy, Default, Debug)]
pub struct Coding {
    pub chroma: bool,
    pub dependent: bool,
    pub hide: bool,
    /// Only a sixteenth of long sides can have coefficients.
    pub short: bool,
    pub reverse: bool,
    pub delta: bool,
    /// Parameters of the range extensions.
    pub extended: bool,
    pub base: u32,
    /// Fixed parameter for blocks without a transform.
    pub rice: usize,
}
/// Extent of the levels of a block, and where the last one was.
#[derive(Clone, Copy, Default, Debug)]
pub struct Extent {
    pub w: usize,
    pub h: usize,
    /// The secondary transform makes the levels of this block, as far as
    /// their positions tell.
    pub secondary: bool,
    /// There is more than the first coefficient.
    pub more: bool,
    /// The same within the only sub-block that the secondary transform has.
    pub late: bool,
    /// Levels only where separable transforms may be selected.
    pub inside: bool,
}
fn split(w: usize, h: usize) -> (usize, usize) {
    let side = if w.min(h) < 2 { 1 } else { 2 };
    if w + h <= 3 {
        (side, side)
    } else if w < 2 {
        (w, 4 - w)
    } else if h < 2 {
        (4 - h, h)
    } else {
        (side, side)
    }
}
fn prefix(c: &mut Cabac, base: usize, (log, most): (usize, usize), chroma: bool) -> usize {
    let (offset, shift) = if chroma {
        (20, ((1 << log) >> 3).min(2))
    } else {
        ([0, 0, 3, 6, 10, 15][log - 1], (log + 1) >> 2)
    };
    c.unary(2 * most - 1, |i| base + offset + (i >> shift))
}
fn suffix(c: &mut Cabac, v: usize) -> usize {
    if v < 4 {
        return v;
    }
    let n = (v >> 1) - 1;
    ((2 + (v & 1)) << n) + c.raw(n) as usize
}
#[inline]
fn remainder(c: &mut Cabac, rice: usize) -> u32 {
    let n = c.count(6);
    if n < 6 {
        ((n as u32) << rice) + c.raw(rice)
    } else {
        (6 << rice) + c.limited(rice + 1, 11, 15)
    }
}
/// Neighbours already decoded: count in three bits, sum of the first pass in
/// five and what later passes add.
const ONE: u32 = 1;
const PASS: u32 = 8;
const MORE: u32 = 256;
const SIDE: usize = 34;
struct Sums {
    cells: [u32; SIDE * SIDE],
    stride: usize,
}
impl Sums {
    #[inline(always)]
    fn push(&mut self, at: usize, v: u32) {
        let s = self.stride;
        self.cells[at - 1] += v;
        self.cells[at - 2] += v;
        self.cells[at - s - 1] += v;
        self.cells[at - s] += v;
        self.cells[at - 2 * s] += v
    }
}
const NEXT: [[u8; 2]; 4] = [[0, 2], [2, 0], [1, 3], [3, 1]];
/// Rice parameter from the sum of neighbours.
#[inline(always)]
fn rice(sum: u32, base: u32, extended: bool) -> usize {
    let shift = match sum {
        _ if !extended => 0,
        0..32 => 0,
        32..128 => 2,
        128..512 => 4,
        512..2048 => 6,
        _ => 8,
    };
    shift
        + match (sum >> shift).saturating_sub(5 * base) {
            0..7 => 0,
            7..14 => 1,
            14..28 => 2,
            _ => 3,
        }
}
/// What the range extensions put beside the block instead of zeros.
fn beside(history: u32, (x, y): (usize, usize), (w, h): (usize, usize)) -> u32 {
    let right = match w - 1 - x {
        0 => 2,
        n => (n == 1) as u32 + (y + 1 == h) as u32,
    };
    let below = (h - 1 - y < 2) as u32;
    history * (right + below)
}
mod plain;
pub use plain::plain;

/// State shared across all sub-blocks of a transformed block.
struct Block<'a> {
    k: Coding,
    inner: &'static [[u8; 2]; 64],
    sums: Sums,
    left: usize,
    state: usize,
    size: (usize, usize),
    old: u32,
    history: Option<&'a mut u32>,
}
/// Non-zero positions in reverse scan order, with the state before each.
#[derive(Default)]
struct Part {
    ox: usize,
    oy: usize,
    corner: usize,
    list: [(u8, u32, bool); 16],
    n: usize,
    escapes: u32,
}

fn last_position(
    c: &mut Cabac,
    (lw, lh): (usize, usize),
    k: Coding,
) -> ((usize, usize), [usize; 2]) {
    let (mut zw, mut zh) = (lw.min(5), lh.min(5));
    if k.short && !k.chroma {
        if lw == 5 && lh < 6 {
            zw = 4
        }
        if lh == 5 && lw < 6 {
            zh = 4
        }
    }
    let mut last = [0; 2];
    if lw > 0 {
        last[0] = prefix(c, LAST_X, (lw, zw), k.chroma)
    }
    if lh > 0 {
        last[1] = prefix(c, LAST_Y, (lh, zh), k.chroma)
    }
    last = last.map(|v| suffix(c, v));
    if k.reverse {
        last = [(1 << zw) - 1 - last[0], (1 << zh) - 1 - last[1]]
    }
    ((zw, zh), last)
}

struct Layout {
    grid: &'static [[u8; 2]; 64],
    logs: (usize, usize),
    last_part: usize,
    last_pos: usize,
}
impl Layout {
    fn locate((zw, zh): (usize, usize), last: [usize; 2]) -> Self {
        let (sw, sh) = split(zw, zh);
        let grid = scan(zw - sw, zh - sh);
        let inner = scan(sw, sh);
        let find = |list: &[[u8; 2]; 64], x: usize, y: usize| {
            let want = [x as u8, y as u8];
            list.iter().position(|v| *v == want).unwrap_or(0)
        };
        let last_part = find(grid, last[0] >> sw, last[1] >> sh);
        let last_pos = find(inner, last[0] & ((1 << sw) - 1), last[1] & ((1 << sh) - 1));
        Self {
            grid,
            logs: (sw, sh),
            last_part,
            last_pos,
        }
    }
    fn extent(&self, (zw, zh): (usize, usize)) -> Extent {
        let (last_part, last_pos) = (self.last_part, self.last_pos);
        Extent {
            more: last_part > 0 || last_pos > 0,
            late: last_part == 0 && last_pos > 0 && zw >= 2 && zh >= 2,
            inside: true,
            secondary: !(last_part > 0 && zw >= 2 && zh >= 2
                || last_pos > 7 && zw == zh && (2..=3).contains(&zw)),
            ..Default::default()
        }
    }
}
/// Decode the levels of one block into `out`, which holds zeros. `history`
/// is the persistent state of the range extensions.
pub fn levels(
    c: &mut Cabac,
    (lw, lh): (usize, usize),
    (k, history): (Coding, Option<&mut u32>),
    out: &mut [i32],
) -> Extent {
    let ((zw, zh), last) = last_position(c, (lw, lh), k);
    let layout = Layout::locate((zw, zh), last);
    let inner = scan(layout.logs.0, layout.logs.1);
    let stride = (1 << zw) + 2;
    let mut block = Block {
        k,
        inner,
        left: (7usize << (zw + zh)) >> 2,
        sums: Sums {
            cells: [0; SIDE * SIDE],
            stride,
        },
        state: 0,
        size: (1 << lw, 1 << lh),
        old: history.as_deref().map_or(0, |v| 1 << *v),
        history,
    };
    block.parts(c, &layout, layout.extent((zw, zh)), out)
}
impl Block<'_> {
    fn parts(
        &mut self,
        c: &mut Cabac,
        layout: &Layout,
        mut found: Extent,
        out: &mut [i32],
    ) -> Extent {
        let (sw, sh) = layout.logs;
        let (last_part, last_pos) = (layout.last_part, layout.last_pos);
        let count = 1usize << (sw + sh);
        let mut coded = [[false; 17]; 17];
        for i in (0..=last_part).rev() {
            let [px, py] = layout.grid[i].map(usize::from);
            let infer = i < last_part && i > 0;
            let near = || coded[py][px + 1] || coded[py + 1][px];
            if infer && !c.bin(CODED_SUB + if self.k.chroma { 2 } else { 0 } + near() as usize) {
                // An even number of zeros returns to the same state.
                continue;
            }
            coded[py][px] = true;
            let start = if i == last_part { last_pos } else { count - 1 };
            let part = self.sub_block(&mut found, (px, py), layout.logs);
            self.decode(c, part, (start, i == last_part, infer), out);
        }
        found
    }
    fn sub_block(
        &self,
        found: &mut Extent,
        (px, py): (usize, usize),
        (sw, sh): (usize, usize),
    ) -> Part {
        found.inside &= px <= 3 && py <= 3 || self.k.chroma;
        let (ox, oy) = (px << sw, py << sh);
        found.w = found.w.max(ox + (1 << sw));
        found.h = found.h.max(oy + (1 << sh));
        let corner = (oy + 2) * self.sums.stride + ox + 2;
        Part {
            ox,
            oy,
            corner,
            ..Part::default()
        }
    }
    fn decode(
        &mut self,
        c: &mut Cabac,
        mut part: Part,
        (start, last, infer): (usize, bool, bool),
        out: &mut [i32],
    ) {
        let lw = self.size.0.ilog2() as usize;
        let pos = self.first(c, &mut part, start, (last, infer));
        self.escapes(c, &mut part);
        self.bypass(c, &mut part, pos);
        if part.n != 0 {
            self.signs(c, &part, lw, out)
        }
    }
    fn first(
        &mut self,
        c: &mut Cabac,
        part: &mut Part,
        start: usize,
        (last, mut infer): (bool, bool),
    ) -> isize {
        let mut pos = start as isize;
        while pos >= 0 && self.left >= 4 {
            let [x, y] = self.inner[pos as usize].map(usize::from);
            let at = part.corner + y * self.sums.stride + x;
            let near = self.sums.cells[at];
            let d = part.ox + part.oy + x + y;
            let sum = near >> 3 & 31;
            let is_last = last && pos as usize == start;
            let significant = self.present(c, (is_last, pos), &mut infer, (sum, d));
            let mut v = 0;
            if significant {
                v = self.magnitude(c, part, is_last, (near, d));
                self.sums.push(at, ONE + PASS * v);
                part.list[part.n] = (pos as u8, v, self.state > 1);
                part.n += 1
            }
            self.advance(v);
            pos -= 1
        }
        pos
    }

    fn present(
        &mut self,
        c: &mut Cabac,
        (last, pos): (bool, isize),
        infer: &mut bool,
        (sum, d): (u32, usize),
    ) -> bool {
        if last || pos == 0 && *infer {
            return true;
        }
        let v = self.significant(c, sum, d);
        *infer &= !v;
        v
    }
    fn advance(&mut self, v: u32) {
        if self.k.dependent {
            self.state = NEXT[self.state][(v & 1) as usize] as usize
        }
    }
    fn significant(&mut self, c: &mut Cabac, sum: u32, d: usize) -> bool {
        let (first, groups) = if self.k.chroma { (36, 8) } else { (0, 12) };
        let ring = match (d, self.k.chroma) {
            (0..2, false) => 8,
            (2..5, false) | (0..2, true) => 4,
            _ => 0,
        };
        let q = self.state.saturating_sub(1);
        self.left -= 1;
        c.bin(SIGNIFICANT + first + groups * q + ((sum as usize + 1) >> 1).min(3) + ring)
    }
    fn magnitude_context(&self, is_last: bool, near: u32, d: usize) -> usize {
        let sum = near >> 3 & 31;
        if is_last {
            if self.k.chroma { 21 } else { 0 }
        } else {
            let more = (sum - (near & 7)).min(4) as usize;
            more + match (d, self.k.chroma) {
                (0, false) => 16,
                (1..3, false) => 11,
                (3..10, false) => 6,
                (_, false) => 1,
                (0, true) => 27,
                _ => 22,
            }
        }
    }
    fn magnitude(
        &mut self,
        c: &mut Cabac,
        part: &mut Part,
        is_last: bool,
        (near, d): (u32, usize),
    ) -> u32 {
        let context = self.magnitude_context(is_last, near, d);
        let mut v = 1;
        self.left -= 1;
        if c.bin(GREATER + context) {
            self.left -= 2;
            v += 1 + c.bin(PARITY + context) as u32;
            if c.bin(GREATER + 32 + context) {
                v += 2;
                part.escapes |= 1 << part.n
            }
        }
        v
    }
    /// Only the first non-zero remainder contributes to the next block.
    fn learn(&mut self, value: u32, extra: u32) {
        if value > 0
            && let Some(h) = self.history.take()
        {
            *h = (*h + value.ilog2() + extra) >> 1
        }
    }
    fn escapes(&mut self, c: &mut Cabac, part: &mut Part) {
        while part.escapes != 0 {
            let e = part.escapes.trailing_zeros() as usize;
            part.escapes &= part.escapes - 1;
            let [x, y] = self.inner[part.list[e].0 as usize].map(usize::from);
            let at = part.corner + y * self.sums.stride + x;
            let near = self.sums.cells[at];
            let mut sum = (near >> 3 & 31) + (near >> 8);
            if self.old > 0 {
                sum += beside(self.old, (part.ox + x, part.oy + y), self.size)
            }
            let more = remainder(c, rice(sum, self.k.base, self.k.extended));
            self.learn(more, 2);
            part.list[e].1 += 2 * more;
            self.sums.push(at, MORE * (2 * more).min(0xffff))
        }
    }
    fn bypass(&mut self, c: &mut Cabac, part: &mut Part, mut pos: isize) {
        while pos >= 0 {
            let [x, y] = self.inner[pos as usize].map(usize::from);
            let at = part.corner + y * self.sums.stride + x;
            let near = self.sums.cells[at];
            let mut sum = (near >> 3 & 31) + (near >> 8);
            if self.old > 0 {
                sum += beside(self.old, (part.ox + x, part.oy + y), self.size)
            }
            let r = rice(sum, 0, self.k.extended);
            let zero = (if self.state < 2 { 1 } else { 2 }) << r;
            let code = remainder(c, r);
            self.learn(code, 0);
            let v = match code {
                _ if code == zero => 0,
                _ if code < zero => code + 1,
                _ => code,
            };
            if v > 0 {
                self.sums.push(at, MORE * v.min(0xffff));
                part.list[part.n] = (pos as u8, v, self.state > 1);
                part.n += 1
            }
            self.advance(v);
            pos -= 1
        }
    }
    fn signs(&self, c: &mut Cabac, part: &Part, lw: usize, out: &mut [i32]) {
        let hidden = self.k.hide && part.list[0].0 - part.list[part.n - 1].0 > 3;
        let signs = part.n - hidden as usize;
        let mut bits = c.raw(signs) << (32 - signs.max(1));
        if signs == 0 {
            bits = 0
        }
        if hidden && part.list[..part.n].iter().map(|v| v.1 & 1).sum::<u32>() & 1 == 1 {
            bits |= 1 << (31 - signs)
        }
        for &(pos, v, odd) in &part.list[..part.n] {
            let [x, y] = self.inner[pos as usize].map(usize::from);
            let v = v as i32;
            let v = if self.k.dependent {
                2 * v - odd as i32
            } else {
                v
            };
            // The highest bit is the sign of this level.
            let v = if (bits as i32) < 0 { -v } else { v };
            out[((part.oy + y) << lw) + part.ox + x] = v.clamp(-32768, 32767);
            bits <<= 1
        }
    }
}

#[test]
fn last_coefficient_bounds_secondary_transform() {
    let first = Layout::locate((3, 3), [0, 0]);
    let dc = first.extent((3, 3));
    assert!(dc.secondary && !dc.more && !dc.late);
    let late = Layout::locate((3, 3), [3, 3]).extent((3, 3));
    assert!(late.more && late.late && !late.secondary);
    let outside = Layout::locate((3, 3), [4, 0]).extent((3, 3));
    assert!(outside.more && !outside.late && !outside.secondary);
}
