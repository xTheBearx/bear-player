// MBAFF intra pictures. Each pair is stored as two adjacent macroblock
// rasters during entropy decoding. Map the surrounding samples and 4x4
// metadata into the current macroblock's coordinates for prediction.
use super::{Plane, cabac::Reader};

#[derive(Default)]
pub struct Border {
    pixels: Vec<(usize, u16)>,
    blocks: Vec<(usize, usize, usize)>,
}
impl Border {
    pub fn restore(self, p: &mut Plane) {
        for (i, v) in self.pixels {
            p.data[i] = v
        }
        for (i, m, n) in self.blocks {
            p.modes[i] = m;
            p.counts[i] = n
        }
    }
}

pub fn context(c: &mut Reader, flags: &[bool], addr: usize, cols: usize) {
    let pair = addr / 2;
    let side = addr % 2;
    let field = flags[pair];
    c.field = field;
    if field {
        c.top = pair
            .checked_sub(cols)
            .map(|k| c.history[2 * k + if flags[k] { side } else { 1 }]);
    }
    if pair % cols != 0 && flags[pair - 1] != field {
        let a = c.history[2 * pair - 2];
        let b = c.history[2 * pair - 1];
        let mut l = a;
        let bits = if field {
            (a.cbp & 2) | ((b.cbp & 2) << 2)
        } else {
            ((a.cbp >> (side * 2)) & 2) * 5
        };
        l.cbp = (l.cbp & !10) | bits;
        c.left = Some(l)
    }
}
pub fn prepare(p: &mut Plane, n: usize, flags: &[bool], addr: usize) -> Border {
    let mut saved = Border::default();
    let cols = p.w / n;
    let pair = addr / 2;
    let field = flags[pair];
    let x = pair % cols * n;
    let side = addr % 2;
    let base = pair / cols * 2 * n;
    let y = base + side * n;
    p.mbaff = !field;
    p.start = if field && base == 0 { y } else { 0 };
    // Read every source before changing any destination. The two ranges
    // overlap when the left pair uses a different scan.
    let mut remap = vec![];
    if x > 0 && field != flags[pair - 1] {
        for j in 0..n {
            let src = if field {
                2 * j + side
            } else {
                (j % 2) * n + (side * n + j) / 2
            };
            remap.push((
                (y + j) * p.w + x - 1,
                (base + src) * p.w + x - 1,
                j % 4 == 0,
            ))
        }
    }
    if field && base > 0 {
        for u in x.saturating_sub(1)..(x + n + n / 2).min(p.w) {
            let other = pair / cols * cols - cols + u / n;
            let src = base
                - 1
                - if side == 1 {
                    0
                } else if flags[other] {
                    n
                } else {
                    1
                };
            remap.push(((y - 1) * p.w + u, src * p.w + u, u % 4 == 0 && u < x + n))
        }
    }
    let mut pixels = vec![];
    let mut blocks = vec![];
    for (dst, src, block) in remap {
        if dst == src {
            continue;
        }
        saved.pixels.push((dst, p.data[dst]));
        pixels.push((dst, p.data[src]));
        if block {
            let a = p.index(dst % p.w, dst / p.w);
            let b = p.index(src % p.w, src / p.w);
            saved.blocks.push((a, p.modes[a], p.counts[a]));
            blocks.push((a, p.modes[b], p.counts[b]));
        }
    }
    Border { pixels, blocks }.restore(p);
    saved
}

pub fn weave(planes: &mut [Plane; 3], flags: &[bool]) {
    for (j, p) in planes.iter_mut().enumerate() {
        let n = if j == 0 { 16 } else { 8 };
        let cols = p.w / n;
        let mut scratch = [0u16; 512];
        for (pair, &field) in flags.iter().enumerate() {
            if !field {
                continue;
            }
            let base = pair / cols * 2 * n * p.w + pair % cols * n;
            for y in 0..2 * n {
                let src = base + (y % 2 * n + y / 2) * p.w;
                scratch[y * n..y * n + n].copy_from_slice(&p.data[src..src + n]);
            }
            for y in 0..2 * n {
                let dst = base + y * p.w;
                p.data[dst..dst + n].copy_from_slice(&scratch[y * n..y * n + n]);
            }
        }
    }
}
