//! Coefficients coded without a transform. Decode in forward scan order.
use super::*;
const STRIDE: usize = 33;
struct Plain {
    k: Coding,
    signs: [i8; STRIDE * STRIDE],
    done: [u32; STRIDE * STRIDE],
    left: usize,
}
struct Scan {
    inner: &'static [[u8; 2]; 64],
    corner: usize,
}
impl Scan {
    fn place(&self, n: usize) -> usize {
        let [x, y] = self.inner[n].map(usize::from);
        self.corner + y * STRIDE + x
    }
}

/// Levels of a block without a transform, from the first to the last.
pub fn plain(c: &mut Cabac, (lw, lh): (usize, usize), k: Coding, out: &mut [i32]) -> Extent {
    let (sw, sh) = split(lw, lh);
    let grid = scan(lw - sw, lh - sh);
    let inner = scan(sw, sh);
    let count = 1usize << (sw + sh);
    let parts = 1usize << (lw + lh - sw - sh);
    let mut block = Plain {
        k,
        left: (7usize << (lw + lh)) >> 2,
        signs: [0; STRIDE * STRIDE],
        done: [0; STRIDE * STRIDE],
    };
    let mut infer_part = true;
    let mut coded = [[false; 17]; 17];
    for (i, part) in grid[..parts].iter().enumerate() {
        let [px, py] = part.map(usize::from);
        if !coded_part(c, &mut coded, [px, py], i + 1 == parts && infer_part) {
            continue;
        }
        infer_part &= i + 1 == parts;
        let (ox, oy) = (px << sw, py << sh);
        let corner = (oy + 1) * STRIDE + ox + 1;
        block.decode(c, Scan { inner, corner }, (ox, oy, lw, count), out);
    }
    Extent {
        w: 1 << lw,
        h: 1 << lh,
        ..Default::default()
    }
}

fn coded_part(
    c: &mut Cabac,
    coded: &mut [[bool; 17]; 17],
    [px, py]: [usize; 2],
    inferred: bool,
) -> bool {
    if !inferred {
        // The table of blocks has a border before the first one.
        let near = coded[py + 1][px] as usize + coded[py][px + 1] as usize;
        if !c.bin(CODED_SUB + 4 + near) {
            return false;
        }
    }
    coded[py + 1][px + 1] = true;
    true
}
impl Plain {
    fn decode(
        &mut self,
        c: &mut Cabac,
        part: Scan,
        (ox, oy, lw, count): (usize, usize, usize, usize),
        out: &mut [i32],
    ) {
        let mut level = [0; 16];
        let first = self.first(c, &part, &mut level[..count]);
        let second = self.second(c, &mut level[..count]);
        for (n, value) in level[..count].iter_mut().enumerate() {
            let at = part.place(n);
            self.finish(c, at, value, (n >= first, n < second));
            let [x, y] = part.inner[n].map(usize::from);
            out[((oy + y) << lw) + ox + x] =
                ((*value).min(32768) as i32 * self.signs[at] as i32).clamp(-32768, 32767)
        }
    }
    fn first(&mut self, c: &mut Cabac, part: &Scan, level: &mut [u32]) -> usize {
        let count = level.len();
        let mut infer = true;
        let mut first = 0;
        while first < count && self.left >= 4 {
            let at = part.place(first);
            let (a, b) = (self.signs[at - 1], self.signs[at - STRIDE]);
            let near = (a != 0) as usize + (b != 0) as usize;
            let mut on = true;
            if first + 1 < count || !infer {
                self.left -= 1;
                on = c.bin(SIGNIFICANT + 60 + near);
                infer &= !on
            }
            if on {
                level[first] = self.signed(c, at, a + b, near);
            }
            first += 1
        }
        first
    }
    fn signed(&mut self, c: &mut Cabac, at: usize, sum: i8, near: usize) -> u32 {
        let context = match sum {
            0 => 0,
            1.. => 1,
            _ => 2,
        } + if self.k.delta { 3 } else { 0 };
        self.left -= 2;
        self.signs[at] = if c.bin(SIGN + context) { -1 } else { 1 };
        if c.bin(GREATER + if self.k.delta { 67 } else { 64 + near }) {
            self.left -= 1;
            2 + c.bin(PARITY + 32) as u32
        } else {
            1
        }
    }
    fn second(&mut self, c: &mut Cabac, level: &mut [u32]) -> usize {
        let count = level.len();
        let mut second = 0;
        while second < count && self.left >= 4 {
            if level[second] > 1 {
                self.extend(c, &mut level[second]);
            }
            second += 1
        }
        second
    }
    fn extend(&mut self, c: &mut Cabac, level: &mut u32) {
        for j in 1..5 {
            self.left -= 1;
            if !c.bin(GREATER + 67 + j) {
                break;
            }
            *level += 2
        }
    }
    fn finish(
        &mut self,
        c: &mut Cabac,
        at: usize,
        value: &mut u32,
        (bypass, extended): (bool, bool),
    ) {
        if bypass || *value >= if extended { 10 } else { 2 } {
            self.remainder(c, at, value, bypass);
        }
        if !self.k.delta && !bypass && *value > 0 {
            // Levels often repeat the larger one of their neighbours.
            let near = self.done[at - 1].max(self.done[at - STRIDE]);
            if *value == 1 && near > 0 {
                *value = near
            } else if *value <= near {
                *value -= 1
            }
        }
        self.done[at] = *value;
    }
    fn remainder(&mut self, c: &mut Cabac, at: usize, value: &mut u32, bypass: bool) {
        let more = remainder(c, self.k.rice);
        if !bypass {
            *value += 2 * more
        } else {
            *value = more;
            if more > 0 {
                self.signs[at] = if c.bypass() { -1 } else { 1 }
            }
        }
    }
}
