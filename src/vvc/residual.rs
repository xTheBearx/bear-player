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
    /// Block without a transform.
    pub skip: bool,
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
fn prefix(c: &mut Cabac, base: usize, log: usize, most: usize, chroma: bool) -> usize {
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
/// Decode the levels of one block into `out`, which holds zeros. `history`
/// is the persistent state of the range extensions.
pub fn levels(
    c: &mut Cabac,
    (lw, lh): (usize, usize),
    k: Coding,
    mut history: Option<&mut u32>,
    out: &mut [i32],
) -> Extent {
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
        last[0] = prefix(c, LAST_X, lw, zw, k.chroma)
    }
    if lh > 0 {
        last[1] = prefix(c, LAST_Y, lh, zh, k.chroma)
    }
    last = last.map(|v| suffix(c, v));
    if k.reverse {
        last = [(1 << zw) - 1 - last[0], (1 << zh) - 1 - last[1]]
    }
    let (sw, sh) = split(zw, zh);
    let grid = scan(zw - sw, zh - sh);
    let inner = scan(sw, sh);
    let find = |list: &[[u8; 2]; 64], x: usize, y: usize| {
        let want = [x as u8, y as u8];
        list.iter().position(|v| *v == want).unwrap_or(0)
    };
    let last_part = find(grid, last[0] >> sw, last[1] >> sh);
    let last_pos = find(inner, last[0] & ((1 << sw) - 1), last[1] & ((1 << sh) - 1));
    let count = 1usize << (sw + sh);
    let mut found = Extent {
        more: last_part > 0 || last_pos > 0,
        late: last_part == 0 && last_pos > 0 && zw >= 2 && zh >= 2,
        inside: true,
        secondary: !(last_part > 0 && zw >= 2 && zh >= 2
            || last_pos > 7 && zw == zh && (2..=3).contains(&zw)),
        ..Default::default()
    };
    let mut left = (7usize << (zw + zh)) >> 2;
    let stride = (1 << zw) + 2;
    let mut sums = Sums {
        cells: [0; SIDE * SIDE],
        stride,
    };
    // Contexts depend on the state, and on the distance from the corner.
    let (first, groups) = if k.chroma { (36, 8) } else { (0, 12) };
    let mut state = 0usize;
    let mut coded = [[false; 17]; 17];
    let old = history.as_deref().map_or(0, |v| 1 << *v);
    let mut learn = history.is_some();
    let size = (1 << lw, 1 << lh);
    for i in (0..=last_part).rev() {
        let [px, py] = grid[i].map(usize::from);
        let mut infer = false;
        if i < last_part && i > 0 {
            let near = (coded[py][px + 1] || coded[py + 1][px]) as usize;
            if !c.bin(CODED_SUB + if k.chroma { 2 } else { 0 } + near) {
                // An even number of zeros returns to the same state.
                continue;
            }
            infer = true
        }
        coded[py][px] = true;
        found.inside &= px <= 3 && py <= 3 || k.chroma;
        let (ox, oy) = (px << sw, py << sh);
        found.w = found.w.max(ox + (1 << sw));
        found.h = found.h.max(oy + (1 << sh));
        let corner = (oy + 2) * stride + ox + 2;
        let start = if i == last_part { last_pos } else { count - 1 };
        // Position, level and state of what is not zero, last first.
        let mut list = [(0u8, 0u32, false); 16];
        let mut n = 0;
        let mut escapes = 0u32;
        let mut pos = start as isize;
        while pos >= 0 && left >= 4 {
            let [x, y] = inner[pos as usize].map(usize::from);
            let at = corner + y * stride + x;
            let near = sums.cells[at];
            let d = ox + oy + x + y;
            let sum = near >> 3 & 31;
            let is_last = i == last_part && pos as usize == last_pos;
            let significant = if is_last {
                true
            } else if pos > 0 || !infer {
                let ring = match (d, k.chroma) {
                    (0..2, false) => 8,
                    (2..5, false) | (0..2, true) => 4,
                    _ => 0,
                };
                let q = state.saturating_sub(1);
                left -= 1;
                let v = c.bin(
                    SIGNIFICANT + first + groups * q + ((sum as usize + 1) >> 1).min(3) + ring,
                );
                infer &= !v;
                v
            } else {
                true
            };
            let mut v = 0;
            if significant {
                let context = if is_last {
                    if k.chroma { 21 } else { 0 }
                } else {
                    let more = (sum - (near & 7)).min(4) as usize;
                    more + match (d, k.chroma) {
                        (0, false) => 16,
                        (1..3, false) => 11,
                        (3..10, false) => 6,
                        (_, false) => 1,
                        (0, true) => 27,
                        _ => 22,
                    }
                };
                v = 1;
                left -= 1;
                if c.bin(GREATER + context) {
                    left -= 2;
                    v += 1 + c.bin(PARITY + context) as u32;
                    if c.bin(GREATER + 32 + context) {
                        v += 2;
                        escapes |= 1 << n
                    }
                }
                sums.push(at, ONE + PASS * v);
                list[n] = (pos as u8, v, state > 1);
                n += 1
            }
            if k.dependent {
                state = NEXT[state][(v & 1) as usize] as usize
            }
            pos -= 1
        }
        while escapes != 0 {
            let e = escapes.trailing_zeros() as usize;
            escapes &= escapes - 1;
            let [x, y] = inner[list[e].0 as usize].map(usize::from);
            let at = corner + y * stride + x;
            let near = sums.cells[at];
            let mut sum = (near >> 3 & 31) + (near >> 8);
            if old > 0 {
                sum += beside(old, (ox + x, oy + y), size)
            }
            let more = remainder(c, rice(sum, k.base, k.extended));
            if learn && more > 0 {
                learn = false;
                if let Some(h) = &mut history {
                    **h = (**h + more.ilog2() + 2) >> 1
                }
            }
            list[e].1 += 2 * more;
            sums.push(at, MORE * (2 * more).min(0xffff))
        }
        while pos >= 0 {
            let [x, y] = inner[pos as usize].map(usize::from);
            let at = corner + y * stride + x;
            let near = sums.cells[at];
            let mut sum = (near >> 3 & 31) + (near >> 8);
            if old > 0 {
                sum += beside(old, (ox + x, oy + y), size)
            }
            let r = rice(sum, 0, k.extended);
            let zero = (if state < 2 { 1 } else { 2 }) << r;
            let code = remainder(c, r);
            if learn && code > 0 {
                learn = false;
                if let Some(h) = &mut history {
                    **h = (**h + code.ilog2()) >> 1
                }
            }
            let v = match code {
                _ if code == zero => 0,
                _ if code < zero => code + 1,
                _ => code,
            };
            if v > 0 {
                sums.push(at, MORE * v.min(0xffff));
                list[n] = (pos as u8, v, state > 1);
                n += 1
            }
            if k.dependent {
                state = NEXT[state][(v & 1) as usize] as usize
            }
            pos -= 1
        }
        if n == 0 {
            continue;
        }
        let hidden = k.hide && list[0].0 - list[n - 1].0 > 3;
        let signs = n - hidden as usize;
        let mut bits = c.raw(signs) << (32 - signs.max(1));
        if signs == 0 {
            bits = 0
        }
        if hidden && list[..n].iter().map(|v| v.1 & 1).sum::<u32>() & 1 == 1 {
            bits |= 1 << (31 - signs)
        }
        for &(pos, v, odd) in &list[..n] {
            let [x, y] = inner[pos as usize].map(usize::from);
            let v = v as i32;
            let v = if k.dependent { 2 * v - odd as i32 } else { v };
            // The highest bit is the sign of this level.
            let v = if (bits as i32) < 0 { -v } else { v };
            out[((oy + y) << lw) + ox + x] = v.clamp(-32768, 32767);
            bits <<= 1
        }
    }
    found
}
/// Levels of a block without a transform, from the first to the last.
pub fn plain(c: &mut Cabac, (lw, lh): (usize, usize), k: Coding, out: &mut [i32]) -> Extent {
    let (sw, sh) = split(lw, lh);
    let grid = scan(lw - sw, lh - sh);
    let inner = scan(sw, sh);
    let count = 1usize << (sw + sh);
    let parts = 1usize << (lw + lh - sw - sh);
    let mut left = (7usize << (lw + lh)) >> 2;
    let mut infer_part = true;
    let mut coded = [[false; 17]; 17];
    // Signs and levels of the first pass and final levels, with a border.
    const STRIDE: usize = 33;
    let mut signs = [0i8; STRIDE * STRIDE];
    let mut done = [0u32; STRIDE * STRIDE];
    for (i, part) in grid[..parts].iter().enumerate() {
        let [px, py] = part.map(usize::from);
        let on = if i + 1 < parts || !infer_part {
            // The table of blocks has a border before the first one.
            let near = coded[py + 1][px] as usize + coded[py][px + 1] as usize;
            c.bin(CODED_SUB + 4 + near)
        } else {
            true
        };
        if !on {
            continue;
        }
        coded[py + 1][px + 1] = true;
        infer_part &= i + 1 == parts;
        let (ox, oy) = (px << sw, py << sh);
        let corner = (oy + 1) * STRIDE + ox + 1;
        let place = |n: usize| {
            let [x, y] = inner[n].map(usize::from);
            corner + y * STRIDE + x
        };
        let mut level = [0u32; 16];
        let mut infer = true;
        let mut first = 0;
        while first < count && left >= 4 {
            let at = place(first);
            let (a, b) = (signs[at - 1], signs[at - STRIDE]);
            let near = (a != 0) as usize + (b != 0) as usize;
            let mut on = true;
            if first + 1 < count || !infer {
                left -= 1;
                on = c.bin(SIGNIFICANT + 60 + near);
                infer &= !on
            }
            if on {
                let context = match a + b {
                    0 => 0,
                    1.. => 1,
                    _ => 2,
                } + if k.delta { 3 } else { 0 };
                left -= 2;
                signs[at] = if c.bin(SIGN + context) { -1 } else { 1 };
                level[first] = 1;
                if c.bin(GREATER + if k.delta { 67 } else { 64 + near }) {
                    left -= 1;
                    level[first] = 2 + c.bin(PARITY + 32) as u32
                }
            }
            first += 1
        }
        let mut second = 0;
        while second < count && left >= 4 {
            if level[second] > 1 {
                for j in 1..5 {
                    left -= 1;
                    if !c.bin(GREATER + 67 + j) {
                        break;
                    }
                    level[second] += 2
                }
            }
            second += 1
        }
        for n in 0..count {
            let at = place(n);
            if n >= first || level[n] >= if n < second { 10 } else { 2 } {
                let more = remainder(c, k.rice);
                if n < first {
                    level[n] += 2 * more
                } else {
                    level[n] = more;
                    if more > 0 {
                        signs[at] = if c.bypass() { -1 } else { 1 }
                    }
                }
            }
            if !k.delta && n < first && level[n] > 0 {
                // Levels often repeat the larger one of their neighbours.
                let near = done[at - 1].max(done[at - STRIDE]);
                if level[n] == 1 && near > 0 {
                    level[n] = near
                } else if level[n] <= near {
                    level[n] -= 1
                }
            }
            done[at] = level[n];
            let [x, y] = inner[n].map(usize::from);
            out[((oy + y) << lw) + ox + x] =
                (level[n].min(32768) as i32 * signs[at] as i32).clamp(-32768, 32767)
        }
    }
    Extent {
        w: 1 << lw,
        h: 1 << lh,
        ..Default::default()
    }
}
