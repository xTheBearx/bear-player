// MBAFF pictures. Each pair is stored as two adjacent macroblock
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
    let start = p.first / cols * n;
    p.start = if field && base == start { y } else { start };
    // Read every source before changing any destination. The two ranges
    // overlap when the left pair uses a different scan.
    let mut remap = vec![];
    if x > 0 && field != flags[pair - 1] {
        // For the bottom frame macroblock the corner is the final
        // odd line of the upper half of the neighboring pair.
        if !field && side == 1 {
            remap.push(((y - 1) * p.w + x - 1, (y + n / 2 - 1) * p.w + x - 1, false))
        }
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

// Convert adjacent motion predictors to the current pair's coordinate system.
// The saved values are restored before moving to the next macroblock.
pub struct MotionBorder(Vec<(usize, super::bidir::Vector, [i32; 2], bool)>);
impl MotionBorder {
    pub fn prepare(
        v: &mut [super::bidir::Vector],
        d: &mut [[i32; 2]],
        flags: &[bool],
        addr: usize,
        cols: usize,
        mut direct: Option<&mut [bool]>,
    ) -> Self {
        let pair = addr / 2;
        let side = addr % 2;
        let field = flags[pair];
        let stride = 4 * cols;
        let base = pair / cols * 8;
        let x = pair % cols * 4;
        let y = base + side * 4;
        let mut remap = vec![];
        if x > 0 && field != flags[pair - 1] {
            for j in 0..4 {
                let src = if field { 2 * j } else { side * 2 + j / 2 };
                remap.push(((y + j) * stride + x - 1, (base + src) * stride + x - 1))
            }
        }
        if base > 0 && (field || side == 0) {
            for u in x.saturating_sub(1)..(x + 5).min(stride) {
                let other = pair / cols * cols - cols + u / 4;
                if field != flags[other] {
                    remap.push((
                        (y - if field { 5 } else { 1 }) * stride + u,
                        (base - 1) * stride + u,
                    ))
                }
            }
        }
        let mut backup = vec![];
        let mut changes = vec![];
        for (dst, src) in remap {
            backup.push((dst, v[dst], d[dst], direct.as_ref().is_some_and(|a| a[dst])));
            let mut delta = d[src];
            delta[1] = if field { delta[1] / 2 } else { delta[1] * 2 };
            let mv = convert(v[src], field);
            changes.push((dst, mv, delta, direct.as_ref().is_some_and(|a| a[src])));
        }
        Self(changes).restore(v, d, direct.take());
        Self(backup)
    }
    pub fn restore(
        self,
        v: &mut [super::bidir::Vector],
        d: &mut [[i32; 2]],
        mut direct: Option<&mut [bool]>,
    ) {
        for (i, m, n, flag) in self.0 {
            if let Some(d) = &mut direct {
                d[i] = flag;
            }
            v[i] = m;
            d[i] = n
        }
    }
}

// The upper-left predictor of a partition on a mixed left edge is
// one sample row above it, not necessarily in the previous 4x4 cell.
pub fn diagonal(
    v: &[super::bidir::Vector],
    flags: &[bool],
    addr: usize,
    cols: usize,
) -> [Option<super::bidir::Vector>; 4] {
    let pair = addr / 2;
    let side = addr % 2;
    let field = flags[pair];
    std::array::from_fn(|j| {
        if pair % cols == 0 || field == flags[pair - 1] || j == 0 && (field || side == 0) {
            return None;
        }
        let row = if field {
            2 * j - 1
        } else {
            4 + side * 2 + (j + 1) / 2 - 1
        };
        let index = (pair / cols * 8 + row) * 4 * cols + pair % cols * 4 - 1;
        Some(convert(v[index], field))
    })
}
fn convert(vector: super::bidir::Vector, field: bool) -> super::bidir::Vector {
    vector.map(|(id, [x, y])| {
        if field {
            (id * 2, [x, y / 2])
        } else {
            (id / 2, [x, y * 2])
        }
    })
}
